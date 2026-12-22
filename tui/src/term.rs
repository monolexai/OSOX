mod compose;
#[cfg(feature = "work-model")]
pub(crate) mod work_model_design;
pub(crate) mod controller;
mod custom_command;
mod device;
mod terminal_hold;
mod editor;
pub(crate) mod frame;
mod history;
mod inline;
mod input;
pub(crate) mod leader;
mod receipt;
mod render;
mod navigation_rail;

mod runtime_events;
mod screen;
mod scrollback;
pub(crate) mod side_zone;
pub(crate) mod sides;
pub(super) use side_zone::Viewport;
pub(crate) use frame::{Frame as EntryFrame, Press};
pub(super) use device::{frame_line, DeviceInfo};
use runtime_events::abort_rpc_for;
pub(super) use side_zone::{ZONE_MAX, ZONE_WIDEST};
mod selection;
use selection::{
    invert_selection_line, osc8_href_at_column, prefer_selection_copy, CellPos, MouseSelect,
};
use editor::{logical_line_range, JumpDir, LastAction, LineEditor};
use history::History;
use input::{apply_paste_in, handle_key, handle_palette_key, submit_line, KeyAction, PaletteAction};
use crate::commands::{
    apply_setting_rpc, confirm_pick, copy_selected_overlay, copy_selection_text, fork_overlay,
    import_overlay, refresh_state, resume_overlay, scoped_overlay, settings_overlay, tree_overlay,
    trust_overlay,
};
use crate::paint::Transcript;


use crate::login::asking::{Asking, Question, Refusal};
use crate::plugins;
use crate::rpc::RuntimeClient;
use crate::selector::{Kind, Overlay, OverlayAction};
use crate::slash::{self, SlashPalette};
use lib_terminal_io::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEventKind};
use ox_protocol::ui::Capability;
use std::env;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn open_url(target: &str) {
    if let Ok(path) = env::var("OX_OPEN_PATH") {
        if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{target}");
        }
        return;
    }
    let (cmd, args): (&str, &[&str]) = match env::consts::OS {
        "macos" => ("open", &[target][..]),
        "windows" => ("rundll32", &["url.dll,FileProtocolHandler", target][..]),
        _ => ("xdg-open", &[target][..]),
    };
    let _ = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn fullscreen_home_end(ctrl: bool, code: KeyCode) -> Option<FullscreenHomeEnd> {
    match (ctrl, code) {
        (false, KeyCode::Home) => Some(FullscreenHomeEnd::ViewportTop),
        (false, KeyCode::End) => Some(FullscreenHomeEnd::ViewportBottom),
        (true, KeyCode::Home | KeyCode::End) => Some(FullscreenHomeEnd::Editor),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FullscreenHomeEnd {
    ViewportTop,
    ViewportBottom,
    Editor,
}

pub fn run_interactive_control(
    runtime_bin: Option<&Path>, extra: &[String],
    source: Box<dyn crate::sidebar::SidebarSource>,
    terminals: Box<dyn crate::terminal_source::TerminalSource>,
    control: Option<Box<dyn crate::frontend_control::FrontendControl>>,
) -> Result<i32, String> {
    controller::run(runtime_bin, extra, device::Mode::configured(), source, terminals, control, false)
}

pub(crate) fn run_session(
    runtime_bin: Option<&Path>,
    extra: &[String],
    source: Box<dyn crate::sidebar::SidebarSource>,
) -> Result<i32, String> {
    controller::run(
        runtime_bin, extra, device::Mode::configured(), source,
        Box::new(crate::terminal_source::NoTerminals), None, true,
    )
}

pub fn run_connected_control(
    runtime_bin: Option<&Path>, client: RuntimeClient,
    source: Box<dyn crate::sidebar::SidebarSource>,
    terminals: Box<dyn crate::terminal_source::TerminalSource>,
    control: Option<Box<dyn crate::frontend_control::FrontendControl>>,
) -> Result<i32, String> {
    controller::run_client(runtime_bin, client, device::Mode::configured(), source, terminals, control, false)
}

pub(crate) fn run_session_client(
    runtime_bin: Option<&Path>,
    client: RuntimeClient,
    source: Box<dyn crate::sidebar::SidebarSource>,
) -> Result<i32, String> {
    controller::run_client(
        runtime_bin, client, device::Mode::configured(), source,
        Box::new(crate::terminal_source::NoTerminals), None, true,
    )
}

pub fn run_inline_control(
    runtime_bin: Option<&Path>, extra: &[String],
    source: Box<dyn crate::sidebar::SidebarSource>,
    terminals: Box<dyn crate::terminal_source::TerminalSource>,
    control: Option<Box<dyn crate::frontend_control::FrontendControl>>,
) -> Result<i32, String> {
    controller::run(runtime_bin, extra, device::Mode::Inline, source, terminals, control, false)
}

#[allow(clippy::too_many_arguments)]
fn run_login_child(
    runtime_bin: &Path,
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    provider: Option<&str>,
    name: &str,
    api_key: bool,
    prev_frame: &mut Vec<String>,
    dirty: &mut bool,
    device: &mut device::Device,
) -> Result<(), String> {
    let target = crate::login::AuthTarget::from_client(client);
    let result = crate::login::spawn_login_in_terminal(runtime_bin, provider, api_key, target.as_ref(), || device.release());
    let restored = if result.as_ref().err().is_none_or(|error| error.terminal_restored) {
        device.reacquire()
    } else { Ok(()) };
    prev_frame.clear();
    *dirty = true;
    restored?;
    let (status, destination) = match result {
        Ok(result) => result,
        Err(error) if error.terminal_restored => {
            transcript.show_error(&error.message);
            return Ok(());
        }
        Err(error) => return Err(error.message),
    };
    match crate::login::classify_status(&status) {
        crate::login::AuthExit::Success => {}
        crate::login::AuthExit::Cancelled => {
            transcript.show_status("Login cancelled");
            return Ok(());
        }
        crate::login::AuthExit::Failed => {
            transcript.show_error("Login failed");
            return Ok(());
        }
    }
    signed_in(client, transcript, provider, api_key,
        |selected| crate::login::login_success_status(name, selected, api_key, destination.as_deref()))
}

fn signed_in(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    provider: Option<&str>,
    api_key: bool,
    said: impl FnOnce(Option<&str>) -> String,
) -> Result<(), String> {
    let mut selected = None;
    let company = provider.map(crate::login::catalog_provider);
    if client.is_unattached() {
        transcript.choose_model_of = company.filter(|_| crate::hotkeys::editorial_shell()).map(str::to_owned);
    } else {
        refresh_state(client, transcript)?;
        selected = select_default_after_login(client, transcript, provider)?;
        if selected.is_none() || api_key {
            transcript.choose_model_of = company
                .filter(|company| transcript.models.iter().any(|(listed, _)| listed == company)).map(str::to_owned);
        }
    }
    transcript.show_status(&said(selected.as_deref()));
    Ok(())
}

fn submit_sign_in(
    runtime_bin: &Path,
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    overlay: &mut Option<Overlay>,
) -> Result<(), String> {
    let Some(field) = overlay.as_mut() else { return Ok(()) };
    let Some((row, key)) = field.typed() else { return Ok(()) };
    let row = row.clone();
    let target = crate::login::AuthTarget::from_client(client);
    if !row.address.is_empty() {
        match Asking::sign_in(runtime_bin, row, key.as_bytes(), target.as_ref()) {
            Ok(asking) => {
                transcript.asking = Some(asking);
                field.wait_for_answer();
            }
            Err(error) => field.refused(&error, false),
        }
        return Ok(());
    }
    match crate::login::save_key(runtime_bin, &row.id, key.as_bytes(), target.as_ref()) {
        Ok(destination) => {
            *overlay = None;
            signed_in(client, transcript, Some(&row.id), true,
                |selected| crate::login::login_success_status(&row.name, selected, true, destination.as_deref()))?;
            if transcript.choose_model_of.is_some() {
                transcript.wanted_model = row.wanted.clone();
                transcript.typed_key = Some(row);
            }
        }
        Err(said) => field.refused(&format!("The key was not saved: {said}"), false),
    }
    Ok(())
}

fn poll_asking(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    overlay: &mut Option<Overlay>,
) -> Result<bool, String> {
    let Some(asking) = transcript.asking.as_mut() else { return Ok(false) };
    let asked_from = match asking.question {
        Question::SignIn(_) => Kind::Key,
        Question::Companies { .. } => Kind::Login,
        Question::Trial { .. } => Kind::Model,
    };
    let Some(shown) = overlay.as_mut().filter(|overlay| overlay.kind == asked_from) else {
        transcript.asking = None;
        return Ok(false);
    };
    let Some(answer) = asking.answer() else { return Ok(false) };
    match (&asking.question, answer) {
        (Question::SignIn(row), Ok(id)) => {
            let row = row.clone();
            let notice = asking.model_notice();
            transcript.asking = None;
            *overlay = None;
            let named = if row.id.is_empty() { &row.address } else { &row.name };
            signed_in(client, transcript, Some(id.trim()), true, |_| {
                if notice.is_empty() { format!("{named} saved. Models listed.") }
                else { format!("{named} saved. {notice}") }
            })?;
            if transcript.choose_model_of.is_some() { transcript.wanted_model = row.wanted; }
        }
        (Question::SignIn(_), Err(refusal)) => shown.refused(&refusal.reason, refusal.wants_key),
        (Question::Companies { wanted }, Ok(rows)) => {
            shown.list_status("");
            let mut more = Overlay::more_companies(crate::login::parse_provider_tab_lines(&rows), wanted);
            if let Some(list) = overlay.take() { more.set_parent(list); }
            *overlay = Some(more);
        }
        (Question::Companies { .. }, Err(refusal)) => shown.list_status(&refusal.reason),
        (Question::Trial { model }, answer) => {
            let said = tried(model, answer);
            shown.model_trial(model,&said);
        }
    }
    transcript.asking = None;
    Ok(true)
}

fn tried(name: &str, answer: Result<String, Refusal>) -> String {
    let told: serde_json::Value = match answer {
        Ok(told) => serde_json::from_str(&told).unwrap_or_default(),
        Err(refusal) => return format!("{name} was not tried: {}", refusal.reason),
    };
    let seconds = told["elapsedMs"].as_f64().unwrap_or_default() / 1000.0;
    if told["status"] != "answered" {
        let why=told["error"].as_str().unwrap_or("No usable answer");
        return match told["next"].as_str() {
            Some(next) => format!("{name} · {why} · {next}"),
            None => format!("{name} · {why}"),
        };
    }
    let result = if told["usedTool"] == true { "requested the tool" }
        else if told["toolOffered"] == false { "answered a text-only request" }
        else { "answered without a tool call" };
    format!("{name} {result} in {seconds:.1} s")
}

fn run_logout_child(
    runtime_bin: &Path,
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    row: Option<&crate::login::LoginRow>,
    prev_frame: &mut Vec<String>,
    dirty: &mut bool,
    device: &mut device::Device,
) -> Result<(), String> {
    let target = crate::login::AuthTarget::from_client(client);
    let kind = row.map(|row| row.kind.as_str()).filter(|kind| !kind.is_empty());
    let result = crate::login::spawn_logout_kind_in_terminal(runtime_bin, row.map(|row| row.id.as_str()), kind, target.as_ref(), || device.release());
    let restored = if result.as_ref().err().is_none_or(|error| error.terminal_restored) {
        device.reacquire()
    } else { Ok(()) };
    prev_frame.clear();
    *dirty = true;
    restored?;
    let code = match result {
        Ok(code) => code,
        Err(error) if error.terminal_restored => {
            transcript.show_error(&error.message);
            return Ok(());
        }
        Err(error) => return Err(error.message),
    };
    let (ok, message) = crate::login::logout_result_for(code, row.map(|row| row.name.as_str()),
        row.is_some_and(|row| row.kind == "api_key" && row.how != "address"));
    if ok {
        if !client.is_unattached() {
            refresh_state(client, transcript)?;
        }
        transcript.show_status(&message);
    } else {
        transcript.show_error(&message);
    }
    Ok(())
}

fn pick_logout(
    runtime_bin: &Path,
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    overlay: &mut Option<Overlay>,
    filter: &str,
    prev_frame: &mut Vec<String>,
    dirty: &mut bool,
    device: &mut device::Device,
) -> Result<(), String> {
    let target = crate::login::AuthTarget::from_client(client);
    let stored = match crate::login::list_logout_providers(runtime_bin, target.as_ref()) {
        Ok(stored) => stored,
        Err(error) => {
            transcript.show_error(&error);
            *dirty = true;
            return Ok(());
        }
    };
    if stored.is_empty() {
        transcript.show_status(&crate::login::logout_empty_status());
        *dirty = true;
        return Ok(());
    }
    if let Some(row) = crate::login::named(&stored, filter.trim()) {
        return run_logout_child(
            runtime_bin,
            client,
            transcript,
            Some(row),
            prev_frame,
            dirty,
            device,
        );
    }
    *overlay = Some(Overlay::logout(stored, &transcript.model_provider).with_filter(filter));
    *dirty = true;
    Ok(())
}

fn pick_login(
    runtime_bin: &Path,
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    overlay: &mut Option<Overlay>,
    filter: &str,
    prev_frame: &mut Vec<String>,
    dirty: &mut bool,
    device: &mut device::Device,
) -> Result<(), String> {
    let target = crate::login::AuthTarget::from_client(client);
    *dirty = true;
    let (rows, said) = match crate::login::list_login_providers(runtime_bin, target.as_ref()) {
        Ok(listed) => listed,
        Err(error) => {
            transcript.show_error(&error);
            return Ok(());
        }
    };
    if let Some(row) = crate::login::named(&rows, filter.trim()).cloned() {
        return sign_in_to(runtime_bin, client, transcript, overlay, row, prev_frame, dirty, device);
    }
    *overlay = Some(Overlay::login(rows, &transcript.model_provider, &said).with_filter(filter));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn sign_in_to(
    runtime_bin: &Path,
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    overlay: &mut Option<Overlay>,
    row: crate::login::LoginRow,
    prev_frame: &mut Vec<String>,
    dirty: &mut bool,
    device: &mut device::Device,
) -> Result<(), String> {
    *dirty = true;
    if row.how == "companies" {
        let target = crate::login::AuthTarget::from_client(client);
        let said = match Asking::companies(runtime_bin, row.wanted, target.as_ref()) {
            Ok(asking) => {
                transcript.asking = Some(asking);
                "Reading the list at models.dev…".into()
            }
            Err(error) => error,
        };
        if let Some(list) = overlay.as_mut() { list.list_status(&said); }
        return Ok(());
    }
    let list = overlay.take();
    if matches!(row.how.as_str(), "key" | "address") {
        let asks_address = row.how == "address";
        let ready = if asks_address { row.state == "running" } else { !row.address.is_empty() && row.state == "environment" };
        let mut field = if asks_address { Overlay::address(row, "") } else { Overlay::key(row, "") };
        if let Some(list) = list { field.set_parent(list); }
        *overlay = Some(field);
        return if ready { submit_sign_in(runtime_bin, client, transcript, overlay) } else { Ok(()) };
    }
    run_login_child(
        runtime_bin,
        client,
        transcript,
        Some(&row.id),
        &row.name,
        row.api_key(),
        prev_frame,
        dirty,
        device,
    )?;
    if transcript.choose_model_of.is_some() { transcript.wanted_model = row.wanted; }
    Ok(())
}

fn select_default_after_login(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    provider: Option<&str>,
) -> Result<Option<String>, String> {
    let Some(login_id) = provider.map(str::trim).filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    let Some((catalog, model)) =
        crate::login::selected_default_in_catalog(login_id, &transcript.models)
    else {
        return Ok(None);
    };
    let id = client.send(ox_protocol::ui::Intent::SetModel {
        provider: catalog.to_owned(),
        model_id: model.to_owned(),
        persist: None,
    })?;
    let model = model.to_owned();
    let response = crate::rpc_events::wait_response(client, transcript, &id)?;
    transcript.apply_response(&response);
    if response["success"] == true {
        refresh_state(client, transcript)?;
        Ok(Some(model))
    } else {
        Ok(None)
    }
}

fn apply_key_action(
    action: KeyAction,
    runtime_bin: &Path,
    client: &mut RuntimeClient,
    overlay: &mut Option<Overlay>,
    transcript: &mut Transcript,
    input: &mut LineEditor,
    dirty: &mut bool,
    prev_frame: &mut Vec<String>,
    device: &mut device::Device,
) -> Result<(), String> {
    match action {
        KeyAction::RestoredQueue(items)=>transcript.retain_rejected_drafts(items),
        KeyAction::Quit
        | KeyAction::None
        | KeyAction::RoleChild(_)
        | KeyAction::Management
        | KeyAction::ToggleRoots
        | KeyAction::ToggleWatch
        | KeyAction::NewRoot
        | KeyAction::SendInNewRoot
        | KeyAction::PasteClipboard
        | KeyAction::Reconnect(_)
        | KeyAction::Menu
        | KeyAction::Sidebar { .. } => {}
        KeyAction::Suspend => {
            device.release();
            suspend_process();
            device.reacquire()?;
            prev_frame.clear();
            *dirty = true;
        }
        KeyAction::ExternalEditor => {
            device.release();
            let command = external_editor_command();
            if env::var("OX_EDITOR_FILE")
                .ok()
                .filter(|value| !value.is_empty())
                .is_none()
            {
                let _ = writeln!(
                    io::stdout(),
                    "Launching external editor: {command}\nox will resume when the editor exits."
                );
                let _ = io::stdout().flush();
            }
            match external_edit(&input.submission_text()) {
                Ok(text) => input.set(text),
                Err(error) => transcript.show_status(&error),
            }
            device.reacquire()?;
            prev_frame.clear();
            *dirty = true;
        }
        KeyAction::Login(provider) => {
            run_login_child(
                runtime_bin,
                client,
                transcript,
                provider.as_deref(),
                &crate::login::provider_label(provider.as_deref()),
                false,
                prev_frame,
                dirty,
                device,
            )?;
        }
        KeyAction::PickLogin(filter) => {
            pick_login(
                runtime_bin,
                client,
                transcript,
                overlay,
                &filter,
                prev_frame,
                dirty,
                device,
            )?;
        }
        KeyAction::Logout(provider) => {
            let row = provider.map(|id| crate::login::LoginRow { name: id.clone(), id, ..Default::default() });
            run_logout_child(
                runtime_bin,
                client,
                transcript,
                row.as_ref(),
                prev_frame,
                dirty,
                device,
            )?;
        }
        KeyAction::PickLogout(filter) => {
            pick_logout(
                runtime_bin,
                client,
                transcript,
                overlay,
                &filter,
                prev_frame,
                dirty,
                device,
            )?;
        }
        KeyAction::PickThinking => {
            let levels = if transcript.thinking_levels.is_empty() {
                ["off", "minimal", "low", "medium", "high", "xhigh", "max"]
                    .map(String::from)
                    .to_vec()
            } else {
                transcript.thinking_levels.clone()
            };
            *overlay = Some(Overlay::thinking_with_default(
                &transcript.thinking,
                &levels,
                transcript.saved_defaults["defaultThinkingLevel"].as_str(),
            ));
            *dirty = true;
        }
        KeyAction::PickModel(filter) => {
            *overlay = Some(
                Overlay::model_with_default(
                    &transcript.current_model(),
                    &transcript.models,
                    transcript.saved_defaults["defaultProvider"]
                        .as_str()
                        .zip(transcript.saved_defaults["defaultModel"].as_str())
                        .map(|(provider, model)| (provider.to_owned(), model.to_owned()))
                        .as_ref(),
                )
                .with_filter(&filter),
            );
            *dirty = true;
        }
        KeyAction::PickTree => {
            *overlay = tree_overlay(client, transcript)?;
            *dirty = true;
        }
        KeyAction::PickResume => {
            *overlay = if crate::session_commands::native_picker(client.profile()) {
                match crate::session_commands::native_resume_overlay(client, transcript) {
                    Ok(picker) => Some(picker),
                    Err(error) => { transcript.show_warning(&error); None }
                }
            } else {
                Some(resume_overlay(transcript))
            };
            *dirty = true;
        }
        KeyAction::PickFork { share_cache } => {
            *overlay = fork_overlay(client, transcript, share_cache)?;
            *dirty = true;
        }
        KeyAction::PickTrust => {
            *overlay = Some(trust_overlay(transcript, client.profile())?);
            *dirty = true;
        }
        KeyAction::PickSettings => {
            let mut picker = settings_overlay(transcript, client.profile());
            picker.accept_setting_value("tui-mode", device.mode_name());
            *overlay = Some(picker);
            *dirty = true;
        }
        KeyAction::EditorialMenu { title, items } => {
            *overlay = Some(Overlay::editorial_menu(&title, items));
            *dirty = true;
        }
        KeyAction::ReadEditorial { title, markdown } => {
            *overlay = Some(Overlay::editorial(&title, markdown));
            *dirty = true;
        }
        KeyAction::PickDetail => {
            let history = transcript.response_history();
            let source = history
                .last()
                .cloned()
                .unwrap_or_else(|| std::sync::Arc::from(transcript.last_assistant_source.as_str()));
            *overlay = Some(Overlay::detail_history(source, history));
            *dirty = true;
        }
        KeyAction::PickScoped => {
            *overlay = Some(scoped_overlay(transcript));
            *dirty = true;
        }
        KeyAction::PickImport(path) => {
            *overlay = Some(if crate::session_commands::native_archive(client.profile()) {
                crate::commands::native_import_overlay(&path)
            } else {
                import_overlay(&path)
            });
            *dirty = true;
        }
        KeyAction::PickSearch => {
            *overlay = Some(Overlay::search(transcript));
            *dirty = true;
        }
        KeyAction::PickHelp => {
            let leader = crate::settings::leader();
            let profile = client.profile();
            *overlay = Some(Overlay::help(
                &format!("{} help", crate::hotkeys::product_name()),
                crate::help::items(profile, &leader),
            ));
            *dirty = true;
        }
        KeyAction::Redraw | KeyAction::KeepDraft => {
            *dirty = true;
        }
    }
    Ok(())
}

pub(super) fn enter_alt() -> Result<terminal_hold::TerminalHold, String> {
    terminal_hold::TerminalHold::open(true).map_err(|error| error.to_string())
}

pub(super) fn print_exit_output(transcript: &Transcript) {
    use std::io::Write;
    let mut out = io::stdout();
    for line in exit_transcript(transcript, &crate::settings::fullscreen_exit_output()) {
        let _ = writeln!(out, "{line}");
    }
    if let Some(command) = crate::sessions::format_resume_command(
        &transcript.session_id,
        &transcript.session_file,
        out.is_terminal(),
    ) {
        let _ = writeln!(out, "To resume this session: {command}");
    }
}

pub(super) fn exit_transcript(transcript: &Transcript, setting: &str) -> Vec<String> {
    exit_transcript_at(transcript, setting, output_width())
}

fn exit_transcript_at(transcript: &Transcript, setting: &str, width: usize) -> Vec<String> {
    if transcript.session_id.is_empty() || setting == "resume-hint" {
        return Vec::new();
    }
    transcript.output_lines(width).into_owned()
}

pub(crate) fn terminal_size() -> io::Result<(u16, u16)> {
    #[cfg(unix)]
    {
        static TTY: std::sync::OnceLock<Option<std::fs::File>> = std::sync::OnceLock::new();
        if let Some(tty) = TTY.get_or_init(|| std::fs::File::open("/dev/tty").ok()) {
            if let Ok(size) = rustix::termios::tcgetwinsize(tty) {
                return Ok((size.ws_col, size.ws_row));
            }
        }
    }
    lib_terminal_io::terminal::size()
}

pub(crate) fn output_width() -> usize {
    let measured = io::stdout().is_terminal().then(|| terminal_size().ok()).flatten().map(|(cols, _)| cols);
    output_width_from(measured)
}

fn output_width_from(measured: Option<u16>) -> usize {
    measured.filter(|cols| *cols > 0).map_or(80, usize::from).min(4096)
}

fn terminal_input_refused(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::InvalidData
        && error.to_string().starts_with("terminal input refused:")
}

fn report_terminal_input_refusal(transcript: &mut Transcript, error: &io::Error) {
    let message = if error.to_string().starts_with("terminal input refused: bracketed paste") {
        "The paste did not fit in memory. Wait a second and paste a smaller selection."
    } else {
        "terminal input refused: oversized or malformed input discarded; no input sent"
    };
    transcript.show_warning(message);
    transcript.show_status(message);
}

pub(crate) fn is_terminal_disconnect_io(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::UnexpectedEof
        || err.kind() == std::io::ErrorKind::BrokenPipe
        || err.raw_os_error() == Some(5)
        || err.raw_os_error() == Some(6)
        || err.raw_os_error() == Some(9)
        || err.raw_os_error() == Some(25)
        || err.raw_os_error() == Some(32)
        || is_terminal_disconnect_str(&err.to_string())
}

pub(crate) fn is_terminal_disconnect_str(err: &str) -> bool {
    err.contains("input source closed")
        || err.contains("Input/output error")
        || err.contains("Broken pipe")
        || err.contains("os error 5")
        || err.contains("os error 6")
        || err.contains("os error 9")
        || err.contains("os error 25")
        || err.contains("os error 32")
        || err.contains("Device not configured")
        || err.contains("Inappropriate ioctl for device")
        || err.contains("Bad file descriptor")
}

enum ClipboardPaste { Text(String), Image(String) }

fn clipboard_payload(wanted: &std::sync::atomic::AtomicBool) -> Result<ClipboardPaste, String> {
    if let Some(path) = clipboard_image(wanted) {
        return serde_json::to_string(&path)
            .map(|path| ClipboardPaste::Image(format!("@{path}")))
            .map_err(|error| error.to_string());
    }
    clipboard_text(wanted).map(ClipboardPaste::Text)
}

fn clipboard_text(wanted: &std::sync::atomic::AtomicBool) -> Result<String, String> {
    if let Ok(path) = env::var("OX_PASTE_PATH") {
        if !path.is_empty() {
            return fs::read_to_string(path).map_err(|error| error.to_string());
        }
    }
    crate::clipboard::read_text(wanted)
}

fn clipboard_image(wanted: &std::sync::atomic::AtomicBool) -> Option<String> {
    if let Ok(path) = env::var("OX_PASTE_IMAGE_PATH") {
        if !path.is_empty() {
            let bytes = read_clipboard_image_file(std::path::Path::new(&path))?;
            return write_clipboard_image_bytes(&bytes);
        }
    }
    read_clipboard_image_via_tools(wanted)
}

fn image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("png");
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some("jpg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("gif");
    }
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    None
}

fn clipboard_image_dest(ext: &str) -> PathBuf {
    env::temp_dir().join(format!(
        "ox-clipboard-{}-{}.{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0),
        ext
    ))
}

fn write_clipboard_image_bytes(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    let ext = image_ext(bytes)?;
    let dest = clipboard_image_dest(ext);
    use std::io::Write;
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&dest).ok()?;
    if file.write_all(bytes).is_err() {
        let _ = fs::remove_file(&dest);
        return None;
    }
    Some(dest.display().to_string())
}

fn read_clipboard_image_file(path: &std::path::Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut file = fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

#[cfg_attr(not(any(target_os = "macos", target_os = "linux")), allow(unused_variables))]
fn read_clipboard_image_via_tools(wanted: &std::sync::atomic::AtomicBool) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        if let Some(path) = clipboard_image_pngpaste(wanted) {
            return Some(path);
        }
        if let Some(path) = clipboard_image_osascript(wanted) {
            return Some(path);
        }
    }
    #[cfg(target_os = "linux")]
    {
        return clipboard_linux_selection(
            env::var_os("WAYLAND_DISPLAY").is_some(), env::var_os("DISPLAY").is_some(),
            |program, args| {
                crate::clipboard::read_helper(program, args, wanted)
            }).ok().flatten().as_deref().and_then(write_clipboard_image_bytes);
    }
    None
}

#[cfg(target_os = "macos")]
fn clipboard_image_pngpaste(wanted: &std::sync::atomic::AtomicBool) -> Option<String> {
    let bytes = crate::clipboard::read_helper("pngpaste", &["-"], wanted).ok()?;
    if image_ext(&bytes) != Some("png") { return None; }
    write_clipboard_image_bytes(&bytes)
}

#[cfg(target_os = "macos")]
fn clipboard_image_osascript(wanted: &std::sync::atomic::AtomicBool) -> Option<String> {
    let output = crate::clipboard::read_helper("osascript", &["-e", "the clipboard as «class PNGf»"], wanted).ok()?;
    write_clipboard_image_bytes(&decode_osascript_png(&output)?)
}

#[cfg(target_os="macos")]
fn decode_osascript_png(output: &[u8]) -> Option<Vec<u8>> {
    let encoded = std::str::from_utf8(output).ok()?.trim()
        .strip_prefix("«data PNGf")?.strip_suffix('»')?;
    if encoded.len() % 2 != 0 {
        return None;
    }
    let bytes = encoded.as_bytes().chunks_exact(2).map(|pair| {
        Some((pair[0] as char).to_digit(16)? as u8 * 16 + (pair[1] as char).to_digit(16)? as u8)
    }).collect::<Option<Vec<_>>>()?;
    (image_ext(&bytes) == Some("png")).then_some(bytes)
}

#[cfg(target_os="linux")]
fn clipboard_linux_selection(
    wayland: bool,
    x11: bool,
    mut run: impl FnMut(&str, &[&str]) -> io::Result<Vec<u8>>,
) -> io::Result<Option<Vec<u8>>> {
    if wayland {
        match clipboard_image_selection(true, &mut run) {
            Ok(image) => return Ok(image),
            Err(error) if !x11 => return Err(error),
            Err(_) => {}
        }
    }
    if x11 { return clipboard_image_selection(false, run); }
    Ok(None)
}

#[cfg(target_os="linux")]
fn clipboard_image_selection(
    wayland: bool,
    mut run: impl FnMut(&str, &[&str]) -> io::Result<Vec<u8>>,
) -> io::Result<Option<Vec<u8>>> {
    let program = if wayland { "wl-paste" } else { "xclip" };
    let query = if wayland { vec!["--list-types"] }
        else { vec!["-selection", "clipboard", "-t", "TARGETS", "-o"] };
    let list = run(program, &query)?;
    let types = String::from_utf8(list).map_err(|_| io::Error::other("invalid clipboard targets"))?;
    let preferred = [("image/png", "png"), ("image/jpeg", "jpg"), ("image/webp", "webp"), ("image/gif", "gif")];
    let Some((target, ext)) = preferred.iter().find_map(|(mime, ext)| {
        types.lines().find(|line| line.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case(mime))
            .map(|line| (line.trim(), *ext))
    }) else {
        return Ok(None);
    };
    let args = if wayland { vec!["--type", target, "--no-newline"] }
        else { vec!["-selection", "clipboard", "-t", target, "-o"] };
    let bytes = run(program, &args)?;
    if image_ext(&bytes) != Some(ext) {
        return Err(io::Error::other("clipboard image does not match its advertised type"));
    }
    Ok(Some(bytes))
}

fn external_editor_command() -> String {
    if let Ok(cmd) = env::var("OX_EDITOR_CMD") {
        if !cmd.trim().is_empty() {
            return cmd;
        }
    }
    if let Some(cmd) = crate::settings::external_editor() {
        return cmd;
    }
    if let Ok(cmd) = env::var("VISUAL") {
        if !cmd.trim().is_empty() {
            return cmd;
        }
    }
    if let Ok(cmd) = env::var("EDITOR") {
        if !cmd.trim().is_empty() {
            return cmd;
        }
    }
    if cfg!(windows) {
        "notepad".into()
    } else {
        "nano".into()
    }
}

pub(super) fn editor_process(cmd: &str, file: &std::path::Path) -> Result<Command, String> {
    if cmd.trim().is_empty() {
        return Err("empty editor".into());
    }
    #[cfg(unix)]
    {
        let mut command = Command::new("/bin/sh");
        command.arg("-c").arg(format!("{cmd} \"$@\"")).arg("sh").arg(file);
        Ok(command)
    }
    #[cfg(not(unix))]
    {
        let mut parts = cmd.split_whitespace();
        let editor = parts.next().ok_or_else(|| "empty editor".to_string())?;
        let mut command = Command::new(editor);
        command.args(parts).arg(file);
        Ok(command)
    }
}

fn external_edit(content: &str) -> Result<String, String> {
    if let Ok(path) = env::var("OX_EDITOR_FILE") {
        if !path.is_empty() {
            return fs::read_to_string(path)
                .map(|body| body.trim_end_matches('\n').to_string())
                .map_err(|error| error.to_string());
        }
    }
    let dir = env::temp_dir().join(format!("ox-edit-{}", std::process::id()));
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let file = dir.join("prompt.md");
    fs::write(&file, content).map_err(|error| error.to_string())?;
    let status = editor_process(&external_editor_command(), &file)?
        .status()
        .map_err(|error| error.to_string())?;
    let body = fs::read_to_string(&file).map_err(|error| error.to_string())?;
    let _ = fs::remove_dir_all(&dir);
    if status.success() {
        Ok(body.trim_end_matches('\n').to_string())
    } else {
        Err("external editor failed".into())
    }
}

fn suspend_process() {
    if cfg!(windows) {
        return;
    }
    let pid = std::process::id().to_string();
    let _ = Command::new("kill").args(["-TSTP", &pid]).status();
}

fn jump_user_prompt(transcript: &Transcript, scroll: &mut usize, dir: i32, view: Viewport) {
    let marks = user_prompt_scrolls(transcript, view);
    if marks.is_empty() {
        return;
    }
    let current = *scroll;
    if dir < 0 {
        *scroll = marks
            .iter()
            .copied()
            .filter(|mark| *mark > current)
            .min()
            .or_else(|| marks.iter().copied().max())
            .unwrap_or(current);
    } else {
        *scroll = marks
            .iter()
            .copied()
            .filter(|mark| *mark < current)
            .max()
            .or_else(|| marks.iter().copied().min())
            .unwrap_or(current);
    }
}

fn user_prompt_scrolls(transcript: &Transcript, view: Viewport) -> Vec<usize> {
    let width = view.main_width();
    let body = usize::from(view.rows.saturating_sub(8)).max(1);
    let mut rendered = 0usize;
    let mut offsets = Vec::new();
    for (index, line) in transcript.lines().iter().enumerate() {
        if line.contains("]133;A") {
            offsets.push(rendered);
        }
        rendered += transcript.layout_line(index, width).len().max(1);
    }
    let max_start = rendered.saturating_sub(body);
    offsets
        .into_iter()
        .map(|off| max_start.saturating_sub(off.min(max_start)))
        .collect()
}

fn page_rows(view: Viewport) -> usize {
    usize::from(view.rows.saturating_sub(2)).max(1)
}

fn paint_tmux_warning(transcript: &mut Transcript) {
    if env::var_os("TMUX").is_none() {
        return;
    }
    let Some(keys) = tmux_show("extended-keys") else {
        return;
    };
    if keys != "on" && keys != "always" {
        transcript.show_status(
            "tmux may drop modifiers on Enter. Put `set -g extended-keys on` in ~/.tmux.conf, then restart tmux.",
        );
        return;
    }
    if tmux_show("extended-keys-format").as_deref() == Some("xterm") {
        transcript.show_status(
            "tmux extended-keys-format is xterm. ox works best with csi-u. Add `set -g extended-keys-format csi-u` to ~/.tmux.conf and restart tmux.",
        );
    }
}

fn tmux_show(option: &str) -> Option<String> {
    let output = Command::new("tmux")
        .args(["show", "-gv", option])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn strip_osc11(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == ']' && chars.get(i + 1..i + 4) == Some(&['1', '1', ';']) {
            i += 4;
            while i < chars.len() && chars[i] != '\\' && chars[i] != '\u{7}' {
                i += 1;
            }
            if i < chars.len() {
                i += 1;
            }
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn is_bash_input(text: &str) -> bool {
    text.trim_start().starts_with('!')
}

#[must_use]
pub(crate) fn dirty_rows(prev: &[String], next: &[String]) -> Vec<usize> {
    if prev.len() != next.len() {
        return (0..next.len()).collect();
    }
    next.iter()
        .enumerate()
        .filter_map(|(i, line)| {
            if prev.get(i) == Some(line) {
                None
            } else {
                Some(i)
            }
        })
        .collect()
}

#[cfg(feature = "work-model-design")]
pub(crate) fn run_work_model_design(mode:&str,source:Box<dyn crate::sidebar::SidebarSource>,
    terminals:Box<dyn crate::terminal_source::TerminalSource>,control:Box<dyn crate::frontend_control::FrontendControl>)->Result<i32,String>{
    let mode=match mode{"sticky"=>device::Mode::Sticky,"scroll"=>device::Mode::Scroll,"inline"=>device::Mode::Inline,_=>return Err("Fixture mode must be sticky, scroll or inline".into())};
    controller::run(None,&[],mode,source,terminals,Some(control),false)
}
