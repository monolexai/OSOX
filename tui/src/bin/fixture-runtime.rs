use ox_protocol::ui::{Capability, History, HostCommand, HostIdentity, HostProfile, SessionInfo};
use serde_json::{json, Value};
use std::env;
use std::io::{self, BufRead, Write};
use std::process;

fn main() {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        Some("login") => {
            let mut provider = args.next().unwrap_or_else(|| "xai".into());
            let mut api_key = false;
            if provider == "--api-key" {
                api_key = true;
                provider = args.next().unwrap_or_else(|| "xai".into());
            }
            if args.next().as_deref() == Some("--api-key") {
                api_key = true;
            }
            if let Ok(path) = env::var("OX_FIXTURE_LOGIN_SENTINEL") {
                let body = if api_key {
                    format!("login-ok {provider} api-key\n")
                } else {
                    format!("login-ok {provider}\n")
                };
                if std::fs::write(&path, body).is_err() {
                    process::exit(1);
                }
            }
            eprintln!("ok stored /tmp/ox-tui-fixture/auth.json ({provider})");
        }
        Some("providers") => {
            println!("xai\txAI (Grok/X subscription)\toauth");
            println!("anthropic\tAnthropic (Claude Pro/Max)\toauth");
            println!("anthropic\tAnthropic (Claude Pro/Max)\tapi_key");
            println!("openai-codex\tOpenAI Codex\toauth");
            println!("openai-codex-device\tOpenAI Codex (device code)\toauth");
            println!("openai\tOpenAI\tapi_key");
        }
        Some("logged-in") => {
            println!("xai\txAI (Grok/X subscription)\toauth");
            println!("openai-codex\tOpenAI Codex\toauth");
        }
        Some("logout") => {
            let provider = args.next().unwrap_or_default();
            if let Ok(path) = env::var("OX_FIXTURE_LOGOUT_SENTINEL") {
                let body = if provider.is_empty() {
                    "logout-ok\n".to_string()
                } else {
                    format!("logout-ok {provider}\n")
                };
                if std::fs::write(&path, body).is_err() {
                    process::exit(1);
                }
            }
            eprintln!("ok removed stored credentials");
        }
        Some("rpc") => {
            if let Err(error) = serve_rpc() {
                eprintln!("{error}");
                process::exit(1);
            }
        }
        other => {
            eprintln!(
                "fixture-runtime: expected login|logout|logged-in|providers|rpc, got {other:?}"
            );
            process::exit(2);
        }
    }
}

fn serve_rpc() -> io::Result<()> {
    #[cfg(unix)]
    if env::var_os("OX_ROOT_DETACH").is_some_and(|value| !value.is_empty()) && !stdio_only_profile()
    {
        return serve_root();
    }
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    write_json(&mut stdout, &hello(false, History::Pushed)?)?;
    serve_commands(stdin.lock(), &mut stdout, false)?;
    if let Ok(path) = env::var("OX_FIXTURE_RPC_EOF_SENTINEL") {
        if !path.is_empty() {
            let _ = std::fs::write(path, "eof\n");
        }
    }
    Ok(())
}

#[cfg(unix)]
type Observer = std::sync::Arc<std::sync::Mutex<std::os::unix::net::UnixStream>>;

#[cfg(unix)]
type Observers = std::sync::Arc<std::sync::Mutex<Vec<Observer>>>;

#[cfg(unix)]
const OBSERVER_REFUSED: &[u8] = b"{\"type\":\"response\",\"success\":false,\"error\":\"observer\"}\n";

#[cfg(unix)]
struct Tee {
    out: std::os::unix::net::UnixStream,
    observers: Observers,
}

#[cfg(unix)]
impl Write for Tee {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        {
            let mut live = self
                .observers
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            live.retain(|observer| {
                let mut stream = observer.lock().unwrap_or_else(|error| error.into_inner());
                stream.write_all(buf).and_then(|()| stream.flush()).is_ok()
            });
        }
        self.out.write_all(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

#[cfg(unix)]
static ENDING: std::sync::Mutex<bool> = std::sync::Mutex::new(false);

#[cfg(unix)]
fn write_whole(out: &mut impl Write, value: &Value) -> io::Result<bool> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    let ending = ENDING.lock().unwrap_or_else(|error| error.into_inner());
    if *ending {
        return Ok(false);
    }
    out.write_all(&line)?;
    out.flush()?;
    Ok(true)
}

#[cfg(unix)]
fn begin_ending() -> std::sync::MutexGuard<'static, bool> {
    let mut ending = ENDING.lock().unwrap_or_else(|error| error.into_inner());
    *ending = true;
    ending
}

#[cfg(unix)]
fn end_root(socket: &std::path::Path) -> ! {
    let _ending = begin_ending();
    let _ = std::fs::remove_file(socket);
    process::exit(0);
}

#[cfg(unix)]
fn serve_root() -> io::Result<()> {
    use std::io::BufReader;
    use std::os::unix::net::UnixListener;
    let home = ox_protocol::paths::home_directory()
        .ok_or_else(|| io::Error::other("HOME or USERPROFILE required"))?;
    let id = session_id();
    let socket = ox_protocol::paths::configured_runtime_socket(&home, &instance_id())
        .map_err(io::Error::other)?;
    if let Some(parent) = socket.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)?;
    let session_file = write_journal_header(&home, &id)?;
    let cwd = env::current_dir().unwrap_or_default();
    write_json(
        &mut io::stdout(),
        &json!({
            "type":"listening",
            "socket": socket.to_string_lossy(),
            "sessionId": id,
            "sessionFile": session_file.to_string_lossy(),
            "cwd": cwd.to_string_lossy(),
        }),
    )?;
    let observers: Observers = Observers::default();
    let mut attached = false;
    for accepted in listener.incoming() {
        let Ok(stream) = accepted else { continue };
        let mut writer = stream.try_clone()?;
        if !write_whole(&mut writer, &hello(attached, History::Paged)?)? {
            break;
        }
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut first = String::new();
        if reader.read_line(&mut first).is_err() {
            continue;
        }
        let asked = serde_json::from_str::<Value>(first.trim())
            .ok()
            .and_then(|value| value["type"].as_str().map(str::to_owned));
        match asked.as_deref() {
            Some("probe") => {}
            Some("observe") => observe(&observers, stream, reader),
            Some("shutdown") => {
                let _ = std::fs::remove_file(&socket);
                return Ok(());
            }
            Some("attach") if attached => {
                if !write_whole(&mut writer, &json!({"type":"busy","sessionId": id}))? {
                    break;
                }
            }
            Some("attach") => {
                attached = true;
                let mut out = Tee { out: writer, observers: std::sync::Arc::clone(&observers) };
                let socket = socket.clone();
                std::thread::spawn(move || {
                    if surfaces_profile() {
                        let _ = write_json(
                            &mut out,
                            &json!({"type":"surface_open","surface":SURFACE,"place":"right",
                                    "width":16,"height":4}),
                        );
                        let _ = write_json(&mut out, &surface_rows("row four"));
                    }
                    let _ = serve_commands(reader, &mut out, true);
                    end_root(&socket);
                });
            }
            _ => {}
        }
    }
    let _ = std::fs::remove_file(&socket);
    Ok(())
}

#[cfg(unix)]
fn observe(
    observers: &Observers,
    stream: std::os::unix::net::UnixStream,
    mut reader: impl io::BufRead + Send + 'static,
) {
    let handle: Observer = std::sync::Arc::new(std::sync::Mutex::new(stream));
    observers
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .push(std::sync::Arc::clone(&handle));
    std::thread::spawn(move || loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let asked = serde_json::from_str::<Value>(line.trim()).ok();
        if asked.is_some_and(|value| value["type"] == "shutdown") {
            let mut stream = handle.lock().unwrap_or_else(|error| error.into_inner());
            if stream
                .write_all(OBSERVER_REFUSED)
                .and_then(|()| stream.flush())
                .is_err()
            {
                return;
            }
        }
    });
}

fn serve_commands(input: impl BufRead, out: &mut impl Write, paged: bool) -> io::Result<()> {
    let mut thinking = "off".to_string();
    let mut model = "grok-4.6".to_string();
    let mut session_name = String::new();
    let mut history = Paged::seeded();
    let levels = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
    for line in input.lines() {
        let line = line?;
        if line.is_empty() {
            continue;
        }
        let Ok(cmd) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let typ = cmd.get("type").and_then(Value::as_str).unwrap_or("");
        let id = cmd.get("id").cloned();
        match typ {
            "prompt" | "steer" | "follow_up" => {
                let message = cmd.get("message").and_then(Value::as_str).unwrap_or("");
                write_json(out, &ok(id.clone(), typ, None))?;
                if paged {
                    history.commit(message);
                    write_json(out, &json!({"type":"agent_start"}))?;
                    if history.streamed {
                        stream_turn(out)?;
                    }
                    if message.starts_with(HOLD) {
                        std::thread::sleep(HOLD_FOR);
                    }
                    write_json(out, &json!({"type":"agent_settled"}))?;
                } else {
                    emit_turn(out, message)?;
                }
            }
            "shutdown" => return Ok(()),
            other => handle_command(
                out,
                other,
                &cmd,
                id,
                &mut thinking,
                &mut model,
                &mut session_name,
                &mut history,
                &levels,
            )?,
        }
    }
    Ok(())
}

fn session_id() -> String {
    format!("{:08x}-0000-4000-8000-{:012x}", process::id(), process::id())
}

#[cfg(unix)]
fn instance_id() -> String {
    format!("{:08x}-0000-4000-9000-{:012x}", process::id(), process::id())
}

const HOLD: &str = "HOLD:";

const HOLD_FOR: std::time::Duration = std::time::Duration::from_millis(2_500);

const SURFACE: &str = "fx";

const SURFACE_CLOSE: &str = "fx-close";

fn surfaces_profile() -> bool {
    env::var("OX_FIXTURE_PROFILE").as_deref() == Ok("surfaces")
}

fn stdio_only_profile() -> bool {
    env::var("OX_FIXTURE_PROFILE").as_deref() == Ok("stdio-only")
}

fn paged_stream_profile() -> bool {
    env::var("OX_FIXTURE_PROFILE").as_deref() == Ok("paged-stream")
}

fn reader_profile() -> bool {
    env::var("OX_FIXTURE_PROFILE").as_deref() == Ok("reader")
}

const READER_MORE: &str = "nothing earlier to show";

const STREAM_DELTAS: [&str; 3] = ["fixture ", "streamed ", "reply"];

fn streamed_reply() -> String {
    STREAM_DELTAS.concat()
}

fn stream_turn(out: &mut impl Write) -> io::Result<()> {
    write_json(
        out,
        &json!({"type":"message_start","message":{"role":"assistant","content":[]}}),
    )?;
    for delta in STREAM_DELTAS {
        write_json(
            out,
            &json!({"type":"message_update",
                    "assistantMessageEvent":{"type":"text_delta","contentIndex":0,"delta":delta}}),
        )?;
    }
    write_json(out, &json!({"type":"message_end"}))
}

fn surface_rows(last: &str) -> Value {
    json!({"type":"surface_rows","surface":SURFACE,"rows":[
        "fixture zone",
        "row two",
        format!("\x1b[2J\rHOSTILE{}", "X".repeat(200)),
        last,
    ]})
}

fn surface_answer(cmd: &Value) -> String {
    match cmd.get("kind").and_then(Value::as_str).unwrap_or("") {
        "click" => format!(
            "clicked r{} c{}",
            cmd.get("row").and_then(Value::as_u64).unwrap_or(0),
            cmd.get("col").and_then(Value::as_u64).unwrap_or(0)
        ),
        "key" => format!(
            "key {}",
            cmd.get("key").and_then(Value::as_str).unwrap_or("")
        ),
        "scroll" => format!(
            "scroll {}",
            cmd.get("delta").and_then(Value::as_i64).unwrap_or(0)
        ),
        other => format!("kind {other}"),
    }
}

const HISTORY_REVISION: i64 = 7;

const FORK_COMMAND: &str = "fx-fork";

struct Paged {
    revision: i64,
    entries: Vec<Value>,
    turns: u64,
    streamed: bool,
}

impl Paged {
    fn seeded() -> Self {
        Self {
            revision: HISTORY_REVISION,
            entries: vec![
                json!({"id":"u1","type":"message",
                    "message":{"role":"user","content":[{"type":"text","text":"hello"}]}}),
                json!({"id":"a1","parentId":"u1","type":"message",
                    "message":{"role":"assistant","content":[{"type":"text","text":"fixture reply"}]}}),
                json!({"id":"u2","parentId":"a1","type":"message",
                    "message":{"role":"user","content":[{"type":"text","text":"again"}]}}),
            ],
            turns: 0,
            streamed: paged_stream_profile(),
        }
    }

    fn leaf(&self) -> Option<String> {
        self.entries
            .last()
            .and_then(|entry| entry["id"].as_str())
            .map(str::to_owned)
    }

    fn commit(&mut self, message: &str) {
        self.turns += 1;
        let index = self.entries.len();
        let mut user = json!({"id": format!("u{index}"), "type":"message",
            "message":{"role":"user","content":[{"type":"text","text": message}]}});
        if let Some(parent) = self.leaf() {
            user["parentId"] = json!(parent);
        }
        self.entries.push(user);
        let text = if self.streamed {
            streamed_reply()
        } else {
            format!("fixture reply {}", self.turns)
        };
        self.entries.push(json!({"id": format!("a{index}"),
            "parentId": format!("u{index}"), "type":"message",
            "message":{"role":"assistant","content":[{"type":"text","text": text}]}}));
        if self.streamed {
            self.revision += 1;
        }
    }

    fn fork(&mut self) {
        self.revision += 1;
        self.entries = vec![
            json!({"id":"u1","type":"message",
                "message":{"role":"user","content":[{"type":"text","text":"hello"}]}}),
            json!({"id":"a1","parentId":"u1","type":"message",
                "message":{"role":"assistant","content":[{"type":"text","text":"forked reply"}]}}),
        ];
    }

    fn page(&self, after: usize, limit: usize) -> Value {
        let start = after.min(self.entries.len());
        let end = start.saturating_add(limit).min(self.entries.len());
        let mut data = json!({"revision": self.revision, "entries": self.entries[start..end]});
        if end < self.entries.len() {
            data["nextAfter"] = json!(end);
        } else if let Some(leaf) = self.leaf() {
            data["leafId"] = json!(leaf);
        }
        data
    }
}

#[cfg(unix)]
fn write_journal_header(home: &std::path::Path, id: &str) -> io::Result<std::path::PathBuf> {
    let root = ox_protocol::paths::sessions_root(home, None);
    std::fs::create_dir_all(&root)?;
    let path = root.join(format!("2026-01-01T00-00-00.000Z_{id}.jsonl"));
    let header = json!({"type":"session_header","id": id,
        "cwd": env::current_dir().unwrap_or_default().to_string_lossy(),
        "host":"ox-fixture-runtime"});
    std::fs::write(&path, format!("{header}\n"))?;
    Ok(path)
}

fn hello(attached: bool, history: History) -> io::Result<Value> {
    let session = SessionInfo {
        id: session_id(),
        cwd: env::current_dir()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        attached,
    };
    let identity = |generation: &str| HostIdentity {
        name: "ox-fixture-runtime".to_owned(),
        generation: generation.to_owned(),
        version: env!("OPENCLIS_CARD_VERSION").to_owned(),
    };
    let paged = matches!(history, History::Paged);
    let mut profile = HostProfile::full(identity("fixture"), session, history);
    if paged && paged_stream_profile() {
        profile.host = identity("paged-stream");
    }
    if paged {
        profile.commands.push(HostCommand {
            name: FORK_COMMAND.to_owned(),
            description: "Replace the fixture branch".to_owned(),
            forward: Some(FORK_COMMAND.to_owned()),
        });
    }
    if surfaces_profile() {
        profile.host = identity("surfaces");
        profile.commands = vec![HostCommand {
            name: SURFACE_CLOSE.to_owned(),
            description: "Close the fixture zone".to_owned(),
            forward: Some(SURFACE_CLOSE.to_owned()),
        }];
    }
    if stdio_only_profile() {
        profile.host = identity("stdio-only");
        profile.commands = vec![HostCommand {
            name: "ping".to_owned(),
            description: "Answer pong".to_owned(),
            forward: Some("ping".to_owned()),
        }];
        profile.header = vec![
            "fixture host".to_owned(),
            "Enter send · Escape cancel".to_owned(),
        ];
    }
    if env::var("OX_FIXTURE_PROFILE").as_deref() == Ok("narrow") {
        profile.host = identity("narrow");
        profile.capabilities = [Capability::Prompt, Capability::Abort].into_iter().collect();
        profile.commands = vec![HostCommand {
            name: "ping".to_owned(),
            description: "Answer pong".to_owned(),
            forward: Some("ping".to_owned()),
        }];
        profile.header = vec![
            "fixture host".to_owned(),
            "Enter send · Escape cancel".to_owned(),
        ];
    }
    if reader_profile() {
        profile.host = identity("reader");
        profile.capabilities.clear();
        profile.commands = vec![HostCommand {
            name: "more".to_owned(),
            description: "show earlier blocks".to_owned(),
            forward: Some("more".to_owned()),
        }];
        profile.header = vec![
            "fixture reader".to_owned(),
            "read-only · /more earlier".to_owned(),
        ];
        profile.stream = false;
    }
    profile.to_hello().map_err(io::Error::other)
}

#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
fn handle_command(
    out: &mut impl Write,
    typ: &str,
    cmd: &Value,
    id: Option<Value>,
    thinking: &mut String,
    model: &mut String,
    session_name: &mut String,
    history: &mut Paged,
    levels: &[&str],
) -> io::Result<()> {
    match typ {
        "abort" => write_json(out, &ok(id, "abort", None)),
        "abort_compaction" => write_json(out, &ok(id, "abort_compaction", None)),
        "abort_retry" => write_json(out, &ok(id, "abort_retry", None)),
        "abort_bash" => write_json(out, &ok(id, "abort_bash", None)),
        "get_state" => write_json(
            out,
            &ok(
                id,
                "get_state",
                Some(json!({
                    "model": (!reader_profile() && env::var("OX_FIXTURE_PROFILE").as_deref() != Ok("narrow"))
                        .then(|| json!({"provider":"xai","id":model})),
                    "thinkingLevel": thinking,
                    "isStreaming": false,
                    "isCompacting": false,
                    "steeringMode": "all",
                    "followUpMode": "one-at-a-time",
                    "sessionId": "fixture-session",
                    "sessionFile": "fixture.jsonl",
                    "sessionName": session_name,
                    "autoCompactionEnabled": true,
                    "messageCount": 0,
                    "pendingMessageCount": 0
                })),
            ),
        ),
        "get_available_thinking_levels" => write_json(
            out,
            &ok(
                id,
                "get_available_thinking_levels",
                Some(json!({"levels": levels})),
            ),
        ),
        "get_available_models" => write_json(
            out,
            &ok(
                id,
                "get_available_models",
                Some(json!({"models":[{"provider":"xai","id": model}]})),
            ),
        ),
        "set_thinking_level" => {
            let level = cmd.get("level").and_then(Value::as_str).unwrap_or("");
            *thinking = level.to_string();
            write_json(out, &ok(id, "set_thinking_level", None))
        }
        "cycle_thinking_level" => {
            let i = levels
                .iter()
                .position(|level| *level == thinking)
                .unwrap_or(0);
            *thinking = levels[(i + 1) % levels.len()].to_string();
            write_json(
                out,
                &ok(id, "cycle_thinking_level", Some(json!({"level": thinking}))),
            )
        }
        "set_model" => {
            let model_id = cmd.get("modelId").and_then(Value::as_str).unwrap_or("");
            *model = model_id.to_string();
            let provider = cmd.get("provider").and_then(Value::as_str).unwrap_or("xai");
            write_json(
                out,
                &ok(
                    id,
                    "set_model",
                    Some(json!({"provider": provider, "id": model})),
                ),
            )
        }
        "cycle_model" => write_json(
            out,
            &ok(
                id,
                "cycle_model",
                Some(json!({
                    "model":{"provider":"xai","id": model},
                    "thinkingLevel": thinking,
                    "isScoped": false
                })),
            ),
        ),
        "new_session" => write_json(
            out,
            &ok(id, "new_session", Some(json!({"cancelled": false}))),
        ),
        "bash" => {
            let command = cmd.get("command").and_then(Value::as_str).unwrap_or("");
            write_json(
                out,
                &ok(
                    id,
                    "bash",
                    Some(json!({
                        "output": format!("FIXTURE:{command}"),
                        "exitCode": 0,
                        "cancelled": false,
                        "truncated": false
                    })),
                ),
            )
        }
        "get_tree" => write_json(
            out,
            &ok(
                id,
                "get_tree",
                Some(json!({
                    "leafId": "e2",
                    "tree": [{
                        "entry": {
                            "id": "e1",
                            "type": "message",
                            "message": {"role": "user", "content": [{"type": "text", "text": "hello"}]}
                        },
                        "children": [{
                            "entry": {
                                "id": "e2",
                                "type": "message",
                                "message": {"role": "assistant", "content": [{"type": "text", "text": "hi"}]}
                            },
                            "children": []
                        }]
                    }]
                })),
            ),
        ),
        "get_snapshot" => write_json(
            out,
            &ok(
                id,
                "get_snapshot",
                Some(json!({"historyRevision": history.revision})),
            ),
        ),
        "get_history" => {
            let after = cmd.get("after").and_then(Value::as_u64).unwrap_or(0);
            let limit = cmd.get("limit").and_then(Value::as_u64).unwrap_or(32);
            let page = history.page(
                usize::try_from(after).unwrap_or(usize::MAX),
                usize::try_from(limit).unwrap_or(usize::MAX),
            );
            write_json(out, &ok(id, "get_history", Some(page)))
        }
        "get_session_stats" => write_json(
            out,
            &ok(
                id,
                "get_session_stats",
                Some(json!({
                    "sessionId": "fixture-session",
                    "sessionFile": "fixture.jsonl",
                    "totalMessages": 2,
                    "userMessages": 1,
                    "assistantMessages": 1,
                    "toolCalls": 0,
                    "toolResults": 0,
                    "tokens": {"input":10,"output":4,"cacheRead":0,"cacheWrite":0,"total":14},
                    "cost": 0
                })),
            ),
        ),
        "get_fork_messages" => write_json(
            out,
            &ok(
                id,
                "get_fork_messages",
                Some(json!({"messages":[{"entryId":"e1","text":"hello"}]})),
            ),
        ),
        "fork" => write_json(
            out,
            &ok(
                id,
                "fork",
                Some(json!({"text": "hello", "cancelled": false})),
            ),
        ),
        "clone" => write_json(out, &ok(id, "clone", Some(json!({"cancelled": false})))),
        "import_jsonl" => {
            if let Ok(path) = env::var("OX_FIXTURE_IMPORT_SENTINEL") {
                std::fs::write(path, serde_json::to_vec(cmd).map_err(io::Error::other)?)?;
            }
            write_json(out, &ok(id, "import_jsonl", Some(json!({"cancelled":false}))))
        }
        "export_jsonl" => {
            if let Ok(path) = env::var("OX_FIXTURE_EXPORT_SENTINEL") {
                std::fs::write(path, serde_json::to_vec(cmd).map_err(io::Error::other)?)?;
            }
            write_json(out, &ok(id, "export_jsonl", Some(json!({"path":cmd["outputPath"]}))))
        }
        "switch_session" => write_json(
            out,
            &ok(id, "switch_session", Some(json!({"cancelled": false}))),
        ),
        "get_messages" => write_json(
            out,
            &ok(
                id,
                "get_messages",
                Some(json!({"messages":[{"role":"user","content":"hi"}]})),
            ),
        ),
        "get_last_assistant_text" => write_json(
            out,
            &ok(
                id,
                "get_last_assistant_text",
                Some(json!({"text": "FIXTURE:hi"})),
            ),
        ),
        "export_html" => {
            let path = cmd
                .get("outputPath")
                .and_then(Value::as_str)
                .unwrap_or("session.html");
            if path != "session.html" {
                let _ = std::fs::write(path, "<html>fixture share</html>\n");
            }
            write_json(out, &ok(id, "export_html", Some(json!({"path": path}))))
        }
        "set_session_name" => {
            let name = cmd.get("name").and_then(Value::as_str).unwrap_or("").trim();
            *session_name = name.to_string();
            write_json(out, &ok(id, "set_session_name", None))
        }
        "compact" => write_json(
            out,
            &ok(
                id,
                "compact",
                Some(json!({"summary":"kept last turns","firstKeptEntryId":"0","tokensBefore":0})),
            ),
        ),
        "surface_event" => {
            write_json(out, &ok(id, "surface_event", None))?;
            write_json(out, &surface_rows(&surface_answer(cmd)))
        }
        "client_command" => {
            let command = cmd.get("command").and_then(Value::as_str).unwrap_or("").trim();
            if command.split_whitespace().next() == Some("more") && reader_profile() {
                write_json(
                    out,
                    &ok(id, "client_command", Some(json!({"lines":[READER_MORE]}))),
                )
            } else if command.split_whitespace().next() == Some("ping") {
                write_json(out, &ok(id, "client_command", Some(json!({"lines":["pong"]}))))
            } else if command.split_whitespace().next() == Some(FORK_COMMAND) {
                history.fork();
                write_json(
                    out,
                    &ok(
                        id,
                        "client_command",
                        Some(json!({"lines":[format!("fixture branch replaced at revision {}", history.revision)]})),
                    ),
                )?;
                write_json(out, &json!({"type":"agent_settled"}))
            } else if command.split_whitespace().next() == Some(SURFACE_CLOSE) {
                write_json(
                    out,
                    &ok(
                        id,
                        "client_command",
                        Some(json!({"lines":["fixture zone closed"]})),
                    ),
                )?;
                write_json(out, &json!({"type":"surface_close","surface":SURFACE}))
            } else {
                write_json(
                    out,
                    &json!({
                        "type":"response",
                        "command":"client_command",
                        "success": false,
                        "error": format!("unknown client command: {command}"),
                        "id": id
                    }),
                )
            }
        }
        _ => write_json(
            out,
            &json!({
                "type":"response",
                "command": typ,
                "success": false,
                "error": "not implemented",
                "id": id
            }),
        ),
    }
}

fn emit_turn(out: &mut impl Write, message: &str) -> io::Result<()> {
    let user = json!({"role":"user","content":[{"type":"text","text": message}]});
    write_json(out, &json!({"type":"agent_start"}))?;
    write_json(out, &json!({"type":"turn_start"}))?;
    write_json(out, &json!({"type":"message_start","message": user}))?;
    write_json(out, &json!({"type":"message_end","message": user}))?;
    if let Some(name) = message.strip_prefix("TOOL:") {
        write_json(
            out,
            &json!({
                "type":"tool_execution_start",
                "toolCallId":"1",
                "toolName": name,
                "args":{"command":"echo ok"}
            }),
        )?;
        write_json(
            out,
            &json!({
                "type":"tool_execution_end",
                "toolCallId":"1",
                "toolName": name,
                "result":{"output":"ok"},
                "isError": false
            }),
        )?;
    }
    let text = format!("FIXTURE:{message}");
    let assistant = json!({"role":"assistant","content":[{"type":"text","text": text}]});
    write_json(out, &json!({"type":"message_start","message": assistant}))?;
    write_json(out, &json!({"type":"message_end","message": assistant}))?;
    write_json(
        out,
        &json!({"type":"agent_end","messages":[],"willRetry":false}),
    )?;
    write_json(out, &json!({"type":"agent_settled"}))?;
    Ok(())
}

fn ok(id: Option<Value>, command: &str, data: Option<Value>) -> Value {
    let mut v = json!({"type":"response","command":command,"success":true});
    if let Some(id) = id {
        v["id"] = id;
    }
    if let Some(data) = data {
        v["data"] = data;
    }
    v
}

fn write_json(out: &mut impl Write, value: &Value) -> io::Result<()> {
    serde_json::to_writer(&mut *out, value)?;
    out.write_all(b"\n")?;
    out.flush()
}

