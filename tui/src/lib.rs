#![forbid(unsafe_code)]

pub mod surface;
pub mod runtime;
pub mod management;
pub mod frontend_control;
pub mod follow;
pub mod workspace_source;
mod management_host;

mod attachments;
mod activity;
mod glyphs;
mod attachment_token;
mod browse;
mod changelog;
mod editorial;
mod clipboard;
mod copy_mode;
mod ui;
mod terminal_input;
mod commands;
mod loop_control;
mod agent_view;
mod role_child;
mod entry;
mod help;
mod history;
mod home;
mod host_surfaces;
mod hotkeys;
mod keymap;
mod composer_keys;
mod composer_notes;
mod composer_packs;
mod composer_style;
mod live;
mod file_wake;
mod file_watches;
mod fresh_startup;
mod login;
mod native_surface;
mod notify;
mod program_status;
mod display;
mod paint;
mod palette;
mod color256;
mod status_style;
pub mod statusline;
mod plugins;
mod prompts;
mod rpc;
mod rpc_events;
mod selector;
mod session_commands;
mod sessions;
mod session_tree;
mod settings;
mod tmux_keys;
mod card_designs;
mod data_packs;
pub mod sidebar;
mod slash;
#[cfg(unix)]
mod socket_address;
mod resource_catalog;
mod model_picker;
mod term;
pub mod terminal_source;
pub mod prompt_selection;
pub mod ui_extensions;
pub mod ui_package_host;
mod terminal_preview;
pub mod sdk_output;
pub mod runtime_setup;
pub(crate) mod native_runtime_setup;
mod new_presentation;
mod new_source_order;
pub mod theme;
mod standalone;
mod trust;
mod update;
mod watch_panel;
mod work;
pub mod workzone_packs;

pub use crate::settings::{terminal_settings, NewCwd, ShellMode, TerminalSettings};

use crate::commands::{handle_input, refresh_state, Action};
use crate::login::{spawn_login, spawn_logout};
use crate::paint::Transcript;
use crate::rpc::RuntimeClient;
use crate::rpc_events::wait_settled;
use std::env;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

pub fn run(args: &[String]) -> i32 {
    run_with(args, sidebar::source::from_env())
}

#[must_use]
pub fn run_standalone(args: &[String]) -> i32 {
    standalone::run(args)
}

#[must_use]
pub fn run_with(args: &[String], source: Box<dyn sidebar::SidebarSource>) -> i32 {
    run_with_sources(args, source, Box::new(terminal_source::NoTerminals))
}

pub enum SessionCommand<'a> {
    Pick,
    Open(&'a str),
    New,
}

#[must_use]
pub fn run_session(command: SessionCommand<'_>, start: &[String], source: Box<dyn sidebar::SidebarSource>) -> i32 {
    let runtime = resolve_runtime_bin().ok();
    let result = match command {
        SessionCommand::New => {
            let extra: Vec<String> = std::iter::once("--new".into()).chain(start.iter().cloned()).collect();
            term::run_session(runtime.as_deref(), &extra, source)
        }
        SessionCommand::Pick => browse::run_session(runtime.as_deref(), None, start, source),
        SessionCommand::Open(id) => browse::run_session(runtime.as_deref(), Some(id), start, source),
    };
    exit_code(result)
}

pub fn name_product(name: &str, version: &str) {
    hotkeys::name_product(name, version);
}

#[must_use]
pub fn chords() -> Vec<(String, String)> {
    settings::leader()
        .chords()
        .into_iter()
        .map(|(keys, what)| (keys, what.to_owned()))
        .collect()
}

pub use keymap::{KeybindingsLayerInfo, KeybindingsReport};

#[must_use]
pub fn keybindings_report() -> KeybindingsReport {
    settings::keybindings_report()
}

#[must_use]
pub fn run_with_sources(
    args: &[String],
    sidebar: Box<dyn sidebar::SidebarSource>,
    terminals: Box<dyn terminal_source::TerminalSource>,
) -> i32 {
    run_with_sources_and_control(args, sidebar, terminals, None)
}

#[must_use]
pub fn run_with_sources_and_control(
    args: &[String],
    sidebar: Box<dyn sidebar::SidebarSource>,
    terminals: Box<dyn terminal_source::TerminalSource>,
    control: Option<Box<dyn frontend_control::FrontendControl>>,
) -> i32 {
    exit_code(dispatch_with_control(args, sidebar, terminals, control))
}

fn exit_code(result: Result<i32, String>) -> i32 {
    match result {
        Ok(code) => code,
        Err(message) => {
            if message.starts_with(crate::clipboard::TERMINAL_OUTPUT_STOPPED) { return 2; }
            if crate::term::is_terminal_disconnect_str(&message) {
                return 0;
            }
            eprintln!("ox: {message}");
            2
        }
    }
}

const HELP: &str = "\
ox — the painter for a host that speaks the ox profile.

Usage:
  ox                        open the TUI with a new session
  ox --once <prompt> [@file]  run one prompt, print what came back, exit; into
                            a pipe or a file only the answer is printed
  ox list                   browse this machine's sessions and live roots
  ox update [--check]       update ox through its installer
  ox --login [provider]     ask the host to store credentials
  ox --logout [provider]    ask the host to drop them
  ox <word> ...             ask the engine: login, logged-in, hooks, mcp, status,
                            start, stop, restart, logs, resident, remote, send;
                            ox-runtime --help tells what each one does

Options:
  --model <provider/id>     the model of the session it opens
  --thinking <level>        its thinking level
  --inline                  paint into the terminal's own scrollback
  --fresh-root-descriptor <path>  explicitly start a keyed native root from a private descriptor
  --session <id|path>       attach to, or start, that session
  --new                     start a new session at once
  --clean                   send only OX's own prompt and tools: no skills,
                            context files, SYSTEM.md, APPEND_SYSTEM.md or MCP
                            and process tools
  --session-dir <dir>       read and write sessions under that directory
  --version                 print this painter's version
  -h, --help                print this page

Environment:
  OX_RUNTIME_BIN            the host binary to run as `<bin> rpc`; without it,
                            the ox-runtime beside this executable
  OX_HOME                   the OX root (default ~/.ox): sessions, sockets,
                            settings and credentials
  OX_CODING_AGENT_DIR       that root, for sessions and settings only
  OX_CODING_AGENT_SESSION_DIR  where sessions are read and written
  OX_CLEAN=1                what --clean sets for every runtime started here
  VISUAL, EDITOR            the editor a draft is handed to
  NO_COLOR                  paint without colour

Commands and shortcuts live in the session: /help and /hotkeys list the ones \
this host offers.";

fn dispatch_with_control(
    args: &[String],
    source: Box<dyn sidebar::SidebarSource>,
    terminals: Box<dyn terminal_source::TerminalSource>,
    control: Option<Box<dyn frontend_control::FrontendControl>>,
) -> Result<i32, String> {
    if args == ["--notice"] {
        print!("{}\n{}", include_str!("../../NOTICE"), include_str!("../../LICENSE"));
        return Ok(0);
    }
    if args == ["--version"] {
        println!(
            "ox {} (ox-tui) | {}",
            env!("OPENCLIS_CARD_VERSION"),
            option_env!("OX_TUI_BUILD_ID").unwrap_or("source-build"),
        );
        return Ok(0);
    }
    if args == ["--help"] || args == ["-h"] {
        println!("{HELP}");
        return Ok(0);
    }
    if let Some((_, rest)) = args.split_first().filter(|(verb, _)| *verb == "update") {
        return Ok(crate::update::run(rest));
    }
    if args.iter().any(|arg| arg == "--clean") {
        env::set_var("OX_CLEAN", "1");
    }
    let args: Vec<String> = args.iter().filter(|arg| *arg != "--clean").cloned().collect();
    let (fresh, ordinary) = crate::fresh_startup::take_flag(&args)?;
    if let Some(path) = fresh {
        let runtime = resolve_runtime_bin_for_launch(true)?;
        let extra = vec![crate::fresh_startup::FLAG.into(), path.to_string_lossy().into_owned()];
        return if ordinary == ["--inline"] {
            term::run_inline_control(Some(&runtime), &extra, source, terminals, control)
        } else {
            term::run_interactive_control(Some(&runtime), &extra, source, terminals, control)
        };
    }
    let (session, session_dir, new, rest) = crate::sessions::take_session_flags(&ordinary)?;
    if rest.first().map(String::as_str) == Some("list") {
        if rest.len() != 1 || session.is_some() || session_dir.is_some() {
            return Err("list accepts no arguments".into());
        }
        return crate::browse::run_control(resolve_runtime_bin().ok().as_deref(), source, terminals, control);
    }
    if ordinary.first().is_some_and(|word| !word.starts_with('-')) {
        return ask_engine(&ordinary);
    }
    let (start, rest) = crate::sessions::take_start_flags(rest)?;
    if let Some(argument) = rest.first() {
        if !matches!(argument.as_str(), "--login" | "--logout" | "--once" | "--inline") {
            return Err(format!("Unknown argument: {argument}. Use --help for usage."));
        }
        if matches!(argument.as_str(), "--login" | "--logout") && rest.len() > 2 {
            return Err(format!("{argument} accepts at most one provider"));
        }
    }
    if let Some(dir) = session_dir {
        env::set_var("OX_CODING_AGENT_SESSION_DIR", dir);
    }
    let named = rpc_extra_args(session.as_deref());
    let extra: Vec<String> = named.iter().cloned().chain(new.then(|| "--new".to_owned())).chain(start.iter().cloned()).collect();
    if rest.first().map(String::as_str) == Some("--inline") {
        let (chosen, left) = crate::sessions::take_start_flags(rest[1..].to_vec())?;
        if !left.is_empty() { return Err("--inline accepts session flags only".into()); }
        let extra: Vec<String> = extra.into_iter().chain(chosen).collect();
        return term::run_inline_control(resolve_runtime_bin().ok().as_deref(), &extra, source, terminals, control);
    }
    if rest.first().map(String::as_str) == Some("--login") {
        return spawn_login(&resolve_runtime_bin()?, rest.get(1).map(String::as_str), None);
    }
    if rest.first().map(String::as_str) == Some("--logout") {
        return spawn_logout(&resolve_runtime_bin()?, rest.get(1).map(String::as_str), None);
    }
    if rest.first().map(String::as_str) == Some("--once") {
        let (message, images) = attachments::prepare(rest.get(1..).unwrap_or_default())?;
        if message.trim().is_empty() && images.is_empty() {
            return Err("--once needs a prompt".into());
        }
        return run_once(&resolve_runtime_bin()?, &named, &start, message.trim(), &images);
    }
    term::run_interactive_control(resolve_runtime_bin().ok().as_deref(), &extra, source, terminals, control)
}

fn ask_engine(words: &[String]) -> Result<i32, String> {
    let runtime = resolve_runtime_bin()?;
    let status = std::process::Command::new(&runtime).args(words).status()
        .map_err(|error| format!("{}: {error}", runtime.display()))?;
    Ok(status.code().unwrap_or(1))
}

fn run_once(
    runtime: &Path,
    extra: &[String],
    start: &[String],
    message: &str,
    images: &[serde_json::Value],
) -> Result<i32, String> {
    env::set_var("OX_ONCE", "1");
    let mut client = RuntimeClient::spawn(runtime, extra)?;
    let mut transcript = Transcript::default();
    let theme_problem = theme::load();
    transcript.load_look();
    if let Some(problem) = theme_problem { transcript.show_warning(&problem); }
    let (design, diagnostic) = card_designs::load_committed();
    transcript.set_card_design(design);
    if let Some(diagnostic) = diagnostic { transcript.show_warning(&diagnostic); }
    refresh_state(&mut client, &mut transcript)?;
    let named = |flag: &str| start.iter().position(|argument| argument == flag).and_then(|at| start.get(at + 1)).cloned();
    if let Some(chosen) = commands::chosen_at_start(&transcript.models, named("--model"), named("--thinking"))? {
        let id = client.send(chosen)?;
        let response = crate::rpc_events::wait_response(&mut client, &mut transcript, &id)?;
        if response["success"] != true { return Err(response["error"].as_str().unwrap_or("Model change unanswered").to_owned()); }
        transcript.apply_response(&response);
    }
    transcript.operation_failed = false;
    match handle_input(&mut client, &mut transcript, message, false, None)? {
        Action::Prompt(prompt) => {
            transcript.last_assistant_source.clear();
            if images.is_empty() {
                client.prompt(&prompt)?;
            } else {
                client.send(ox_protocol::ui::Intent::Prompt {
                    message: prompt,
                    images: images.to_vec(),
                })?;
            }
            wait_settled(&mut client, &mut transcript)?;
            if !std::io::stdout().is_terminal() {
                return Ok(print_answer(&transcript));
            }
        }
        Action::Login(provider) => {
            return spawn_login(runtime, provider.as_deref(), crate::login::AuthTarget::from_client(&mut client).as_ref());
        }
        Action::PickLogin(_) => {}
        Action::Logout(provider) => {
            return spawn_logout(runtime, provider.as_deref(), crate::login::AuthTarget::from_client(&mut client).as_ref());
        }
        Action::PickLogout(_) => {}
        Action::RoleChild(_) => { transcript.show_warning("Role child chooser requires the interactive UI"); },
        Action::Reconnect(transition) => {
            let target = transition.target;
            transcript.record([format!("Session ready: {} · endpoint {}", target.session_id, target.socket_path)]);
        }
        Action::Management => { transcript.show_status("Task management is available in the interactive UI via /tasks"); },
        Action::ToggleRoots => {
            transcript.show_warning("/roots opens a panel in the interactive UI");
        }
        Action::ToggleWatch => {
            transcript.show_warning("/watch opens a panel in the interactive UI");
        }
        Action::NewRoot => {
            transcript.show_warning("/new-root starts a root from the interactive UI");
        }
        Action::Menu => {
            transcript.show_warning("/menu opens the painter's menu in the interactive UI");
        }
        Action::Sidebar { .. } => {
            transcript.show_warning("/sidebar acts on the sidebar in the interactive UI");
        }
        Action::EditorialMenu { .. } => {}
        Action::ReadEditorial { title: _, markdown } => {
            transcript.record(crate::editorial::render(&markdown));
        }
        Action::Quit
        | Action::Done
        | Action::KeepDraft
        | Action::PickThinking
        | Action::PickModel(_)
        | Action::PickTree
        | Action::PickResume
        | Action::PickFork { .. }
        | Action::PickTrust
        | Action::PickSettings
        | Action::PickDetail
        | Action::PickScoped
        | Action::PickHelp
        | Action::PickImport(_) => {}
    }
    while let Some(id) = transcript.skill_catalog.pending.as_ref().or(transcript.template_catalog.pending.as_ref()).map(|pending| pending.0.clone()) {
        let response = crate::rpc_events::wait_response(&mut client, &mut transcript, &id)?;
        transcript.apply_response(&response);
    }
    let width = term::output_width();
    for line in transcript.output_lines(width).as_ref() {
        println!("{line}");
    }
    for line in transcript.work_state_rows(width) {
        println!("{line}");
    }
    println!("{}", transcript.footer_line());
    Ok(if transcript.operation_failed { 1 } else { 0 })
}

fn print_answer(transcript: &Transcript) -> i32 {
    let answer = transcript.last_assistant_source.trim_end();
    if let Some(error) = &transcript.last_error {
        eprintln!("{error}");
        return 1;
    }
    if answer.is_empty() {
        eprintln!("The model ended without an answer");
        return 1;
    }
    let _ = writeln!(std::io::stdout(), "{answer}");
    0
}

fn rpc_extra_args(session: Option<&str>) -> Vec<String> {
    let mut extra = Vec::new();
    if let Some(session) = session.filter(|value| !value.is_empty()) {
        extra.push("--session".into());
        extra.push(session.to_string());
        return extra;
    }
    if let Ok(session) = env::var("MONOLEX_RUNTIME_SESSION") {
        if !session.is_empty() {
            extra.push("--session".into());
            extra.push(session);
        }
    }
    extra
}

fn resolve_runtime_bin() -> Result<PathBuf, String> {
    resolve_runtime_bin_for_launch(false)
}

fn resolve_runtime_bin_for_launch(fresh: bool) -> Result<PathBuf, String> {
    let beside = env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    runtime_bin_for_launch(
        runtime_override(env::var("OX_RUNTIME_BIN"))?,
        crate::settings::hosts,
        beside.as_deref(),
        fresh,
    )
}

fn runtime_override(value: Result<String, env::VarError>) -> Result<Option<String>, String> {
    match value {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => Err("OX_RUNTIME_BIN is not valid Unicode; explicit runtime was not selected".into()),
    }
}

fn runtime_bin_for_launch(
    named: Option<String>,
    hosts: impl FnOnce() -> crate::settings::Hosts,
    beside: Option<&Path>,
    fresh: bool,
) -> Result<PathBuf, String> {
    let hosts = if fresh { crate::settings::Hosts::default() } else { hosts() };
    runtime_bin_from(named, &hosts, beside)
}

fn runtime_bin_from(
    named: Option<String>,
    hosts: &crate::settings::Hosts,
    beside: Option<&Path>,
) -> Result<PathBuf, String> {
    if let Some(bin) = named {
        let path = PathBuf::from(&bin);
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!("OX_RUNTIME_BIN is not an executable file: {bin}"));
    }
    if let Some(host) = hosts.default_host() {
        if host.bin.is_file() {
            return Ok(host.bin.clone());
        }
        return Err(format!(
            "host {}: bin is not an executable file: {}",
            host.name,
            host.bin.display()
        ));
    }
    if let Some(directory) = beside {
        let sibling = directory.join(format!("ox-runtime{}", env::consts::EXE_SUFFIX));
        if sibling.is_file() {
            return Ok(sibling);
        }
    }
    if let Some(found) = runtime_bin_on_path() {
        return Ok(found);
    }
    Err("ox-runtime not found; install ox-runtime, build both workspace binaries, or set OX_RUNTIME_BIN".into())
}

fn runtime_bin_on_path() -> Option<PathBuf> {
    let name = format!("ox-runtime{}", env::consts::EXE_SUFFIX);
    let started = env::args_os().next().and_then(|program| Path::new(&program).parent().map(Path::to_path_buf));
    env::var_os("PATH")
        .map(|path| env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .chain(started)
        .map(|dir| dir.join(&name))
        .find(|candidate| candidate.is_absolute() && candidate.is_file())
}

fn runtime_bin_for_host(
    host: &str,
    hosts: &crate::settings::Hosts,
    default: &Path,
    named_by_env: bool,
) -> PathBuf {
    if named_by_env {
        return default.to_path_buf();
    }
    hosts
        .declared
        .iter()
        .find(|declared| declared.name == host)
        .map_or_else(|| default.to_path_buf(), |declared| declared.bin.clone())
}

pub fn ox_root_cwd(session_id: &str) -> Option<String> {
    live::survey()
        .ok()?
        .roots
        .into_iter()
        .find(|root| root.session_id == session_id && !root.cwd.is_empty())
        .map(|root| root.cwd)
}

pub fn ox_root_bin(provider: &str) -> Option<PathBuf> {
    let fallback = resolve_runtime_bin().unwrap_or_default();
    live::bin_for_provider(provider, &fallback)
}

pub fn spawn_ox_root(
    cwd: &Path,
    model_provider: Option<&str>,
    model_id: Option<&str>,
    thinking: Option<&str>,
) -> Result<sidebar::SessionId, String> {
    let bin = ox_root_bin("ox").ok_or("ox-runtime is unavailable")?;
    let mut client = rpc::RuntimeClient::spawn_root_in(&bin, &[], Some(cwd))?;
    if let (Some(mp), Some(mid)) = (model_provider.filter(|s| !s.is_empty()), model_id.filter(|s| !s.is_empty())) {
        if let Some(level) = thinking.filter(|s| !s.is_empty()) {
            let _ = client.send(ox_protocol::ui::Intent::SetModelAndThinking {
                provider: mp.to_owned(),
                model_id: mid.to_owned(),
                level: level.to_owned(),
            });
        } else {
            let _ = client.send(ox_protocol::ui::Intent::SetModel {
                provider: mp.to_owned(),
                model_id: mid.to_owned(),
                persist: None,
            });
        }
    } else if let Some(level) = thinking.filter(|s| !s.is_empty()) {
        let _ = client.send(ox_protocol::ui::Intent::SetThinkingLevel {
            level: level.to_owned(),
            persist: None,
        });
    }
    let profile = client.profile();
    if profile.session.id.is_empty() {
        return Err("OX root started without a session id".into());
    }
    let (provider, flavor) = if profile.host.generation == "v1" { ("oxv1", "oxv1-cli") } else { ("ox", "ox-cli") };
    Ok(sidebar::SessionId::new(provider, flavor, &profile.session.id))
}

#[cfg(feature = "work-model")]
pub mod work_model_source;

#[cfg(feature = "work-model-design")]
pub mod work_model_design;
