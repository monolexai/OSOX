use super::*;
use crate::card_designs::{self, Capture, Catalog, Choice, Preview};
use crate::ui::{card_design::CardSnapshot, layout::Row, mapped_text::Source};
use lib_terminal_io::event::KeyModifiers;
use lib_presentation::cards::ValidatedPack;
use std::sync::{
    mpsc::{self, Receiver, TryRecvError},
    Arc,
};

const SCOPE: &str = "card-design-picker";
type CatalogResult = Result<(Capture, Catalog), String>;

pub(super) struct Picker {
    parent: Option<Overlay>,
    committed: Option<Arc<ValidatedPack>>,
    committed_label: String,
    loading: Option<Receiver<CatalogResult>>,
    capture: Option<Capture>,
    choices: Vec<Choice>,
    preview: Option<(String, Preview)>,
    pending: Option<Pending>,
    ready: bool,
    painted: bool,
    notice: String,
    comparison: Option<Comparison>,
}
struct Pending {
    receiver: Receiver<Result<Preview, String>>,
    identity: String,
    comparison: Option<ComparisonSeed>,
}
struct ComparisonSeed {
    snapshot: Option<Arc<CardSnapshot>>,
    current: Option<Arc<ValidatedPack>>,
    current_label: String,
}
struct Comparison {
    seed: ComparisonSeed,
    choice: usize,
    mapping: String,
    inspecting: bool,
    viewport_width: usize,
    pack: Option<Arc<ValidatedPack>>,
}

pub(super) struct ScrollHold(Anchor);

struct Anchor {
    source: Option<(Source, usize)>,
    cards: Vec<String>,
    card: Option<usize>,
    origins: Vec<String>,
    origin: Option<usize>,
    follow_tail: bool,
    capacity: usize,
}

impl UiLoop {
    fn card_scene(&self) -> &Transcript {
        self.conversation.as_ref().map_or(
            &self.transcript,
            display_controller::Conversation::transcript,
        )
    }

    pub(super) fn open_card_design_picker(&mut self) {
        let (sender, receiver) = mpsc::channel();
        let wake = self.loop_wake.clone();
        std::thread::spawn(move || {
            let result = card_designs::capture().map(|capture| {
                let catalog = card_designs::load_catalog(&capture);
                (capture, catalog)
            });
            let _ = sender.send(result);
            if let Some(wake) = wake {
                wake();
            }
        });
        self.card_picker = Some(Picker {
            parent: self.overlay.take(),
            committed: self.card_scene().card_design().cloned(),
            committed_label: card_designs::active_label(self.card_scene()),
            loading: Some(receiver),
            capture: None,
            choices: Vec::new(),
            preview: None,
            pending: None,
            ready: false,
            painted: false,
            notice: "Loading installed and saved designs…".into(),
            comparison: None,
        });
        self.card_picker_list(None);
    }

    fn card_picker_list(&mut self, selected: Option<&str>) {
        let Some(picker) = self.card_picker.as_ref() else {
            return;
        };
        let old = selected
            .map(str::to_owned)
            .or_else(|| self.overlay.as_ref().map(Overlay::selected_value));
        let mut items = picker.choices.iter().map(|choice| {
            let preview = picker.preview.as_ref().is_some_and(|(id, _)| id == &choice.identity);
            let mut description = choice.availability.clone();
            if choice.requested { description.push_str(", saved choice"); }
            if preview { description.push_str(if picker.ready { ", preview ready · Enter saves" } else { ", preparing preview" }); }
            Item { value: choice.identity.clone(), label: choice.label.clone(), description,
                help: format!("{}\nEnter previews · Enter again saves a ready preview · F2 compares · Esc returns\n{}",
                    picker.notice, choice.detail), ..Item::default() }
        }).collect::<Vec<_>>();
        if items.is_empty() {
            items.push(Item {
                label: picker.notice.clone(),
                ..Item::default()
            });
        }
        let mut overlay = Overlay::value_menu(
            "Card design · Enter previews · F2 compares · Esc returns",
            items,
        )
        .scoped_to(SCOPE);
        if let Some(selected) = old {
            overlay.select_value(&selected);
        }
        self.overlay = Some(overlay);
        self.dirty = true;
    }

    pub(super) fn poll_card_design_picker(&mut self) {
        let catalog = self
            .card_picker
            .as_mut()
            .and_then(|picker| picker.loading.as_ref())
            .map(Receiver::try_recv);
        if let Some(result) = catalog {
            match result {
                Ok(result) => {
                    let picker = self.card_picker.as_mut().unwrap();
                    picker.loading = None;
                    match result {
                        Ok((capture, catalog)) => {
                            picker.notice = catalog.diagnostic.unwrap_or_default();
                            picker.capture = Some(capture);
                            picker.choices = catalog.choices;
                        }
                        Err(reason) => picker.notice = reason,
                    }
                    let selected = picker
                        .choices
                        .iter()
                        .find(|choice| choice.requested)
                        .map(|choice| choice.identity.clone());
                    self.card_picker_list(selected.as_deref());
                }
                Err(TryRecvError::Disconnected) => {
                    let picker = self.card_picker.as_mut().unwrap();
                    picker.loading = None;
                    picker.notice =
                        "Design inventory worker ended; Esc returns and reopening retries".into();
                    self.card_picker_list(None);
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        let finished = self
            .card_picker
            .as_mut()
            .and_then(|picker| picker.pending.as_ref())
            .map(|pending| pending.receiver.try_recv());
        let Some(result) = finished else {
            return;
        };
        let result = match result {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                Err("Design acquisition worker ended; Enter retries or Esc cancels".into())
            }
        };
        let pending = self.card_picker.as_mut().unwrap().pending.take().unwrap();
        if self
            .overlay
            .as_ref()
            .is_some_and(|overlay| overlay.selected_value() != pending.identity)
        {
            self.card_picker.as_mut().unwrap().notice = "Previous preview request was discarded after the candidate changed; Enter previews the focused design".into();
            self.card_picker_list(None);
            return;
        }

        match result {
            Err(reason) => {
                self.card_picker.as_mut().unwrap().notice =
                    format!("Preview unavailable: {reason}");
                self.card_picker_list(Some(&pending.identity));
            }
            Ok(preview) => {
                if let Some(seed) = pending.comparison {
                    let choice = self
                        .card_picker
                        .as_ref()
                        .unwrap()
                        .choices
                        .iter()
                        .position(|choice| choice.identity == pending.identity)
                        .unwrap_or(0);
                    self.show_card_comparison(seed, choice, card_designs::pack(&preview));
                } else {
                    self.adopt_card_design(card_designs::pack(&preview));
                    let scrollback_notice = if self.configured_mode != device::Mode::Sticky {
                        " Active view and future output use the preview; already-emitted scrollback keeps its original layout."
                    } else {
                        ""
                    };
                    let picker = self.card_picker.as_mut().unwrap();
                    picker.preview = Some((pending.identity.clone(), preview));
                    picker.ready = true;
                    picker.painted = false;
                    picker.notice = format!("Preview is window-local. Enter again saves; Esc restores the latest saved choice.{scrollback_notice}");
                    self.card_picker_list(Some(&pending.identity));
                }
            }
        }
    }

    fn begin_card_preview(&mut self, identity: &str, comparison: Option<ComparisonSeed>) {
        let Some(picker) = self.card_picker.as_mut() else {
            return;
        };
        let Some(capture) = picker.capture.as_ref().cloned() else {
            return;
        };
        let Some(choice) = picker
            .choices
            .iter()
            .find(|choice| choice.identity == identity)
            .cloned()
        else {
            return;
        };
        let (sender, receiver) = mpsc::channel();
        let wake = self.loop_wake.clone();
        std::thread::spawn(move || {
            let _ = sender.send(card_designs::preview(&capture, &choice));
            if let Some(wake) = wake {
                wake();
            }
        });
        picker.pending = Some(Pending {
            receiver,
            identity: identity.into(),
            comparison,
        });
        picker.notice = "Preparing exact verified design… Current output continues.".into();
        self.card_picker_list(Some(identity));
    }

    pub(super) fn card_design_key(&mut self, key: KeyEvent) -> bool {
        if self.card_picker.is_none() {
            return false;
        }
        if key.kind == KeyEventKind::Release {
            return true;
        }
        let comparing = self.card_picker.as_ref().unwrap().comparison.is_some();
        if comparing {
            if self
                .card_picker
                .as_ref()
                .unwrap()
                .comparison
                .as_ref()
                .unwrap()
                .inspecting
            {
                if key.code == KeyCode::Esc {
                    self.card_picker
                        .as_mut()
                        .unwrap()
                        .comparison
                        .as_mut()
                        .unwrap()
                        .inspecting = false;
                    self.reopen_card_comparison();
                } else if let Some(overlay) = self.overlay.as_mut() {
                    if let OverlayAction::Copy { text: Some(text) } = overlay.handle(key) {
                        if let Err(reason) = copy_selection_text(&mut self.transcript, &text) {
                            self.transcript.show_error(&reason);
                        }
                    }
                }
                self.dirty = true;
                return true;
            }
            match key.code {
                KeyCode::Esc => {
                    let picker = self.card_picker.as_mut().unwrap();
                    let selected = picker.choices[picker.comparison.take().unwrap().choice]
                        .identity
                        .clone();
                    self.card_picker_list(Some(&selected));
                }
                KeyCode::Left | KeyCode::Right => {
                    self.move_card_comparison(key.code == KeyCode::Right)
                }
                KeyCode::F(1) => {
                    let comparison = self
                        .card_picker
                        .as_mut()
                        .unwrap()
                        .comparison
                        .as_mut()
                        .unwrap();
                    comparison.inspecting = true;
                    self.overlay = Some(
                        Overlay::appearance_detail(
                            "Native rows and source/copy mapping",
                            comparison.mapping.clone(),
                        )
                        .scoped_to(SCOPE),
                    );
                }
                KeyCode::Enter => {
                    let picker = self.card_picker.as_mut().unwrap();
                    let selected = picker.choices[picker.comparison.take().unwrap().choice]
                        .identity
                        .clone();
                    self.card_picker_list(Some(&selected));
                    self.begin_card_preview(&selected, None);
                }
                _ => {
                    if let Some(overlay) = self.overlay.as_mut() {
                        let _ = overlay.handle(key);
                    }
                }
            }
            self.dirty = true;
            return true;
        }
        if self.overlay.as_ref().is_some_and(Overlay::detail_open) {
            if let Some(overlay) = self.overlay.as_mut() {
                if let OverlayAction::Copy { text: Some(text) } = overlay.handle(key) {
                    if let Err(reason) = copy_selection_text(&mut self.transcript, &text) {
                        self.transcript.show_error(&reason);
                    }
                }
            }
            self.dirty = true;
            return true;
        }
        if key.code == KeyCode::Esc
            || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
        {
            self.cancel_card_design_picker();
            return true;
        }
        let selected = self
            .overlay
            .as_ref()
            .map(Overlay::selected_value)
            .unwrap_or_default();
        if key.code == KeyCode::F(2) {
            let seed = ComparisonSeed {
                snapshot: self.card_scene().card_snapshot(),
                current: self.card_picker.as_ref().unwrap().committed.clone(),
                current_label: self.card_picker.as_ref().unwrap().committed_label.clone(),
            };
            self.begin_card_preview(&selected, Some(seed));
        } else if key.code == KeyCode::Enter {
            let picker = self.card_picker.as_ref().unwrap();
            let saving = picker
                .preview
                .as_ref()
                .is_some_and(|(id, _)| id == &selected)
                && picker.ready
                && picker.painted
                && picker.pending.is_none()
                && picker.loading.is_none();
            if saving {
                self.save_card_design_picker();
            } else {
                self.begin_card_preview(&selected, None);
            }
        } else if let Some(overlay) = self.overlay.as_mut() {
            let _ = overlay.handle(key);
            self.dirty = true;
        }
        true
    }

    pub(super) fn card_design_frame_painted(&mut self) {
        let Some(picker) = self.card_picker.as_mut() else {
            return;
        };
        if picker.ready && !picker.painted {
            picker.painted = true;
        }
    }

    fn save_card_design_picker(&mut self) {
        let pack = self
            .card_picker
            .as_ref()
            .and_then(|picker| picker.preview.as_ref())
            .and_then(|(_, preview)| card_designs::pack(preview));
        self.adopt_card_design(pack);
        let picker = self.card_picker.as_mut().unwrap();
        let Some(capture) = picker.capture.as_mut() else {
            return;
        };
        let Some((_, preview)) = picker.preview.as_ref() else {
            return;
        };
        match card_designs::save(capture, preview) {
            Ok(warning) => {
                let picker = self.card_picker.take().unwrap();
                self.overlay = picker.parent;
                self.refresh_card_setting_label();
                let mut message = "Card design saved".to_owned();
                if self.configured_mode != device::Mode::Sticky {
                    message.push_str("; active view and future output use it; already-emitted scrollback keeps its original layout");
                }
                if let Some(warning) = warning {
                    message.push_str(&format!(" · {warning}"));
                }
                self.transcript.show_status(&message);
            }
            Err(reason) => {
                picker.notice = format!("Save failed: {reason}. Preview retained; Enter retries, Esc rereads the latest saved choice.");
                self.card_picker_list(None);
            }
        }
        self.dirty = true;
    }

    fn cancel_card_design_picker(&mut self) {
        let Some(picker) = self.card_picker.take() else {
            return;
        };
        let (pack, diagnostic) = card_designs::load_committed();
        self.adopt_card_design(pack);
        self.overlay = picker.parent;
        self.refresh_card_setting_label();
        if let Some(diagnostic) = diagnostic {
            self.transcript.show_warning(&diagnostic);
        }
        self.dirty = true;
    }

    fn refresh_card_setting_label(&mut self) {
        let label = card_designs::active_label(&self.transcript);
        if let Some(overlay) = self.overlay.as_mut() {
            overlay.accept_setting_value("card-design", &label);
        }
    }

    fn show_card_comparison(
        &mut self,
        seed: ComparisonSeed,
        choice: usize,
        pack: Option<Arc<ValidatedPack>>,
    ) {
        let Some(picker) = self.card_picker.as_ref() else {
            return;
        };
        let Some(candidate) = picker.choices.get(choice) else {
            return;
        };
        let available = self.view.main_width().max(1);
        let side_by_side = available >= 83;
        let width = if side_by_side {
            (available - 3) / 2
        } else {
            available
        };
        let mut rows = vec![format!(
            "Theme: {} · content width: {width} cells · same disclosure and device",
            crate::theme::selection_setting("theme").unwrap_or_else(|| "Terminal".into())
        )];
        let (current, next) = if let Some(snapshot) = seed.snapshot.as_ref() {
            rows.push(format!(
                "Frozen actual {:?} card · state: {:?} · {:?}",
                snapshot.family(),
                snapshot.state,
                snapshot.completeness
            ));
            (
                self.card_scene().render_card_snapshot(
                    snapshot.clone(),
                    seed.current.clone(),
                    width,
                ),
                self.card_scene()
                    .render_card_snapshot(snapshot.clone(), pack.clone(), width),
            )
        } else {
            rows.push("No real card is available in this admitted scene. No authored sample substitutes for session facts.".into());
            (Vec::new(), Vec::new())
        };
        rows.push(String::new());
        if side_by_side {
            rows.push(columns(&seed.current_label, &candidate.label, width));
            for index in 0..current.len().max(next.len()) {
                rows.push(columns(
                    current.get(index).map_or("", |row| row.text.as_str()),
                    next.get(index).map_or("", |row| row.text.as_str()),
                    width,
                ));
            }
        } else {
            rows.push(format!("Current · {}", seed.current_label));
            rows.extend(current.iter().map(|row| row.text.clone()));
            rows.push(String::new());
            rows.push(format!(
                "Candidate · {} · same {width}-cell content width",
                candidate.label
            ));
            rows.extend(next.iter().map(|row| row.text.clone()));
        }
        let mapping = format!("Frozen facts: {}\nContent width: {width} cells; both native plans use identical theme/disclosure.\n\nCurrent\n{}\n\n{}\n{}",
            seed.snapshot.as_ref().map_or("no real card", |snapshot| snapshot.id()), mapping_rows(&current), candidate.label, mapping_rows(&next));
        self.card_picker.as_mut().unwrap().comparison = Some(Comparison {
            seed,
            choice,
            mapping,
            inspecting: false,
            viewport_width: available,
            pack,
        });
        self.overlay = Some(
            Overlay::native_comparison("Compare card designs · frozen local facts", rows)
                .scoped_to(SCOPE),
        );
        self.dirty = true;
    }

    pub(super) fn resize_card_comparison(&mut self) {
        let resize = self
            .card_picker
            .as_ref()
            .and_then(|picker| picker.comparison.as_ref())
            .is_some_and(|comparison| {
                !comparison.inspecting && comparison.viewport_width != self.view.main_width().max(1)
            });
        if !resize {
            return;
        }
        let comparison = self
            .card_picker
            .as_mut()
            .unwrap()
            .comparison
            .take()
            .unwrap();
        self.show_card_comparison(comparison.seed, comparison.choice, comparison.pack);
    }

    fn reopen_card_comparison(&mut self) {
        let Some(comparison) = self
            .card_picker
            .as_mut()
            .and_then(|picker| picker.comparison.take())
        else {
            return;
        };
        self.show_card_comparison(comparison.seed, comparison.choice, comparison.pack);
    }

    fn move_card_comparison(&mut self, forward: bool) {
        let Some(comparison) = self
            .card_picker
            .as_mut()
            .and_then(|picker| picker.comparison.take())
        else {
            return;
        };
        let picker = self.card_picker.as_ref().unwrap();
        let total = picker.choices.len();
        if total == 0 {
            return;
        }
        let index = if forward {
            (comparison.choice + 1) % total
        } else {
            (comparison.choice + total - 1) % total
        };
        let identity = picker.choices[index].identity.clone();
        self.begin_card_preview(&identity, Some(comparison.seed));
    }

    fn adopt_card_design(&mut self, pack: Option<Arc<ValidatedPack>>) {
        let width = self.view.main_width().max(1);
        let capacity = self
            .content_geometry
            .as_ref().map_or(self.prev_body.max(1), |geometry| geometry.capacity.max(1));
        let follow_tail = self.card_follows_tail();
        let mut anchor = self
            .card_scroll_hold
            .take()
            .map(|held| held.0)
            .unwrap_or_else(|| capture_anchor(self.card_scene(), width, self.scroll, capacity));
        anchor.follow_tail = follow_tail;
        self.transcript.set_card_design(pack.clone());
        if let Some(conversation) = self.conversation.as_mut() {
            conversation.set_card_design(pack);
        }
        self.refresh_conversation();
        let total = self.card_scene().row_total(width);
        let (start, fallback) = restore_anchor(self.card_scene(), width, &anchor);
        self.scroll = if anchor.follow_tail {
            0
        } else {
            let max = total.saturating_sub(anchor.capacity);
            max.saturating_sub(start).max(usize::from(max > 0))
        };
        if fallback && !anchor.follow_tail {
            self.transcript.show_status("Card design preview used the nearest surviving source origin; follow-tail remains off");
        }
        self.select = MouseSelect::default();
        self.select_clear_at = None;
        self.release_gesture();
        self.sidebar_press = None;
        self.divider_press = None;
        self.divider_drag = false;
        self.prev_body = 0;
        self.prev_frame.clear();
        self.prev_keys.clear();
        self.prev_soft_wraps.clear();
        self.prev_prefix_cells.clear();
        self.prev_source_suffixes.clear();
        self.prev_tabs.clear();
        self.prev_source_maps.clear();
        self.prev_response_sources.clear();
        self.prev_scrollbar = None;
        self.prev_overlay = compose::OverlayHits::default();
        self.prev_command = None;
        self.prev_footer_rows.clear();
        self.content_geometry = None;
        if !anchor.follow_tail && total <= anchor.capacity {
            self.card_scroll_hold = Some(ScrollHold(anchor));
        }
        self.dirty = true;
    }

    pub(super) fn reset_card_design_owner(&mut self) {
        self.card_scroll_hold = None;
        if self.card_picker.take().is_some() {
            self.overlay = None;
        }
        let (pack, diagnostic) = card_designs::load_committed();
        self.transcript.set_card_design(pack);
        if let Some(diagnostic) = diagnostic {
            self.transcript.show_warning(&diagnostic);
        }
    }

    pub(super) fn card_follows_tail(&self) -> bool {
        self.card_scroll_hold.is_none() && self.scroll == 0
    }

    pub(super) fn hold_bound_card_line(&mut self, line: usize, row: usize, capacity: usize) {
        let width = self.view.main_width().max(1);
        let scene = self.card_scene();
        let start = scene.rows_before(line, width) + row;
        let anchor = capture_anchor_at(scene, width, start, capacity, false);
        self.card_scroll_hold = Some(ScrollHold(anchor));
    }

    pub(super) fn restore_card_scroll_hold(&mut self) {
        let Some(ScrollHold(anchor)) = self.card_scroll_hold.take() else {
            return;
        };
        let width = self.view.main_width().max(1);
        let total = self.card_scene().row_total(width);
        let capacity = if self.prev_body > 0 {
            self.prev_body
        } else {
            anchor.capacity
        };
        let max = total.saturating_sub(capacity);
        let (start, fallback) = restore_anchor(self.card_scene(), width, &anchor);
        if max == 0 {
            self.scroll = 0;
            self.card_scroll_hold = Some(ScrollHold(anchor));
        } else {
            self.scroll = max.saturating_sub(start).max(1);
            if fallback {
                self.transcript.show_status("Held card anchor used the nearest surviving source origin; follow-tail remains off");
            }
        }
    }

    pub(super) fn card_scroll_key_intent(&mut self, key: KeyEvent) {
        if self.card_scroll_hold.is_none() || self.palette.is_some() {
            return;
        }
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let toward_tail = key.code == KeyCode::PageDown
            || (!self.device.info().scroll && !control && key.code == KeyCode::End)
            || (control && key.code == KeyCode::Down);
        let away = key.code == KeyCode::PageUp
            || (!self.device.info().scroll && !control && key.code == KeyCode::Home)
            || (control && key.code == KeyCode::Up);
        let prompt = key.code == KeyCode::Enter
            && key.modifiers.is_empty()
            && !self.input.as_str().trim().is_empty()
            && !self.input.as_str().trim_start().starts_with('/');
        if toward_tail || prompt {
            self.restore_card_scroll_hold();
            self.card_scroll_hold = None;
        } else if away {
            self.restore_card_scroll_hold();
        }
    }

    pub(super) fn card_scroll_wheel_intent(&mut self, toward_tail: bool) {
        self.restore_card_scroll_hold();
        if toward_tail {
            self.card_scroll_hold = None;
        }
    }
}

fn columns(left: &str, right: &str, width: usize) -> String {
    format!(
        "{left}{} │ {right}",
        " ".repeat(width.saturating_sub(crate::paint::cells(left)))
    )
}
fn mapping_rows(rows: &[Row]) -> String {
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            let mapping = row.source_map.as_ref().map_or_else(
                || "legacy native copy".into(),
                |map| {
                    if map.runs.is_empty() {
                        return "source-free labels/metadata/decoration".into();
                    }
                    map.runs
                        .iter()
                        .map(|run| format!("cells {:?} → source bytes {:?}", run.cells, run.bytes))
                        .collect::<Vec<_>>()
                        .join("; ")
                },
            );
            format!(
                "row {} · soft-wrap={} · {}\n{}",
                index + 1,
                row.soft,
                mapping,
                crate::paint::strip_ansi(&row.text)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}
fn capture_anchor(scene: &Transcript, width: usize, scroll: usize, capacity: usize) -> Anchor {
    let start = scene
        .row_total(width)
        .saturating_sub(capacity)
        .saturating_sub(scroll);
    capture_anchor_at(scene, width, start, capacity, scroll == 0)
}

fn capture_anchor_at(scene: &Transcript, width: usize, start: usize, capacity: usize, follow_tail: bool) -> Anchor {
    let line = scene.line_at_row(start, width);
    let row = start.saturating_sub(scene.rows_before(line, width));
    let source = scene
        .layout_line_shared(line, width)
        .get(row)
        .and_then(|row| row.source_map.as_ref())
        .and_then(|map| map.runs.first())
        .map(|run| (run.source.clone(), run.bytes.start));
    let cards = scene
        .card_boundaries()
        .into_iter()
        .map(|(_, id)| id)
        .collect::<Vec<_>>();
    let card = scene
        .card_boundary_at_line(line)
        .and_then(|(_, id)| cards.iter().position(|value| value == &id));
    let mut origins = Vec::new();
    for line in 0..scene.lines().len() {
        if let Some((_, origin)) = scene.origin_at(line) {
            if origins.last().is_none_or(|previous| previous != origin) {
                origins.push(origin.to_owned());
            }
        }
    }
    let origin = scene
        .origin_at(line)
        .and_then(|(_, origin)| origins.iter().position(|value| value == origin));
    Anchor {
        source,
        cards,
        card,
        origins,
        origin,
        follow_tail,
        capacity,
    }
}
fn restore_anchor(scene: &Transcript, width: usize, anchor: &Anchor) -> (usize, bool) {
    if anchor.follow_tail {
        return (0, false);
    }
    if let Some((source, byte)) = &anchor.source {
        for line in 0..scene.lines().len() {
            for (index, row) in scene.layout_line_shared(line, width).iter().enumerate() {
                if row.source_map.as_ref().is_some_and(|map| {
                    map.runs.iter().any(|run| {
                        run.source.same_field(source)
                            && run.bytes.start <= *byte
                            && *byte < run.bytes.end
                    })
                }) {
                    return (scene.rows_before(line, width) + index, false);
                }
            }
        }
    }
    if let Some(id) = anchor.card.and_then(|index| anchor.cards.get(index)) {
        if let Some(line) = scene.line_for_card_boundary(id) {
            return (scene.rows_before(line, width), anchor.source.is_some());
        }
    }
    if let Some(wanted) = anchor.origin.and_then(|index| anchor.origins.get(index)) {
        for line in 0..scene.lines().len() {
            if scene
                .origin_at(line)
                .is_some_and(|(_, origin)| origin == wanted)
            {
                return (scene.rows_before(line, width), true);
            }
        }
    }
    if let Some(card) = anchor.card {
        let live = scene
            .card_boundaries()
            .into_iter()
            .map(|(line, id)| (id, line))
            .collect::<std::collections::HashMap<_, _>>();
        for distance in 1..anchor.cards.len() {
            for index in [card.saturating_sub(distance), card.saturating_add(distance)] {
                if let Some(line) = anchor.cards.get(index).and_then(|id| live.get(id)) {
                    return (scene.rows_before(*line, width), true);
                }
            }
        }
    }
    if let Some(origin) = anchor.origin {
        for distance in 0..anchor.origins.len() {
            for index in [
                origin.saturating_sub(distance),
                origin.saturating_add(distance),
            ] {
                let Some(wanted) = anchor.origins.get(index) else {
                    continue;
                };
                for line in 0..scene.lines().len() {
                    if scene
                        .origin_at(line)
                        .is_some_and(|(_, value)| value == wanted)
                    {
                        return (
                            scene.rows_before(line, width),
                            distance != 0 || anchor.source.is_some(),
                        );
                    }
                }
            }
        }
    }
    (0, true)
}

