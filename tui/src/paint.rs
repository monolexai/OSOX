mod cards;
mod footer;
mod status;
mod regions;
pub(crate) use regions::{OriginLineAnchor, SearchPosition};
pub(crate) use footer::{footer_at, pad_footer};
mod current;
mod tail;
use tail::SettledTail;
mod tool_cards;
mod tool_arguments;
mod bound_replace;
pub(crate) use bound_replace::target as bound_card_target;
pub(crate) use bound_replace::BoundCardReplacement;
mod bound_user;
pub(crate) use bound_user::{BoundUserReplacement, replayed_user as bound_replayed_user};
mod bound_assistant;
pub(crate) use bound_assistant::BoundAssistantReplacement;
mod messages;
pub(crate) mod diagnostics;
pub(crate) use ansi::sequence_end as ansi_sequence_end;
use messages::parts_of;
mod markdown;
use markdown::flatten_md;
mod ansi;
mod safe_row;
pub(crate) use safe_row::safe_row;
pub(crate) use safe_row::safe_output;
pub(crate) use safe_row::{heading_marks, HEADING_MARK};
mod stats;
mod usage;
use usage::{CachePrev, UsageTotals};
mod events;
mod layout;
mod memo;
mod live_record;
pub(crate) use live_record::PathEnd;

pub(crate) const PROMPT_START: &str = OSC133_A;

pub(crate) fn prompt_mark_first(line: &str) -> (bool, &str) {
    line.strip_prefix(OSC133_A).map_or((false, line), |rest| (true, rest))
}

pub(crate) fn safe_prompt_row(line: &str) -> String {
    const END: &str = "\x1b]133;B\x07\x1b]133;C\x07\x1b]133;D;0\x07";
    let (marked, body) = prompt_mark_first(line);
    let mut out = if marked { String::from(PROMPT_START) } else { String::new() };
    if let Some((text, tail)) = body.rsplit_once(END).filter(|(_, tail)| prompt_sgr_tail(tail)) {
        out.push_str(&safe_row(text));
        out.push_str(END);
        out.push_str(&safe_row(tail));
    } else {
        out.push_str(&safe_row(body));
    }
    out
}

fn prompt_sgr_tail(mut tail: &str) -> bool {
    while let Some(parameters) = tail.strip_prefix("\x1b[") {
        let Some((parameters, rest)) = parameters.split_once('m') else { return false };
        if parameters.len() > 126 || !parameters.bytes().all(|byte| byte.is_ascii_digit() || matches!(byte, b';' | b':')) {
            return false;
        }
        tail = rest;
    }
    tail.is_empty()
}
mod replay;
mod root_navigation;
pub(crate) use root_navigation::{format_tool_label, format_tool_preview, RootNavigationKind};
pub use replay::count_compaction_entries;
use layout::{add_delta, strip_osc133};
pub use layout::{cells, truncate_cells, wrap_cols, wrap_words};
pub(crate) use layout::skip_cells;
pub(crate) use layout::visit_cells;
pub(crate) use layout::wrap_rows;
pub(crate) use layout::wrap_prefixed_rows;
pub(crate) use layout::wrap_source_rows;
pub(crate) fn strip_ansi(text: &str) -> std::borrow::Cow<'_, str> { ansi::strip(text) }
pub(crate) use ansi::append_selected;
pub(crate) use ansi::strip as ansi_strip;
pub(crate) use ansi::indexed_styles;
pub(crate) use ansi::style_runs;
pub(crate) use ansi::styled_lines;
pub(crate) use ansi::{osc8_uri, sequence_end, Style as SgrState};
mod responses;
pub(crate) use responses::prefill_notice;
mod drafts;
use cards::{
    bash_card_lines, content_text_value, fold_lines,
    skill_card_lines, tool_header, tool_result_lines,
};

use serde_json::Value;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

const SECRET_KEYS: [&str; 6] = [
    "access_token",
    "refresh_token",
    "accessToken",
    "refreshToken",
    "api_key",
    "apiKey",
];

pub(crate) fn rpc_cancelled(data: Option<&Value>) -> bool {
    data.and_then(|value| value.get("cancelled"))
        .and_then(Value::as_bool)
        == Some(true)
}

const OSC133_A: &str = "\x1b]133;A\x07";
const OSC133_B: &str = "\x1b]133;B\x07";
const OSC133_C: &str = "\x1b]133;C\x07";
const OSC133_D: &str = "\x1b]133;D;0\x07";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionQueued {
    pub text: String,
    pub follow_up: bool,
    pub images: Vec<Value>,
}

#[derive(Debug, Clone)]
struct CompactionCard {
    summary: String,
    tokens_before: u64,
    facts: Value,
    span: Option<(usize, usize)>,
}

#[derive(Debug, Clone)]
struct SkillCard {
    name: String,
    content: String,
    span: Option<(usize, usize)>,
}

#[derive(Debug, Clone)]
struct BranchCard {
    summary: String,
    span: Option<(usize, usize)>,
}

#[derive(Debug, Default)]
struct RowOffsets {
    width: Option<usize>,
    rows: Vec<usize>,
}

#[derive(Debug, Default)]
pub struct Transcript {
    glyph_mode:crate::glyphs::Mode,
    pub(crate) pending_terminal_copy: Option<crate::clipboard::TerminalCopy>,
    pub(crate) role_response_id: Option<String>,
    pub(crate) role_response: Option<serde_json::Value>,
    pub(crate) plan_response_id: Option<String>,
    pub(crate) plan_response: Option<serde_json::Value>,
    pub(crate) turn_response_id: Option<String>,
    pub(crate) turn_response: Option<serde_json::Value>,
    pub(crate) side_response_id: Option<String>,
    pub(crate) side_response: Option<serde_json::Value>,
    pub(crate) management_responses: std::collections::VecDeque<serde_json::Value>,
    pub(crate) last_assistant_source: String,
    response_sources: std::collections::BTreeMap<usize, (usize, std::sync::Arc<str>)>,
    response_originals: std::collections::BTreeMap<usize, std::sync::Arc<str>>,
    origins: std::collections::BTreeMap<usize, std::sync::Arc<str>>,
    turn_outline_origins: std::collections::BTreeSet<String>,
    line_prefixes: std::collections::BTreeMap<usize, crate::ui::layout::Prefix>,
    code_highlighter: crate::ui::syntax::Highlighter,
    row_cache: std::cell::RefCell<crate::ui::layout::RowCache>,
    row_offsets: std::cell::RefCell<RowOffsets>,
    hidden_tool_ranges: std::cell::RefCell<Option<Vec<(usize,usize)>>>,
    pub operation_failed: bool,
    pub saved_defaults: Value,
    pub pending_navigation: Option<(String, u64)>,
    pub after_navigation: std::collections::VecDeque<String>,
    pub send_after_navigation: Option<u64>,
    pub navigation_refresh: Option<(u64, String)>,
    pub navigation_notice: Option<String>,
    pub skill_catalog: crate::resource_catalog::State,
    pub template_catalog: crate::resource_catalog::State,
    pub native_trust: Option<crate::resource_catalog::native_trust::Observation>,
    pub session_generation: u64,
    pub cwd: String,
    view_generation: u64,
    lines: Vec<String>,
    pub streaming: bool,
    pub(crate) history_refresh_pending: bool,
    pub(crate) paged_end: Option<PathEnd>,
    live: live_record::LiveRecord,
    pub steering_all: bool,
    pub follow_up_all: bool,
    pub auto_retry_enabled: bool,
    pub transport: String,
    pub supported_transports: Option<Vec<String>>,
    pub settings_persistence: Option<ox_protocol::ui::SettingsPersistence>,
    pub settings_applies_to: Option<ox_protocol::ui::SettingsAppliesTo>,
    pub http_idle_timeout_ms: Option<u64>,
    pub model: String,
    pub model_provider: String,
    pub credential_kind: Option<String>,
    configured_thinking: Option<String>,
    pending_failure_status: Option<u16>,
    failure_model_action: bool,
    failure_retry_action: bool,
    answered_model: Option<String>,
    pub thinking: String,
    pub thinking_levels: Vec<String>,
    pub models: Vec<(String, String)>,
    pub(crate) model_picker: Option<crate::model_picker::Pending>,
    pub(crate) recent_models: Vec<(String, String)>,
    pub(crate) choose_model_of: Option<String>,
    pub(crate) wanted_model: String,
    pub(crate) typed_key: Option<crate::login::LoginRow>,
    pub(crate) asking: Option<crate::login::asking::Asking>,
    pub(crate) header_step: Option<&'static str>,
    pub hide_thinking: bool,
    pub(crate) hide_tool_activity: bool,
    pub(crate) pending_plan: Option<Value>,
    pub session_name: String,
    pub session_id: String,
    pub session_file: String,
    pub mermaid_mode: String,
    pub math_source: bool,
    pub output_pad: usize,
    current_role: Option<String>,
    current_text: String,
    current_thinking: String,
    thinking_start: Option<std::time::Instant>,
    thinking_duration: Option<std::time::Duration>,
    pending_text_paint: bool,
    pending_thinking_paint: bool,
    pub stream_generation: u64,
    thinking_settled: SettledTail,
    assistant_settled: SettledTail,
    thinking_span: Option<(usize, usize)>,
    assistant_span: Option<(usize, usize)>,
    tool_spans: HashMap<String, (usize, usize)>,
    tool_args: HashMap<String, Value>,
    tool_names: HashMap<String, String>,
    tool_full: HashMap<String, Vec<String>>,
    tool_arguments: tool_arguments::ToolArguments,
    tool_states: HashMap<String, (bool, bool)>,
    tool_metadata: HashMap<String, crate::ui::execution::Metadata>,
    card_snapshots: HashMap<String, std::sync::Arc<crate::ui::card_design::CardSnapshot>>,
    latest_card_snapshot: Option<std::sync::Arc<crate::ui::card_design::CardSnapshot>>,
    bash_snapshot: Option<std::sync::Arc<crate::ui::card_design::CardSnapshot>>,
    bash_card_serial: u64,
    card_design: Option<std::sync::Arc<lib_presentation::cards::ValidatedPack>>,
    card_expansion: HashMap<(Option<&'static str>,String),bool>,
    card_origins: HashMap<String,String>,
    tool_sources: HashMap<String, std::sync::Arc<str>>,
    tool_originals: HashMap<String, std::sync::Arc<str>>,
    tool_diff_ids: std::collections::HashSet<String>,
    pub(crate) tool_file_changes: HashMap<String, std::sync::Arc<Value>>,
    exploration: crate::ui::exploration::State,
    closed_explorations: BTreeMap<String, crate::ui::exploration::State>,
    task_rows: BTreeMap<String,Value>,
    task_order: Vec<String>,
    pub(crate) output_turn: Option<crate::ui::output_lifecycle::Turn>,
    pub(crate) output_separator_pending: bool,
    pub tools_expanded: bool,
    pub output_format: String,
    pub output_view: String,
    output_truecolor: bool,
    pub host_label: String,
    pub unattached: bool,
    pub tool_output_limit: crate::settings::ToolOutputLimit,
    work: crate::work::Work,
    host_surfaces: Vec<ox_protocol::ui::Signal>,
    header_span: Option<(usize, usize)>,
    pub(crate) editorial_startup: bool,
    pub(crate) editorial_loaded: bool,
    pub(crate) editorial_resources: bool,
    resource_span: Option<(usize, usize)>,
    usage: UsageTotals,
    last_prompt_tokens: u64,
    last_cache_read: u64,
    last_context_tokens: Option<u64>,
    pub show_cache_miss: bool,
    pub bash_running: bool,
    cache_prev: Option<CachePrev>,
    compaction_queue: Vec<CompactionQueued>,
    submitted_drafts: Vec<(String, CompactionQueued)>,
    rejected_drafts: Vec<CompactionQueued>,
    compaction_cards: Vec<CompactionCard>,
    skill_cards: Vec<SkillCard>,
    branch_cards: Vec<BranchCard>,
    replay_users: Vec<String>,
    last_user: Option<(String, usize)>,
    last_user_start: Option<usize>,
    pub(crate) native_turn_source: bool,
    root_navigation: root_navigation::RootNavigation,
    context_window: u64,
    auto_compaction_threshold_tokens: Option<u64>,
    pub(crate) refresh_model_after_turn: bool,
    pub(crate) queued_models: Vec<String>,
    auto_compact: bool,
    compaction_active: bool,
    compaction_error: Option<String>,
    last_retry_attempt: u64,
    first_retry_error: Option<String>,
    pending_turn_usage: Option<(u64, u64)>,
    pub(crate) last_error: Option<String>,
    pub(crate) permissions: Vec<String>,
    permission_words: HashMap<String, String>,
    error_serial: u64,
    bash_cmd: String,
    bash_excluded: bool,
    bash_output: String,
    bash_exit: Option<i64>,
    bash_duration_ms: Option<u64>,
    bash_cancelled: bool,
    pub(crate) bash_outcome: Option<crate::ui::card_design::State>,
    pub(crate) bash_completeness: Option<crate::ui::card_design::Completeness>,
    bash_span: Option<(usize, usize)>,
}

impl Transcript {
    pub(crate) fn clear_session_view(&mut self) {
        self.model_picker = None;
        self.refresh_model_after_turn = false;
        self.queued_models.clear();
        self.pending_terminal_copy = None;
        self.history_refresh_pending = false;
        self.paged_end = None;
        self.forget_live();
        self.view_generation += 1;
        ox_output::clear_render_caches();
        self.output_turn = None;
        self.output_separator_pending = false;
        self.last_assistant_source.clear();
        self.task_rows.clear();
        self.task_order.clear();
        self.work.clear_task_state();
        self.work.set_prediction(None);
        self.work.clear_loop_state();
        self.work.clear_transients();
        self.card_expansion.clear();
        self.card_origins.clear();
        self.answered_model = None;
        self.first_retry_error = None;
        self.pending_turn_usage = None;
        self.last_error = None;
        self.permissions.clear();
        self.permission_words.clear();
        self.pending_plan = None;
        self.response_sources.clear();
        self.response_originals.clear();
        self.origins.clear();
        self.line_prefixes.clear();
        self.code_highlighter.clear();
        self.forget_rows();
        self.lines.clear();
        self.current_role = None;
        self.current_text.clear();
        self.current_thinking.clear();
        self.thinking_start = None;
        self.thinking_duration = None;
        self.pending_text_paint = false;
        self.pending_thinking_paint = false;
        self.stream_generation = 0;
        self.thinking_settled.forget();
        self.assistant_settled.forget();
        self.thinking_span = None;
        self.assistant_span = None;
        self.tool_spans.clear();
        self.tool_args.clear();
        self.tool_names.clear();
        self.tool_full.clear();
        self.tool_arguments = tool_arguments::ToolArguments::default();
        self.tool_states.clear();
        self.tool_metadata.clear();
        self.card_snapshots.clear();
        self.latest_card_snapshot = None;
        self.bash_snapshot = None;
        self.clear_exploration();
        self.tool_sources.clear();
        self.tool_originals.clear();
        self.tool_diff_ids.clear();
        self.tool_file_changes.clear();
        self.header_span = None;
        self.editorial_startup = false;
        self.editorial_loaded = false;
        self.editorial_resources = false;
        self.resource_span = None;
        self.compaction_queue.clear();
        self.compaction_active = false;
        self.compaction_cards.clear();
        self.skill_cards.clear();
        self.branch_cards.clear();
        self.replay_users.clear();
        self.last_user = None;
        self.last_user_start = None;
        self.native_turn_source = false;
        self.root_navigation = root_navigation::RootNavigation::default();
        self.turn_outline_origins.clear();
        self.work.queue_mut().clear();
        self.work.notify("");
        self.bash_span = None;
        self.bash_running = false;
        self.bash_output.clear();
        self.bash_outcome = None;
        self.bash_completeness = None;
        self.streaming = false;
        self.work.set_live(None);
        self.reset_usage();
    }

    pub(crate) fn load_look(&mut self) {
        self.glyph_mode=crate::glyphs::mode();
        self.load_code_theme();
        self.hide_thinking = crate::settings::hide_thinking();
        self.mermaid_mode = crate::settings::mermaid_mode();
        self.math_source = !crate::settings::math_rendering();
        self.output_pad = crate::settings::output_pad();
        self.tool_output_limit = crate::settings::tool_output_limit();
        self.output_format = crate::settings::output_format();
        self.output_view = crate::settings::output_view();
        self.output_truecolor = crate::color256::truecolor();
        self.show_cache_miss = crate::settings::show_cache_miss_notices();
    }

    pub(crate) fn same_look(&self, other: &Self) -> bool {
        self.code_highlighter.theme() == other.code_highlighter.theme()
            &&self.glyph_mode==other.glyph_mode
            && self.hide_thinking == other.hide_thinking
            && self.hide_tool_activity == other.hide_tool_activity
            && self.mermaid_mode == other.mermaid_mode
            && self.math_source == other.math_source
            && self.output_pad == other.output_pad
            && self.tool_output_limit == other.tool_output_limit
            && self.tools_expanded == other.tools_expanded
            && self.output_format == other.output_format
            && self.output_view == other.output_view
            && self.output_truecolor == other.output_truecolor
            && match (&self.card_design, &other.card_design) {
                (None,None) => true,
                (Some(left),Some(right)) => std::sync::Arc::ptr_eq(left,right),
                _ => false,
            }
    }

    pub(crate) fn take_look(&mut self, other: &Self) {
        self.glyph_mode=other.glyph_mode;
        self.code_highlighter.set_theme(other.code_highlighter.theme());
        self.hide_thinking = other.hide_thinking;
        self.hide_tool_activity = other.hide_tool_activity;
        self.mermaid_mode.clone_from(&other.mermaid_mode);
        self.math_source = other.math_source;
        self.output_pad = other.output_pad;
        self.tool_output_limit = other.tool_output_limit;
        self.tools_expanded = other.tools_expanded;
        self.output_format.clone_from(&other.output_format);
        self.output_view.clone_from(&other.output_view);
        self.output_truecolor = other.output_truecolor;
        self.card_design.clone_from(&other.card_design);
    }

    pub(crate) fn refresh_glyphs(&mut self) {
        self.glyph_mode=crate::glyphs::mode();self.work.set_status_icons(self.glyph_mode==crate::glyphs::Mode::Nerd);
        self.refresh_tool_cards();self.refresh_task_workzone();
    }

    pub(crate) fn keep_rows_of(&mut self, before: &Self) {
        let known = before.row_offsets.borrow();
        let Some(width) = known.width else {
            return;
        };
        let same = self
            .lines
            .iter()
            .zip(&before.lines)
            .enumerate()
            .take_while(|(index, (line, was))| line == was && self.line_prefixes.get(index) == before.line_prefixes.get(index))
            .count();
        let keep = (same + 1).min(known.rows.len());
        let offsets = self.row_offsets.get_mut();
        offsets.width = Some(width);
        offsets.rows = known.rows[..keep].to_vec();
    }

    pub(crate) fn mark_origin(&mut self, origin: &str) {
        self.origins.insert(self.lines.len(), std::sync::Arc::from(origin));
    }

    pub(crate) fn origin_at(&self, line: usize) -> Option<(usize, &str)> {
        self.origins
            .range(..=line)
            .next_back()
            .map(|(start, origin)| (*start, origin.as_ref()))
    }

    pub fn set_host(&mut self, profile: &ox_protocol::ui::HostProfile) {
        self.session_id = profile.session.id.clone();
        self.host_label = crate::help::host_label(profile);
        self.failure_model_action = profile.has(ox_protocol::ui::Capability::Model);
        self.failure_retry_action = profile.has(ox_protocol::ui::Capability::ManualRetryV1);
        self.unattached = false;
    }

    pub(crate) fn set_unattached(&mut self) {
        self.failure_model_action = false;
        self.failure_retry_action = false;
        self.host_label.clear();
        self.unattached = true;
    }

    pub(crate) fn draft_placeholder(&self) -> Option<Cow<'_, str>> {
        if self.unattached {
            Some(Cow::Borrowed(crate::help::unattached_placeholder()))
        } else if self.host_label.is_empty() {
            None
        } else if self.session_name.trim().is_empty() {
            Some(Cow::Borrowed(self.host_label.as_str()))
        } else {
            Some(Cow::Owned(format!("{} · {}", self.host_label, self.session_name.trim())))
        }
    }

    pub(crate) fn view_generation(&self) -> u64 {
        self.view_generation
    }

    fn push_notice(&mut self, message: &str) {
        self.work.notify(message);
    }

    pub fn queue_compaction_images(&mut self, text: &str, images: Vec<Value>, follow_up: bool) -> bool {
        let drafts = self.compaction_queue.iter().chain(self.submitted_drafts.iter().map(|(_, item)| item))
            .chain(self.rejected_drafts.iter());
        let (bytes, image_bytes) = drafts.fold((0usize, 0usize), |(bytes, image_bytes), item|
            (bytes + item.text.len(), image_bytes + item.images.iter().map(|image| image.to_string().len()).sum::<usize>()));
        if text.len() > (1024 * 1024usize).saturating_sub(bytes)
            || images.iter().map(|image| image.to_string().len()).sum::<usize>() > (6 * 1024 * 1024usize).saturating_sub(image_bytes) {
            self.show_error("Compaction input queue is full; draft kept in editor");
            return false;
        }
        self.compaction_queue.push(CompactionQueued {
            text: text.to_string(),
            follow_up,
            images,
        });
        self.work.queue_mut().preview(text, follow_up);
        self.show_status(if self.is_compacting() { "Queued message for after compaction" } else { "Queued message" });
        true
    }

    pub fn take_replay_users(&mut self) -> Vec<String> {
        std::mem::take(&mut self.replay_users)
    }

    pub(crate) fn compactions(&self) -> u64 {
        self.compaction_cards.len() as u64
    }

    pub fn take_compaction_queue(&mut self) -> Vec<CompactionQueued> {
        let queued = std::mem::take(&mut self.compaction_queue);
        for item in &queued {
            self.work.queue_mut().drop_preview(&item.text, item.follow_up);
        }
        queued
    }

    pub fn has_unprojected_stream(&self, projected_gen: u64) -> bool {
        self.has_pending_stream() && self.stream_generation != projected_gen
    }

    pub fn has_pending_stream(&self) -> bool {
        self.pending_text_paint || self.pending_thinking_paint || self.tool_arguments.pending()
    }
}

#[must_use]
struct ParsedSkill {
    name: String,
    content: String,
    user_message: Option<String>,
}

fn parse_skill_block(text: &str) -> Option<ParsedSkill> {
    let rest = text.strip_prefix("<skill name=\"")?;
    let (name, rest) = rest.split_once('"')?;
    let rest = rest.strip_prefix(" location=\"")?;
    let (_location, rest) = rest.split_once("\">")?;
    let rest = rest.strip_prefix('\n').unwrap_or(rest);
    let (content, rest) = rest.split_once("\n</skill>")?;
    let user_message = rest
        .strip_prefix("\n\n")
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string);
    Some(ParsedSkill {
        name: name.to_string(),
        content: content.to_string(),
        user_message,
    })
}

fn group_u64(n: u64) -> String {
    let raw = n.to_string();
    let mut out = String::new();
    for (i, ch) in raw.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

pub fn paint_session_compacted(transcript: &mut Transcript, count: u64) {
    if count == 0 {
        return;
    }
    let times = if count == 1 {
        "1 time".to_string()
    } else {
        format!("{count} times")
    };
    transcript.show_status(&format!("Session compacted {times}"));
}

fn field_u64(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(json_u64).unwrap_or(0)
}

fn json_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|n| u64::try_from(n).ok()))
        .or_else(|| {
            value.as_f64().and_then(|n| {
                if n.is_finite() && n >= 0.0 {
                    Some(n as u64)
                } else {
                    None
                }
            })
        })
}

fn json_f64(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_u64().map(|n| n as f64))
        .or_else(|| value.as_i64().map(|n| n as f64))
}

fn format_fixed3(value: f64) -> String {
    let scaled = value * 1000.0;
    let rounded = if scaled >= 0.0 {
        (scaled + 0.5).floor()
    } else {
        (scaled - 0.5).ceil()
    };
    format!("{:.3}", rounded / 1000.0)
}

fn format_fixed2(value: f64) -> String {
    let scaled = value * 100.0;
    let rounded = if scaled >= 0.0 {
        (scaled + 0.5).floor()
    } else {
        (scaled - 0.5).ceil()
    };
    format!("{:.2}", rounded / 100.0)
}

pub(crate) fn short_model(id: &str) -> &str {
    if !id.starts_with('/') && !id.contains('\\') { return id; }
    let name = id.rsplit(['/', '\\']).next().unwrap_or(id);
    let name = name.strip_suffix(".gguf").unwrap_or(name);
    if name.is_empty() { id } else { name }
}

pub(crate) fn format_tokens(count: u64) -> String {
    if count < 1000 {
        return count.to_string();
    }
    if count < 10_000 {
        return format!("{:.1}k", count as f64 / 1000.0);
    }
    if count < 1_000_000 {
        return format!("{}k", (count as f64 / 1000.0).round());
    }
    if count < 10_000_000 {
        return format!("{:.1}M", count as f64 / 1_000_000.0);
    }
    format!("{}M", (count as f64 / 1_000_000.0).round())
}

pub(crate) fn redact(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, child) in map {
                if SECRET_KEYS.iter().any(|secret| *secret == key) {
                    out.insert(key.clone(), Value::String("[redacted]".into()));
                } else {
                    out.insert(key.clone(), redact(child));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(redact).collect()),
        other => other.clone(),
    }
}

