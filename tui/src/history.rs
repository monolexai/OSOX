use crate::paint::Transcript;
use crate::rpc::RuntimeClient;
use crate::rpc_events::wait_response;
use ox_protocol::ui::{History, HostProfile, Intent, TreeData};
use serde_json::Value;
use std::collections::BTreeSet;

const PAGE_LIMIT: u64 = 32;
const HISTORY_BLOCK_BYTES: usize = 4 * 1024 * 1024;

const MOVED: &str = "history revision mismatch";
const CURSOR: &str = "history cursor did not advance";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PagedCursor {
    pub revision: i64,
    pub after: i64,
}

#[derive(Debug)]
pub(crate) struct PreparedHistory(Prepared);

#[derive(Debug)]
enum Prepared {
    Empty,
    Journal(TreeData),
    Paged(Folded),
    Refused(Value),
    Failed(String),
}

impl PreparedHistory {
    pub(crate) fn from_snapshot_tree(data: &Value) -> Self {
        let read = TreeData::from_value(data);
        Self(Prepared::Journal(read))
    }

    pub(crate) fn snapshot_keys(&self) -> (BTreeSet<String>, BTreeSet<String>) {
        fn collect(nodes: &[Value], messages: &mut BTreeSet<String>, tools: &mut BTreeSet<String>) {
            for node in nodes {
                let entry = node.get("entry").unwrap_or(node);
                if entry["type"] == "message" {
                    if let Some(id) = entry["id"].as_str() { messages.insert(id.into()); }
                    if entry["message"]["role"] == "toolResult" {
                        if let Some(id) = entry["message"]["toolCallId"].as_str() { tools.insert(id.into()); }
                    }
                }
                if let Some(children) = node["children"].as_array() { collect(children, messages, tools); }
            }
        }
        let (mut messages, mut tools) = (BTreeSet::new(), BTreeSet::new());
        if let Prepared::Journal(read) = &self.0 {
            if let Some(tree) = &read.tree { collect(tree, &mut messages, &mut tools); }
        }
        (messages, tools)
    }

    pub(crate) fn apply(self, transcript: &mut Transcript) -> Option<PagedCursor> {
        match self.0 {
            Prepared::Empty => None,
            Prepared::Journal(read) => {
                transcript.native_turn_source=true;
                let count = read
                    .tree
                    .as_ref()
                    .map_or(0, |tree| crate::paint::count_compaction_entries(tree));
                if let Some(tree) = &read.tree {
                    if !read.leaf_is_null() {
                        transcript.replay_session_path(tree, read.leaf());
                    }
                }
                transcript.forget_live();
                crate::paint::paint_session_compacted(transcript, count);
                None
            }
            Prepared::Paged(folded) => {
                paint(transcript, &folded);
                Some(folded.cursor)
            }
            Prepared::Refused(response) => {
                transcript.apply_response(&response);
                None
            }
            Prepared::Failed(error) => {
                transcript.show_error(&error);
                None
            }
        }
    }
}

pub(crate) fn prepare(
    client: &mut RuntimeClient,
    profile: &HostProfile,
) -> Result<PreparedHistory, String> {
    prepare_with(&profile.history, &mut |intent| {
        client.request_bootstrap(intent)
    })
}

fn prepare_with(
    history: &History,
    request: &mut impl FnMut(Intent) -> Result<Value, String>,
) -> Result<PreparedHistory, String> {
    match history {
        History::JournalFile { .. } => {
            let response = request(Intent::GetTree)?;
            if response.get("success").and_then(Value::as_bool) == Some(false) {
                return Ok(PreparedHistory(Prepared::Refused(response)));
            }
            Ok(PreparedHistory(Prepared::Journal(TreeData::from_value(
                response.get("data").unwrap_or(&Value::Null),
            ))))
        }
        History::Paged => prepare_paged(request),
        History::Pushed | History::Unknown => Ok(PreparedHistory(Prepared::Empty)),
    }
}

pub(crate) fn replay(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    profile: &HostProfile,
) -> Result<Option<PagedCursor>, String> {
    let prepared = prepare_with(&profile.history, &mut |intent| {
        request_live(client, transcript, intent)
    })?;
    let cursor=prepared.apply(transcript);
    if !matches!(profile.history,History::Pushed) {refresh_totals(client,transcript)?;}
    Ok(cursor)
}

fn refresh_totals(client:&mut RuntimeClient,transcript:&mut Transcript)->Result<(),String> {
    let session=transcript.session_id.clone();
    let generation=transcript.session_generation;
    let response=request_live(client,transcript,Intent::GetSessionStats)?;
    if transcript.session_id==session && transcript.session_generation==generation
        && response["success"]==true {
        transcript.ingest_stats(&ox_protocol::ui::SessionStatsData::from_value(&response["data"]));
    }
    Ok(())
}

fn request_live(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    intent: Intent,
) -> Result<Value, String> {
    let id = client.send(intent)?;
    wait_response(client, transcript, &id)
}

fn prepare_paged(
    request: &mut impl FnMut(Intent) -> Result<Value, String>,
) -> Result<PreparedHistory, String> {
    loop {
        match attempt(request)? {
            Attempt::Folded(folded) => return Ok(PreparedHistory(Prepared::Paged(folded))),
            Attempt::Refused(response) => return Ok(PreparedHistory(Prepared::Refused(response))),
            Attempt::Failed(error) => return Ok(PreparedHistory(Prepared::Failed(error))),
            Attempt::Moved => {}
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Read {
    Tail(i64),
    Whole,
}

fn read_for(revision: i64, cursor: PagedCursor) -> Read {
    if revision == cursor.revision {
        Read::Tail(cursor.after)
    } else {
        Read::Whole
    }
}

pub(crate) fn pull(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    cursor: &mut PagedCursor,
) -> Result<(), String> {
    pull_history(client,transcript,cursor)?;
    refresh_totals(client,transcript)
}

fn pull_history(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    cursor: &mut PagedCursor,
) -> Result<(), String> {
    let revision = match snapshot(request_live(client, transcript, Intent::GetSnapshot)?) {
        Snapshot::At(revision) => revision,
        Snapshot::Refused(response) => {
            transcript.apply_response(&response);
            return Ok(());
        }
        Snapshot::Failed(error) => {
            transcript.show_error(&error);
            return Ok(());
        }
    };
    let from = match read_for(revision, *cursor) {
        Read::Tail(after) => after,
        Read::Whole => {
            let prepared = prepare_paged(&mut |intent| request_live(client, transcript, intent))?;
            replace_paged(transcript, cursor, prepared);
            return Ok(());
        }
    };
    let mut pages = Pages::new(revision, from);
    loop {
        let data = match page(request_live(
            client,
            transcript,
            Intent::GetHistory {
                revision,
                after: pages.after,
                limit: PAGE_LIMIT,
                offset: pages.offset(),
            },
        )?) {
            Page::Served(data) => data,
            Page::Moved => return retry_moved_pull(client, transcript, cursor),
            Page::Refused(response) => {
                transcript.apply_response(&response);
                return Ok(());
            }
        };
        match pages.absorb(data) {
            Ok(Step::More) => {}
            Ok(Step::Last) => break,
            Ok(Step::Moved) => {
                return retry_moved_pull(client, transcript, cursor);
            }
            Err(error) => {
                transcript.show_error(&error);
                return Ok(());
            }
        }
    }
    let after = pages.after;
    let leaf = pages.leaf.clone();
    let entries = pages.entries;
    let compacted = crate::paint::count_compaction_entries(&entries);
    let added: Vec<&Value> = entries.iter().collect();
    let painted = transcript.live_painted(&added).unwrap_or(0);
    transcript.replay_appended(added[painted..].iter().copied());
    transcript.forget_live();
    if let Some(leaf) = leaf {
        transcript.paged_end = Some(crate::paint::PathEnd::Leaf(leaf));
    }
    if compacted > 0 {
        let total = transcript.compactions();
        crate::paint::paint_session_compacted(transcript, total);
    }
    cursor.after = after;
    Ok(())
}

fn retry_moved_pull(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    cursor: &mut PagedCursor,
) -> Result<(), String> {
    let prepared = prepare_paged(&mut |intent| request_live(client, transcript, intent))?;
    replace_paged(transcript, cursor, prepared);
    Ok(())
}

fn replace_paged(transcript: &mut Transcript, cursor: &mut PagedCursor, prepared: PreparedHistory) {
    if let Prepared::Paged(folded) = &prepared.0 {
        if let Some(added) = extends(folded, transcript.paged_end.as_ref()) {
            if let Some(painted) = transcript.live_painted(&added) {
                let compacted = added.iter().filter(|node| node.get("entry").unwrap_or(node)["type"] == "compaction").count();
                transcript.replay_appended(added[painted..].iter().copied());
                transcript.forget_live();
                transcript.paged_end = Some(crate::paint::PathEnd::of(folded.leaf.as_deref()));
                *cursor = folded.cursor;
                if compacted > 0 {
                    let total = transcript.compactions();
                    crate::paint::paint_session_compacted(transcript, total);
                }
                return;
            }
        }
    }
    if matches!(&prepared.0, Prepared::Paged(_)) {
        let refresh_pending = transcript.history_refresh_pending;
        transcript.clear_session_view();
        transcript.history_refresh_pending = refresh_pending;
    }
    if let Some(read) = prepared.apply(transcript) {
        *cursor = read;
    }
}

enum Attempt {
    Folded(Folded),
    Refused(Value),
    Moved,
    Failed(String),
}

#[derive(Debug)]
struct Folded {
    entries: Vec<Value>,
    leaf: Option<String>,
    cursor: PagedCursor,
}

enum Snapshot {
    At(i64),
    Refused(Value),
    Failed(String),
}

fn snapshot(response: Value) -> Snapshot {
    if response.get("success").and_then(Value::as_bool) == Some(false) {
        return Snapshot::Refused(response);
    }
    match response
        .pointer("/data/historyRevision")
        .and_then(Value::as_i64)
    {
        Some(revision) => Snapshot::At(revision),
        None => Snapshot::Failed("history snapshot named no revision".to_owned()),
    }
}

enum Page {
    Served(Value),
    Moved,
    Refused(Value),
}

fn page(mut response: Value) -> Page {
    if response.get("success").and_then(Value::as_bool) == Some(false) {
        if response["command"] == "get_history" && response["error"] == MOVED {
            return Page::Moved;
        }
        return Page::Refused(response);
    }
    Page::Served(response.get_mut("data").map(Value::take).unwrap_or_default())
}

fn attempt(request: &mut impl FnMut(Intent) -> Result<Value, String>) -> Result<Attempt, String> {
    let revision = match snapshot(request(Intent::GetSnapshot)?) {
        Snapshot::At(revision) => revision,
        Snapshot::Refused(response) => return Ok(Attempt::Refused(response)),
        Snapshot::Failed(error) => return Ok(Attempt::Failed(error)),
    };
    let mut pages = Pages::new(revision, 0);
    loop {
        let data = match page(request(Intent::GetHistory {
            revision,
            after: pages.after,
            limit: PAGE_LIMIT,
            offset: pages.offset(),
        })?) {
            Page::Served(data) => data,
            Page::Moved => return Ok(Attempt::Moved),
            Page::Refused(response) => return Ok(Attempt::Refused(response)),
        };
        match pages.absorb(data) {
            Ok(Step::More) => {}
            Ok(Step::Moved) => return Ok(Attempt::Moved),
            Ok(Step::Last) => return Ok(Attempt::Folded(pages.finish())),
            Err(error) => return Ok(Attempt::Failed(error)),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    More,
    Last,
    Moved,
}

struct Pages {
    revision: i64,
    after: i64,
    entries: Vec<Value>,
    leaf: Option<String>,
    partial: Vec<u8>,
}

impl Pages {
    fn new(revision: i64, after: i64) -> Self {
        Self {
            revision,
            after,
            entries: Vec::new(),
            leaf: None,
            partial: Vec::new(),
        }
    }

    fn offset(&self) -> Option<u64> {
        (!self.partial.is_empty()).then_some(self.partial.len() as u64)
    }

    fn absorb(&mut self, mut data: Value) -> Result<Step, String> {
        if data["revision"].as_i64() != Some(self.revision) {
            return Ok(Step::Moved);
        }
        let Value::Array(mut entries) = data["entries"].take() else {
            return Err("history page carried no entries".to_owned());
        };
        let count = entries.len();
        let compressed = data["entryPartLz4"].as_str();
        if let Some(part) = compressed.or_else(|| data["entryPart"].as_str()) {
            use base64::Engine;
            let start = self.partial.len();
            let decoder = base64::engine::general_purpose::STANDARD;
            if compressed.is_some() {
                let packed = decoder.decode(part).map_err(|error| error.to_string())?;
                self.partial.resize(start + HISTORY_BLOCK_BYTES, 0);
                let written = lz4_flex::block::decompress_into(&packed, &mut self.partial[start..])
                    .map_err(|error| error.to_string())?;
                self.partial.truncate(start + written);
            } else {
                decoder.decode_vec(part, &mut self.partial).map_err(|error| error.to_string())?;
            }
            if data["moreParts"] == true && self.partial.len() > start { return Ok(Step::More); }
            let entry = serde_json::from_slice(&self.partial).map_err(|error| error.to_string())?;
            self.partial = Vec::new();
            self.entries.push(entry);
            self.after += 1;
        } else {
            self.partial.clear();
            self.entries.append(&mut entries);
            self.after = self.after.checked_add(i64::try_from(count).map_err(|_| CURSOR.to_owned())?)
                .ok_or_else(|| CURSOR.to_owned())?;
        }
        match data["nextAfter"].as_i64() {
            Some(_) if count > 0 => Ok(Step::More),
            Some(_) => Err(CURSOR.to_owned()),
            None => {
                self.leaf = data["leafId"].as_str().map(str::to_owned);
                Ok(Step::Last)
            }
        }
    }

    fn finish(self) -> Folded {
        Folded {
            cursor: PagedCursor {
                revision: self.revision,
                after: self.after,
            },
            entries: self.entries,
            leaf: self.leaf,
        }
    }
}

fn paint(transcript: &mut Transcript, folded: &Folded) {
    if let Some(leaf) = folded.leaf.as_deref() {
        transcript.replay_session_path(&folded.entries, leaf);
    }
    transcript.forget_live();
    transcript.paged_end = Some(crate::paint::PathEnd::of(folded.leaf.as_deref()));
    crate::paint::paint_session_compacted(
        transcript,
        crate::paint::count_compaction_entries(&folded.entries),
    );
}

fn extends<'a>(folded: &'a Folded, end: Option<&crate::paint::PathEnd>) -> Option<Vec<&'a Value>> {
    let end = end?;
    let path = match folded.leaf.as_deref() {
        Some(leaf) => crate::session_tree::Index::new(&folded.entries).path(leaf)?,
        None => Vec::new(),
    };
    match end {
        crate::paint::PathEnd::Root => Some(path),
        crate::paint::PathEnd::Leaf(leaf) => {
            let at = path
                .iter()
                .position(|node| node.get("entry").unwrap_or(node)["id"].as_str() == Some(leaf.as_str()))?;
            Some(path[at + 1..].to_vec())
        }
    }
}

