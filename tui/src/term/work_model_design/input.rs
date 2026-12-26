use super::paint::{contains, Hit};
use super::*;
use lib_terminal_io::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use lib_tui_render::TerminalMode;

fn modes() -> TerminalMode {
    TerminalMode((1 << 3) | (1 << 4) | (1 << 5) | (1 << 13))
}
fn key_id(key: KeyEvent) -> String {
    format!("{:?}", key.code)
}
fn direction(key: KeyCode) -> Option<model::Direction> {
    match key {
        KeyCode::Left | KeyCode::Char('h') => Some(model::Direction::Left),
        KeyCode::Right | KeyCode::Char('l') => Some(model::Direction::Right),
        KeyCode::Up | KeyCode::Char('k') => Some(model::Direction::Up),
        KeyCode::Down | KeyCode::Char('j') => Some(model::Direction::Down),
        _ => None,
    }
}
impl Session {
    fn input_modes(&self, work: &str) -> Option<(TerminalMode, u8)> {
        if self.live.is_some() { self.works.get(work)?.native.modes() } else { Some((modes(), 3)) }
    }
    fn send(&mut self, work: &str, generation: u64, kind: &str, bytes: Vec<u8>) -> bool {
        let ready = self
            .works
            .get(work)
            .is_some_and(|w| w.generation == generation && w.availability.takes_keys())
            && (self.live.is_none() || self.input_ready(work));
        if !ready {
            self.effect(
                "input_refused",
                Some(work),
                json!({"kind":kind,"captured_generation":generation,"replayed":false}),
            );
            self.note("Input refused by its original source; nothing queued or replayed");
            return false;
        }
        if self.live.is_some() {
            let result = self.works.get_mut(work).expect("checked Work").native.input(bytes, matches!(kind, "paste" | "key_press"));
            if let Err(reason) = result {
                self.works.get_mut(work).expect("checked Work").native.notice(&reason);
                self.note(format!("Input refused by its original Work: {reason}; nothing replayed"));
                return false;
            }
            return true;
        }
        self.effect(
            kind,
            Some(work),
            json!({"bytes":bytes,"captured_generation":generation,"synthetic":true}),
        );
        true
    }
    pub(crate) fn key_release(&mut self, key: KeyEvent) -> bool {
        let Some((work, generation)) = self.held_keys.remove(&key_id(key)) else {
            return false;
        };
        if let Some(bytes) = self.input_modes(&work).and_then(|(modes, flags)| crate::native_surface::encode_key(key, modes, flags)) {
            self.send(&work, generation, "key_release", bytes);
        }
        true
    }
    pub(crate) fn paste(&mut self, text: &str) -> bool {
        if self.layout_mode {
            self.note("Layout mode owns paste; nothing sent or queued");
            return true;
        }
        let Some(work) = self.input_work.clone() else {
            self.note("Choose a readable Work with an input area");
            return true;
        };
        if !self.input_ready(&work) {
            self.effect(
                "input_refused",
                Some(&work),
                json!({"kind":"paste","reason":"no usable input area"}),
            );
            self.note("Paste refused: no usable input area");
            return true;
        }
        if self.kind(&work) == TabKind::Conversation {
            self.works.get_mut(&work).unwrap().editor.insert_str(text);
            self.note("Draft paste retained by this Work");
        } else {
            let generation = self.works[&work].generation;
            let Some((modes, _)) = self.input_modes(&work) else { self.note("Original terminal modes are unavailable; paste was not sent"); return true; };
            self.send(
                &work,
                generation,
                "paste",
                crate::native_surface::encode_paste(text, modes),
            );
        }
        true
    }
    pub(crate) fn key(&mut self, key: KeyEvent) -> bool {
        if key.kind == KeyEventKind::Release {
            return self.key_release(key);
        }
        if self.layout_mode {
            if key.code == KeyCode::Esc
                || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
            {
                if self.candidate.is_some() || self.gesture.is_some() {
                    self.cancel("Pending placement cancelled");
                } else {
                    self.layout_mode = false;
                    self.note("Layout mode closed; original Work retained");
                }
                return true;
            }
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('d') {
                return false;
            }
            let result = self.layout_key(key);
            if let Err(error) = result {
                self.cancel(&error);
            }
            return true;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c' | 'd'))
            && self
                .input_work
                .as_ref()
                .is_none_or(|id| self.kind(id) != TabKind::Terminal)
        {
            if let Some(id) = self.input_work.clone() {
                if let Some(w) = self.works.get_mut(&id) {
                    if !w.editor.is_empty() {
                        if key.code == KeyCode::Char('c') {
                            w.editor.clear();
                        } else {
                            w.editor.delete();
                        }
                        self.note("Edited only the current Work draft");
                        return true;
                    }
                }
            }
            return false;
        }
        let Some(work) = self.input_work.clone() else {
            self.note("Host navigation: select a readable Work");
            return true;
        };
        if !self.input_ready(&work) {
            self.effect(
                "input_refused",
                Some(&work),
                json!({"kind":"key","reason":"identity-only or unreadable"}),
            );
            self.note("Input refused: expand or recover this same Work");
            return true;
        }
        if self.kind(&work) == TabKind::Terminal {
            let captured = self
                .held_keys
                .get(&key_id(key))
                .cloned()
                .unwrap_or_else(|| (work.clone(), self.works[&work].generation));
            if let Some(bytes) = self.input_modes(&captured.0).and_then(|(modes, flags)| crate::native_surface::encode_key(key, modes, flags)) {
                if self.send(&captured.0, captured.1, "key_press", bytes) {
                    self.held_keys.entry(key_id(key)).or_insert(captured);
                }
            }
            return true;
        }
        if key.code == KeyCode::Enter && key.modifiers.is_empty() {
            if self.live.is_some() {
                self.note("Submit through the original Chat owner; draft retained");
                return true;
            }
            let w = self.works.get_mut(&work).unwrap();
            let text = w.editor.submission_text();
            if !text.is_empty() {
                w.rows.push(format!("You: {text}"));
                w.editor.clear();
                let generation = w.generation;
                self.send(&work, generation, "chat_submit", text.into_bytes());
            }
            self.note("Synthetic Chat accepted its own draft");
            return true;
        }
        if super::super::editor::edit_local_key(&mut self.works.get_mut(&work).unwrap().editor, key)
        {
            self.note("Draft edited by the existing OX editor");
            true
        } else {
            false
        }
    }
    fn layout_key(&mut self, key: KeyEvent) -> Result<(), String> {
        if key.code == KeyCode::Enter {
            return if self.candidate.is_some() {
                self.commit()
            } else {
                let id = self.navigation.clone().ok_or("Select a Work")?;
                self.focus(&id)
            };
        }
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
            if let Some(c) = self.candidate.clone() {
                if let (Some(unit), Some(target)) = (c.unit, c.target) {
                    return self.preview_move(
                        unit,
                        &target,
                        c.edge.next(
                            key.code == KeyCode::BackTab
                                || key.modifiers.contains(KeyModifiers::SHIFT),
                        ),
                    );
                }
            }
            return Ok(());
        }
        if let Some(c) = self.candidate.clone() {
            if let Some(Command::LayoutResize {
                view,
                path,
                ratio_millis,
            }) = c.commands.first()
            {
                if direction(key.code).is_some()
                    || matches!(key.code, KeyCode::Char('+' | '-' | '='))
                {
                    let reduce = matches!(
                        direction(key.code),
                        Some(model::Direction::Left | model::Direction::Up)
                    ) || key.code == KeyCode::Char('-');
                    let ratio = if reduce {
                        ratio_millis.saturating_sub(50).max(1)
                    } else {
                        ratio_millis.saturating_add(50).min(999)
                    };
                    return self.preview(
                        vec![Command::LayoutResize {
                            view: view.clone(),
                            path: path.clone(),
                            ratio_millis: ratio,
                        }],
                        None,
                        None,
                        Edge::Right,
                    );
                }
            }
        }
        if let Some(direction) = direction(key.code) {
            let from = self
                .candidate
                .as_ref()
                .and_then(|c| c.target.as_ref())
                .or(self.navigation.as_ref())
                .ok_or("Select a Work")?;
            let next = self
                .last
                .as_ref()
                .and_then(|c| c.frame.neighbor(from, direction));
            if let Some(next) = next {
                if let Some(c) = self.candidate.clone() {
                    if let Some(unit) = c.unit {
                        return self.preview_move(unit, &next, c.edge);
                    }
                }
                self.navigation = Some(next.clone());
                self.note(format!("Layout selection {next}; input owner unchanged"));
            } else {
                self.note("No visible neighbour in that direction");
            }
            return Ok(());
        }
        match key.code {
            KeyCode::Char('m') => {
                let id = self.navigation.clone().ok_or("Select a Work")?;
                self.preview_move(Unit::Work { id: id.clone() }, &id, Edge::Right)
            }
            KeyCode::Char('r') => {
                let canvas = self.last.as_ref().ok_or("Paint first")?;
                let id = self.navigation.as_ref().ok_or("Select a Work")?;
                let context = &canvas.frame.contexts()[&canvas
                    .frame
                    .placements()
                    .get(id)
                    .ok_or("Work is not visible")?
                    .context];
                let divider = canvas
                    .frame
                    .dividers()
                    .iter()
                    .filter(|d| context.path.starts_with(&d.path))
                    .max_by_key(|d| d.path.len())
                    .ok_or("No visible divider; expand the viewport")?
                    .clone();
                self.preview(
                    vec![Command::LayoutResize {
                        view: self.view()?,
                        path: divider.path,
                        ratio_millis: divider.ratio_millis,
                    }],
                    None,
                    None,
                    Edge::Right,
                )
            }
            _ => {
                self.note(
                    "Layout mode: arrows, m, r, Tab, Enter, Escape/Ctrl+C; no input is queued",
                );
                Ok(())
            }
        }
    }
    pub(crate) fn held_mouse(&mut self, event: MouseEvent) -> bool {
        if self.discard_pointer
            && matches!(event.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_))
        {
            if matches!(event.kind, MouseEventKind::Up(_)) {
                self.discard_pointer = false;
            }
            return true;
        }
        let Some(Gesture::Program {
            work,
            generation,
            body,
        }) = self.gesture.clone()
        else {
            return false;
        };
        if !matches!(
            event.kind,
            MouseEventKind::Drag(_) | MouseEventKind::Up(_) | MouseEventKind::Down(_)
        ) {
            return false;
        }
        let body = self
            .last
            .as_ref()
            .and_then(|c| c.frame.placements().get(&work))
            .map(|p| p.body)
            .unwrap_or(body);
        let col = event
            .column
            .saturating_sub(body.x)
            .min(body.cols.saturating_sub(1));
        let row = event
            .row
            .saturating_sub(body.y)
            .min(body.rows.saturating_sub(1));
        if let Some(bytes) = self.input_modes(&work).and_then(|(modes, _)|
            crate::native_surface::encode_mouse(event.kind, event.modifiers, col, row, modes))
        {
            self.send(&work, generation, "program_mouse", bytes);
        }
        if matches!(event.kind, MouseEventKind::Up(_)) {
            self.gesture = None;
        }
        true
    }
    pub(crate) fn mouse(&mut self, event: MouseEvent) -> Option<String> {
        if self.held_mouse(event) {
            return None;
        }
        if let Some(g) = self.gesture.clone() {
            let (Gesture::Placement { .. } | Gesture::Divider { .. }) = &g else {
                return None;
            };
            if matches!(event.kind, MouseEventKind::Drag(MouseButton::Left)) {
                if let Some(Gesture::Placement { moved, .. }) = &mut self.gesture {
                    *moved = true;
                }
                let result = match g {
                    Gesture::Placement { unit, .. } => {
                        let target = self.last.as_ref().and_then(|c| {
                            c.frame
                                .placements()
                                .iter()
                                .find(|(_, p)| contains(p.body, event.column, event.row))
                                .map(|(id, p)| (id.clone(), p.body))
                        });
                        if let Some((id, body)) = target {
                            let dx = event.column - body.x;
                            let dy = event.row - body.y;
                            let distances = [
                                (dx, Edge::Left),
                                (body.cols - 1 - dx, Edge::Right),
                                (dy, Edge::Above),
                                (body.rows - 1 - dy, Edge::Below),
                            ];
                            let edge = distances.into_iter().min_by_key(|(n, _)| *n).unwrap().1;
                            self.preview_move(unit, &id, edge)
                        } else {
                            Ok(())
                        }
                    }
                    Gesture::Divider {
                        path, area, axis, ..
                    } => {
                        let (at, len) = if axis == model::Axis::Horizontal {
                            (event.column.saturating_sub(area.x), area.cols)
                        } else {
                            (event.row.saturating_sub(area.y), area.rows)
                        };
                        let ratio = (u32::from(at) * 1000 / u32::from(len.saturating_sub(1).max(1)))
                            .clamp(1, 999) as u16;
                        self.preview(
                            vec![Command::LayoutResize {
                                view: self.view().unwrap_or_default(),
                                path,
                                ratio_millis: ratio,
                            }],
                            None,
                            None,
                            Edge::Right,
                        )
                    }
                    Gesture::Program { .. } => Ok(()),
                };
                if let Err(error) = result {
                    self.note(error);
                    self.candidate = None;
                }
            } else if matches!(event.kind, MouseEventKind::Up(MouseButton::Left)) {
                if self.candidate.is_some() {
                    if let Err(error) = self.commit() {
                        self.note(error);
                    }
                } else if let Gesture::Placement {
                    unit, moved: false, ..
                } = g
                {
                    self.gesture = None;
                    match unit {
                        Unit::Work { id } => {
                            if let Err(error) = self.focus(&id) {
                                self.note(error);
                            }
                        }
                        Unit::Context { anchor } => return Some(anchor),
                    }
                }
                self.gesture = None;
            }
            return None;
        }
        let Some(canvas) = self.last.as_ref() else {
            return None;
        };
        let hit = canvas.hit(event.column, event.row);
        match (event.kind, hit) {
            (MouseEventKind::Down(MouseButton::Left), Hit::Identity(unit)) => {
                self.gesture = Some(Gesture::Placement {
                    unit,
                    moved: false,
                });
                self.note("Drag this identity to a Work edge; membership stays unchanged");
            }
            (MouseEventKind::Down(MouseButton::Left), Hit::Divider(d)) => {
                self.gesture = Some(Gesture::Divider {
                    path: d.path,
                    area: d.area,
                    axis: d.axis,
                });
            }
            (MouseEventKind::Down(MouseButton::Right), Hit::Identity(unit)) => {
                return Some(match unit {
                    Unit::Work { id } => model::occurrence_root(
                        self.state.surface.active_view.as_deref().unwrap_or(""),
                        &Subject::Tab { id },
                    ),
                    Unit::Context { anchor } => anchor,
                })
            }
            (MouseEventKind::Down(_), Hit::Actions(anchor)) => return Some(anchor),
            (MouseEventKind::Down(MouseButton::Left), Hit::Draft(work, rect, start)) => {
                if let Err(error) = self.focus(&work) {
                    self.note(error);
                    return None;
                }
                let editor = &mut self.works.get_mut(&work).unwrap().editor;
                let layout = crate::work::draft::layout(editor.as_str(), usize::from(rect.cols));
                editor.cursor = layout.index_at(
                    start + usize::from(event.row - rect.y),
                    usize::from(event.column - rect.x),
                );
                self.note("Caret placed with OX grapheme/cell mapping");
            }
            (MouseEventKind::Down(MouseButton::Left), Hit::Body(work, body)) => {
                if let Err(error) = self.focus(&work) {
                    self.note(error);
                    return None;
                }
                if self.state.tabs[&work].kind == TabKind::Terminal && self.input_ready(&work) {
                    self.gesture = Some(Gesture::Program {
                        work: work.clone(),
                        generation: self.works[&work].generation,
                        body,
                    });
                    self.held_mouse(event);
                }
            }
            (MouseEventKind::ScrollUp | MouseEventKind::ScrollDown, Hit::Body(work, _)) => {
                let w = self.works.get_mut(&work).unwrap();
                if event.kind == MouseEventKind::ScrollUp {
                    w.scroll = w.scroll.saturating_sub(1);
                } else {
                    w.scroll = (w.scroll + 1).min(w.rows.len().saturating_sub(1));
                }
            }
            _ => {}
        }
        None
    }
}
