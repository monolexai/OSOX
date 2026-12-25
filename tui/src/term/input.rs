use super::{
    abort_rpc_for, fullscreen_home_end, is_bash_input, jump_user_prompt,
    logical_line_range, page_rows, prefer_selection_copy, DeviceInfo,
    FullscreenHomeEnd, History, JumpDir, LastAction, LineEditor, Viewport,
};
use crate::commands::{
    copy_last, copy_selection_text, cycle_model, cycle_thinking, follow_up_rpc,
    handle_input, paint_dequeue_status, toggle_hide_thinking, user_turn_rpc,
    Action,
};
use crate::{
    paint::Transcript,
    plugins,
    rpc::RuntimeClient,
    selector::Overlay,
    slash::{self, SlashPalette},
};
use lib_terminal_io::event::{KeyCode, KeyEvent, KeyModifiers};
use ox_protocol::ui::{Capability, HostProfile};
use std::borrow::Cow;
use std::time::{Duration, Instant};

pub(super) fn apply_paste_in(text:&str,input:&mut LineEditor,overlay:Option<&mut Overlay>,history:&mut History,cwd:Option<&std::path::Path>) {
    if let Some(overlay) = overlay {
        overlay.push_filter(text);
        return;
    }
    if let Some(paths)=crate::attachments::paste_paths::recognize(text,cwd) {
        for path in paths {
            if path.image {input.insert_image(&path.reference);}
            else {input.insert_atom(&format!("[{}]",crate::paint::safe_output(&path.name)),&format!("{} ",path.reference));}
        }
    } else {input.paste(&decode_pasted_controls(text));}
    history.reset_browse();
}

fn decode_pasted_controls(text: &str) -> Cow<'_, str> {
    let mut decoded = String::new();
    let mut copied = 0;
    for (start, _) in text.match_indices("\x1b[") {
        let tail = &text[start + 2..];
        let (number,consumed)=if let Some(encoded)=tail.strip_prefix("27;5;") {
            let digits=encoded.bytes().take_while(u8::is_ascii_digit).count();
            if !encoded[digits..].starts_with('~'){continue;}
            (&encoded[..digits],5+digits+1)
        } else {
            let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
            if !tail[digits..].starts_with(";5u") {continue;}
            (&tail[..digits],digits+3)
        };
        let control = match number.parse::<u32>() {
            Ok(code @ 97..=122) => code - 96,
            Ok(code @ 65..=90) => code - 64,
            _ => continue,
        };
        decoded.push_str(&text[copied..start]);
        decoded.push(char::from_u32(control).expect("ASCII control"));
        copied = start + 2 + consumed;
    }
    if copied == 0 {
        Cow::Borrowed(text)
    } else {
        decoded.push_str(&text[copied..]);
        Cow::Owned(decoded)
    }
}

#[derive(Clone)]
pub(super) enum KeyAction {
    EditorialMenu { title: String, items: Vec<crate::selector::Item> },
    ReadEditorial { title: String, markdown: String },
    RestoredQueue(Vec<crate::paint::CompactionQueued>),
    Quit,
    Login(Option<String>),
    PickLogin(String),
    Logout(Option<String>),
    PickLogout(String),
    Redraw,
    KeepDraft,
    PickThinking,
    PickModel(String),
    PickTree,
    PickResume,
    Reconnect(crate::commands::Transition),
    PickFork { share_cache: bool },
    PickTrust,
    PickSettings,
    PickDetail,
    PickScoped,
    PickImport(String),
    PickSearch,
    PickHelp,
    ToggleRoots,
    Management,
    RoleChild(Option<String>),
    ToggleWatch,
    NewRoot,
    SendInNewRoot,
    Menu,
    Sidebar {
        verb: String,
        text: String,
    },
    ExternalEditor,
    PasteClipboard,
    Suspend,
    None,
}

pub(super) enum PaletteAction {
    Redraw,
    Dismiss,
    Apply { submit: bool },
    Ignore,
}

pub(super) fn handle_palette_key(
    key: KeyEvent,
    palette: &mut SlashPalette,
    input: &mut LineEditor,
) -> PaletteAction {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if key.code == KeyCode::Up || (ctrl && key.code == KeyCode::Char('p')) {
        palette.move_sel(-1);
        return PaletteAction::Redraw;
    }
    if key.code == KeyCode::Down {
        palette.move_sel(1);
        return PaletteAction::Redraw;
    }
    match key.code {
        KeyCode::Esc => PaletteAction::Dismiss,
        KeyCode::Tab => {
            input.replace_before(palette.apply_to(&input.before_cursor()));
            PaletteAction::Apply { submit: false }
        }
        KeyCode::Enter => {
            let before = input.before_cursor();
            let submit = before == input.as_str() && palette.submit_on_enter(&before);
            input.replace_before(palette.apply_to(&before));
            PaletteAction::Apply { submit }
        }
        _ => PaletteAction::Ignore,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn handle_key(
    key: KeyEvent,
    input: &mut LineEditor,
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    scroll: &mut usize,
    history: &mut History,
    catalog: &mut plugins::Catalog,
    commands: &mut Vec<slash::SlashItem>,
    profile: &HostProfile,
    palette_open: bool,
    last_escape: &mut Option<Instant>,
    last_sigint: &mut Option<Instant>,
    selected: Option<&str>,
    device: DeviceInfo,
    view: Viewport,
) -> Result<KeyAction, String> {
    if key.code == KeyCode::F(4) {
        if transcript.response_history().is_empty() {
            transcript.show_error("No completed response or tool result to inspect");
            return Ok(KeyAction::Redraw);
        }
        return Ok(KeyAction::PickDetail);
    }
    if input.jump.is_some() {
        if is_jump_hotkey(key) {
            input.jump = None;
            return Ok(KeyAction::Redraw);
        }
        if let KeyCode::Char(ch) = key.code {
            if !key.modifiers.contains(KeyModifiers::CONTROL) {
                let dir = input.jump.take().unwrap_or(JumpDir::Forward);
                input.jump_to(ch, dir);
                history.reset_browse();
                return Ok(KeyAction::Redraw);
            }
        }
        input.jump = None;
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        match key.code {
            KeyCode::Left => {
                input.word_left();
                return Ok(KeyAction::Redraw);
            }
            KeyCode::Right => {
                input.word_right();
                return Ok(KeyAction::Redraw);
            }
            KeyCode::Home => {
                input.home();
                return Ok(KeyAction::Redraw);
            }
            KeyCode::End => {
                input.end();
                return Ok(KeyAction::Redraw);
            }
            KeyCode::PageUp => {
                *scroll = scroll.saturating_add(page_rows(view));
                return Ok(KeyAction::Redraw);
            }
            KeyCode::PageDown => {
                *scroll = scroll.saturating_sub(page_rows(view));
                return Ok(KeyAction::Redraw);
            }
            KeyCode::Up => {
                jump_user_prompt(transcript, scroll, -1, view);
                return Ok(KeyAction::Redraw);
            }
            KeyCode::Down => {
                jump_user_prompt(transcript, scroll, 1, view);
                return Ok(KeyAction::Redraw);
            }
            _ => {
                return handle_ctrl(
                    key,
                    input,
                    client,
                    transcript,
                    history,
                    catalog,
                    profile,
                    last_sigint,
                    selected,
                    device,
                    view,
                )
            }
        }
    }
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    match key.code {
        KeyCode::Char(ch) if alt => {
            if handle_alt_char(ch, input, history) {
                Ok(KeyAction::Redraw)
            } else {
                Ok(KeyAction::None)
            }
        }
        KeyCode::Char('?') if input.is_empty() && !palette_open => Ok(KeyAction::PickHelp),
        KeyCode::Char(ch) => {
            input.insert(ch);
            history.reset_browse();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Backspace if alt => {
            input.delete_word();
            history.reset_browse();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Backspace => {
            input.backspace();
            history.reset_browse();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Delete if alt => {
            input.delete_word_forward();
            history.reset_browse();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Delete => {
            input.delete();
            history.reset_browse();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Left if alt => {
            input.word_left();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Left => {
            input.left();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Right if alt => {
            input.word_right();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Right => {
            input.right();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Home | KeyCode::End if device.scroll => {
            if key.code == KeyCode::Home {
                input.home()
            } else {
                input.end()
            }
            Ok(KeyAction::Redraw)
        }
        KeyCode::Home | KeyCode::End => {
            match fullscreen_home_end(false, key.code) {
                Some(FullscreenHomeEnd::ViewportTop) => *scroll = usize::MAX,
                Some(FullscreenHomeEnd::ViewportBottom) => *scroll = 0,
                Some(FullscreenHomeEnd::Editor) | None => {}
            }
            Ok(KeyAction::Redraw)
        }
        KeyCode::Esc => handle_esc(input, client, transcript, history, last_escape),
        KeyCode::Up if alt => {
            let restored = restore_queue(client, transcript)?;
            paint_dequeue_status(transcript, restored.len());
            Ok(KeyAction::RestoredQueue(restored))
        }
        KeyCode::PageUp => {
            *scroll = scroll.saturating_add(page_rows(view));
            Ok(KeyAction::Redraw)
        }
        KeyCode::PageDown => {
            *scroll = scroll.saturating_sub(page_rows(view));
            Ok(KeyAction::Redraw)
        }
        KeyCode::Up if !palette_open => {
            if editor_arrow_up(input, history, view.main_width()) {
                Ok(KeyAction::Redraw)
            } else {
                Ok(KeyAction::None)
            }
        }
        KeyCode::Down if !palette_open => {
            if editor_arrow_down(input, history, view.main_width()) {
                Ok(KeyAction::Redraw)
            } else {
                Ok(KeyAction::None)
            }
        }
        KeyCode::BackTab => {
            cycle_thinking(client, transcript)?;
            Ok(KeyAction::Redraw)
        }
        KeyCode::Enter if key.modifiers.contains(KeyModifiers::ALT) => {
            follow_up_line(
                input, client, transcript, scroll, history, catalog, commands, profile, device,
                view,
            )
        }
        KeyCode::Enter if key.modifiers.contains(KeyModifiers::SHIFT) => {
            input.insert('\n');
            history.reset_browse();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Enter => {
            if input.char_before_cursor() == Some('\\') {
                input.backspace();
                input.insert('\n');
                history.reset_browse();
                Ok(KeyAction::Redraw)
            } else {
                submit_line(
                    input, client, transcript, scroll, history, catalog, commands, profile, device,
                    view,
                )
            }
        }
        _ => Ok(KeyAction::None),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn handle_ctrl(
    key: KeyEvent,
    input: &mut LineEditor,
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    history: &mut History,
    catalog: &plugins::Catalog,
    profile: &HostProfile,
    last_sigint: &mut Option<Instant>,
    selected: Option<&str>,
    device: DeviceInfo,
    view: Viewport,
) -> Result<KeyAction, String> {
    match key.code {
        KeyCode::Char('c') => {
            let now = Instant::now();
            if double_escape_hits(now, *last_sigint) {
                return Ok(KeyAction::Quit);
            }
            input.forget_pastes();
            if !input.is_empty() {
                input.clear();
                history.reset_browse();
            }
            *last_sigint = Some(now);
            Ok(KeyAction::Redraw)
        }
        KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::SHIFT) => {
            crate::commands::dump_debug(client, transcript, view, device)?;
            Ok(KeyAction::Redraw)
        }
        KeyCode::Char('d') => Ok(apply_ctrl_d(input, history)),
        KeyCode::Char('a') => {
            input.home();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Char('b') => {
            input.left();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Char('e') => {
            input.end();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Char('f') if key.modifiers.contains(KeyModifiers::SHIFT) => {
            Ok(KeyAction::PickSearch)
        }
        KeyCode::Char('f') => {
            input.right();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Char('u') => {
            input.delete_to_start();
            history.reset_browse();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Char('k') => {
            input.delete_to_end();
            history.reset_browse();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Char('w') => {
            input.delete_word();
            history.reset_browse();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Char('j') => {
            input.insert('\n');
            history.reset_browse();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Char('p') => {
            cycle_model(
                client,
                transcript,
                key.modifiers.contains(KeyModifiers::SHIFT),
            )?;
            Ok(KeyAction::Redraw)
        }
        KeyCode::Char('x') => {
            if let Some(text) = prefer_selection_copy(crate::settings::copy_on_select(), selected) {
                copy_selection_text(transcript, text)?;
            } else {
                copy_last(client, transcript, true)?;
            }
            Ok(KeyAction::Redraw)
        }
        KeyCode::Char('l') => {
            Ok(KeyAction::PickModel(String::new()))
        }
        KeyCode::Char('t') => {
            toggle_hide_thinking(transcript)?;
            Ok(KeyAction::Redraw)
        }
        KeyCode::Char('y') => {
            input.yank();
            history.reset_browse();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Char('o') => {
            transcript.toggle_tools_expanded();
            crate::hotkeys::refresh_header(transcript, profile);
            crate::plugins::refresh_startup(transcript, catalog);
            let state = if transcript.is_tools_expanded() {
                "expanded"
            } else {
                "collapsed"
            };
            transcript.show_status(&format!("Tool output: {state}"));
            Ok(KeyAction::Redraw)
        }
        KeyCode::Char('-' | '_') => {
            input.undo();
            history.reset_browse();
            Ok(KeyAction::Redraw)
        }
        KeyCode::Char(']') => {
            let dir = if key.modifiers.contains(KeyModifiers::ALT) {
                JumpDir::Backward
            } else {
                JumpDir::Forward
            };
            input.begin_jump(dir);
            Ok(KeyAction::Redraw)
        }
        KeyCode::Char('v') => Ok(KeyAction::PasteClipboard),
        KeyCode::Char('g') => Ok(KeyAction::ExternalEditor),
        KeyCode::Char('z') => {
            if cfg!(windows) {
                transcript.show_status("Windows cannot suspend this terminal session.");
                Ok(KeyAction::Redraw)
            } else {
                Ok(KeyAction::Suspend)
            }
        }
        _ => Ok(KeyAction::None),
    }
}

pub(super) fn apply_ctrl_d(input: &mut LineEditor, history: &mut History) -> KeyAction {
    if input.is_empty() {
        return KeyAction::Quit;
    }
    input.delete();
    history.reset_browse();
    KeyAction::Redraw
}

pub(super) fn editor_arrow_up(input: &mut LineEditor, history: &mut History, width: usize) -> bool {
    let draft = crate::work::draft::layout(input.as_str(), width);
    let caret = draft.caret(input.cursor);
    let browsing = history.index.is_some();
    let at_line_start = input.cursor == logical_line_range(input.as_str(), input.cursor).0;
    if caret.row == 0 && (input.is_empty() || browsing || at_line_start) {
        history.up(input)
    } else if caret.row == 0 {
        input.home();
        true
    } else {
        move_visual_line(input, &draft, caret.row - 1, caret.col);
        true
    }
}

pub(super) fn editor_arrow_down(
    input: &mut LineEditor,
    history: &mut History,
    width: usize,
) -> bool {
    let draft = crate::work::draft::layout(input.as_str(), width);
    let caret = draft.caret(input.cursor);
    let last = draft.len().saturating_sub(1);
    let browsing = history.index.is_some();
    if browsing && caret.row == last {
        history.down(input)
    } else if caret.row == last {
        input.end();
        true
    } else {
        move_visual_line(input, &draft, caret.row + 1, caret.col);
        true
    }
}

fn move_visual_line(
    input: &mut LineEditor,
    draft: &crate::work::draft::Layout,
    target_row: usize,
    current_col: usize,
) {
    let prefer = input.preferred_visual_col.unwrap_or(current_col);
    input.preferred_visual_col = Some(prefer);
    input.cursor = draft.index_at(target_row, prefer);
    input.snap_cursor(true);
    input.last = LastAction::None;
    input.yank_len = 0;
}

fn is_jump_hotkey(key: KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char(']')
}

pub(super) fn handle_alt_char(ch: char, input: &mut LineEditor, history: &mut History) -> bool {
    match ch {
        'b' => {
            input.word_left();
            true
        }
        'f' => {
            input.word_right();
            true
        }
        'd' => {
            input.delete_word_forward();
            history.reset_browse();
            true
        }
        'y' => {
            input.yank_pop();
            history.reset_browse();
            true
        }
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn follow_up_line(
    input: &mut LineEditor,
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    scroll: &mut usize,
    history: &mut History,
    catalog: &mut plugins::Catalog,
    commands: &mut Vec<slash::SlashItem>,
    profile: &HostProfile,
    device: DeviceInfo,
    view: Viewport,
) -> Result<KeyAction, String> {
    if transcript.pending_navigation.is_some() {
        return submit_line(
            input, client, transcript, scroll, history, catalog, commands, profile, device, view,
        );
    }
    let text = input.submission_text().trim().to_string();
    let (prepared, images) =
        match crate::attachments::prepare_interactive(&text, std::path::Path::new(&transcript.cwd))
        {
            Ok(prepared) => prepared,
            Err(error) => {
                transcript.show_error(&error);
                return Ok(KeyAction::Redraw);
            }
        };
    if transcript.is_compacting() && !text.is_empty() {
        if transcript.queue_compaction_images(&prepared, images, true) {
            history.push_owned(&text,input);
            input.clear();
        }
        return Ok(KeyAction::Redraw);
    }
    if follow_up_rpc(transcript.streaming, &text).is_some() {
        if !images.is_empty() {
            if transcript.queue_compaction_images(&prepared, images, true) {
                history.push_owned(&text,input);
                input.clear();
                crate::commands::flush_compaction_queue(client, transcript, false)?;
            }
            return Ok(KeyAction::Redraw);
        }
        if let Err(error) = client.follow_up(&prepared) {
            transcript.show_error(&error);
            return Ok(KeyAction::Redraw);
        }
        history.push_owned(&text,input);
        input.clear();
        return Ok(KeyAction::Redraw);
    }
    submit_line(
        input, client, transcript, scroll, history, catalog, commands, profile, device, view,
    )
}

fn restore_queue(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
) -> Result<Vec<crate::paint::CompactionQueued>, String> {
    match crate::commands::take_queue_drafts(client, transcript) {
        Ok(restored) => Ok(restored),
        Err(error) => {
            transcript.show_error(&error);
            Ok(Vec::new())
        }
    }
}

fn handle_esc(
    input: &mut LineEditor,
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    history: &mut History,
    last_escape: &mut Option<Instant>,
) -> Result<KeyAction, String> {
    match abort_rpc_for(transcript) {
        Some("abort_compaction") => {
            client.abort_compaction()?;
            *last_escape = None;
            return Ok(KeyAction::Redraw);
        }
        Some("abort_retry") => {
            client.abort_retry()?;
            *last_escape = None;
            return Ok(KeyAction::Redraw);
        }
        Some("abort") => {
            let restored=restore_queue(client, transcript)?;
            client.abort()?;
            *last_escape = None;
            return Ok(KeyAction::RestoredQueue(restored));
        }
        Some("abort_bash") => {
            client.abort_bash()?;
            *last_escape = None;
            return Ok(KeyAction::Redraw);
        }
        Some(_) | None => {}
    }
    if is_bash_input(input.as_str()) {
        input.clear();
        history.reset_browse();
        *last_escape = None;
        return Ok(KeyAction::Redraw);
    }
    if input.is_empty() {
        let now = Instant::now();
        if double_escape_hits(now, *last_escape) {
            *last_escape = None;
            return Ok(match crate::settings::double_escape_action().as_str() {
                "fork" => KeyAction::PickFork { share_cache: true },
                "none" => KeyAction::Redraw,
                _ => KeyAction::PickTree,
            });
        }
        *last_escape = Some(now);
    }
    Ok(KeyAction::Redraw)
}

pub(super) fn double_escape_hits(now: Instant, last: Option<Instant>) -> bool {
    last.is_some_and(|time| now.saturating_duration_since(time) < Duration::from_millis(500))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn submit_line(
    input: &mut LineEditor,
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    scroll: &mut usize,
    history: &mut History,
    catalog: &mut plugins::Catalog,
    commands: &mut Vec<slash::SlashItem>,
    profile: &HostProfile,
    device: DeviceInfo,
    view: Viewport,
) -> Result<KeyAction, String> {
    let text = input.submission_text().trim().to_string();
    if transcript.pending_navigation.is_some() && !text.is_empty() && text != "/quit" {
        transcript.send_after_navigation = Some(input.content_revision);
        transcript.show_status("Held · it is sent when the branch summary ends; editing takes it back. Escape cancels the summary.");
        return Ok(KeyAction::Redraw);
    }
    if text.is_empty() {
        return Ok(KeyAction::Redraw);
    }
    if text == "/reload" && profile.has(Capability::Resources) {
        *catalog = plugins::scan_painter();
        catalog.skills = transcript
            .skill_catalog
            .entries
            .iter()
            .map(|(name, path)| plugins::Resource {
                name: name.clone(),
                path: path.clone(),
            })
            .collect();
        catalog.prompts = transcript
            .template_catalog
            .entries
            .iter()
            .map(|(name, path)| plugins::Resource {
                name: name.clone(),
                path: path.clone(),
            })
            .collect();
        *commands = crate::resource_catalog::command_items(catalog, transcript, profile);
    }
    let action = match handle_input(client, transcript, &text, true, Some((view, device))) {
        Err(error) if error == crate::rpc::UNATTACHED && crate::hotkeys::editorial_shell() => return Ok(KeyAction::SendInNewRoot),
        action => action?,
    };
    if !matches!(&action, Action::Prompt(_) | Action::KeepDraft) {
        history.push_owned(&text,input);
        input.clear();
    }
    match action {
        Action::Quit => Ok(KeyAction::Quit),
        Action::Login(provider) => Ok(KeyAction::Login(provider)),
        Action::PickLogin(filter) => Ok(KeyAction::PickLogin(filter)),
        Action::Logout(provider) => Ok(KeyAction::Logout(provider)),
        Action::PickLogout(filter) => Ok(KeyAction::PickLogout(filter)),
        Action::Prompt(_) if client.is_unattached() && crate::hotkeys::editorial_shell() => Ok(KeyAction::SendInNewRoot),
        Action::Prompt(_) if transcript.model.is_empty()
            && profile.has(Capability::Auth) && profile.has(Capability::Model) => {
            Ok(if transcript.models.is_empty() { KeyAction::PickLogin(String::new()) }
                else { KeyAction::PickModel(String::new()) })
        }
        Action::Prompt(prompt) => {
            *scroll = 0;
            let (prepared, images) = match crate::attachments::prepare_interactive(
                &prompt,
                std::path::Path::new(&transcript.cwd),
            ) {
                Ok(prepared) => prepared,
                Err(error) => {
                    transcript.show_error(&error);
                    return Ok(KeyAction::Redraw);
                }
            };
            if transcript.is_compacting() || (transcript.streaming && !images.is_empty()) {
                if !transcript.queue_compaction_images(&prepared, images, false) {
                    return Ok(KeyAction::Redraw);
                } else if !transcript.is_compacting() {
                    crate::commands::flush_compaction_queue(client, transcript, false)?;
                }
            } else {
                if let Err(error) =
                    client.send(user_turn_rpc(transcript.streaming, &prepared, images))
                {
                    transcript.show_error(&error);
                    return Ok(KeyAction::Redraw);
                }
            }
            history.push_owned(&text,input);
            input.clear();
            Ok(KeyAction::Redraw)
        }
        Action::EditorialMenu { title, items } => Ok(KeyAction::EditorialMenu { title, items }),
        Action::ReadEditorial { title, markdown } => Ok(KeyAction::ReadEditorial { title, markdown }),
        Action::Done => Ok(KeyAction::Redraw),
        Action::KeepDraft => Ok(KeyAction::KeepDraft),
        Action::PickThinking => Ok(KeyAction::PickThinking),
        Action::PickModel(filter) => Ok(KeyAction::PickModel(filter)),
        Action::PickTree => Ok(KeyAction::PickTree),
        Action::PickResume => Ok(KeyAction::PickResume),
        Action::Reconnect(target) => Ok(KeyAction::Reconnect(target)),
        Action::PickFork { share_cache } => Ok(KeyAction::PickFork { share_cache }),
        Action::PickTrust => Ok(KeyAction::PickTrust),
        Action::PickSettings => Ok(KeyAction::PickSettings),
        Action::PickDetail => Ok(KeyAction::PickDetail),
        Action::PickScoped => Ok(KeyAction::PickScoped),
        Action::PickHelp => Ok(KeyAction::PickHelp),
        Action::PickImport(path) => Ok(KeyAction::PickImport(path)),
        Action::ToggleRoots => Ok(KeyAction::ToggleRoots),
        Action::RoleChild(task) => Ok(KeyAction::RoleChild(task)),
        Action::Management => Ok(KeyAction::Management),
        Action::ToggleWatch => Ok(KeyAction::ToggleWatch),
        Action::NewRoot => Ok(KeyAction::NewRoot),
        Action::Menu => Ok(KeyAction::Menu),
        Action::Sidebar { verb, text } => Ok(KeyAction::Sidebar { verb, text }),
    }
}

