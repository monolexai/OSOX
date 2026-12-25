use super::*;
use crate::terminal_source::{CreateContext, CreatePreview, CreateModelChoices, Offer, OfferChoices};

pub(super) struct ContextPending {
    session: crate::sidebar::SessionId,
    discarded: bool,
}

pub(super) struct CreateChooser {
    offers: Vec<Offer>,
    context: CreateContext,
    selected: usize,
    saved_scroll: usize,
}

pub(super) struct CreateReview {
    pub(super) group:Option<String>,
    offer: Offer,
    context: Option<CreateContext>,
    preview: CreatePreview,
    lines: Vec<String>,
    geometry: Option<(usize, usize)>,
    seen: Vec<bool>,
    scroll: usize,
    page_rows: usize,
    limit: usize,
    saved_scroll: usize,
    notice: String,
    models: Option<CreateModels>,
    models_available: bool,
}

struct CreateModels {
    choices: Option<CreateModelChoices>,
    selected: usize,
    thinking: Option<usize>,
    geometry: Option<(usize, usize)>,
    error: Option<String>,
}
impl CreateModels {
    fn loading() -> Self { Self { choices: None, selected: 0, thinking: None, geometry: None, error: None } }
    fn rows(&mut self, width: usize, height: usize) -> Vec<String> {
        self.geometry = (width >= 24 && height >= 4).then_some((width, height));
        let mut rows: Vec<String> = vec![if self.thinking.is_some() { "Thinking for this launch" } else { "Model for this launch" }.into()];
        if self.geometry.is_none() {
            rows.push("Needs at least 24 columns and 4 rows".into());
            return rows.into_iter().take(height).map(|line| crate::paint::truncate_cells(&line, width)).collect();
        }
        if let Some(error) = &self.error {
            rows.extend(crate::paint::wrap_cols(error, width.max(1)).into_iter().take(height.saturating_sub(2)));
            rows.push("r retry · Esc keep current review".into());
        } else if let Some(choices) = &self.choices {
            let labels: Vec<String> = if let Some(selected) = self.thinking {
                let choice = &choices.choices[self.selected - 1];
                choice.thinking.iter().enumerate().map(|(index, level)| format!("{}{}", if index == selected { "> " } else { "  " }, level)).collect()
            } else {
                std::iter::once("Keep profile model".to_owned()).chain(choices.choices.iter().map(|choice| choice.label.clone()))
                    .enumerate().map(|(index, label)| format!("{}{}", if index == self.selected { "> " } else { "  " }, label)).collect()
            };
            let at = self.thinking.unwrap_or(self.selected);
            let count = height.saturating_sub(3).max(1);
            let top = at.saturating_sub(count - 1).min(labels.len().saturating_sub(count));
            rows.extend(labels.into_iter().skip(top).take(count));
            rows.push(choices.source.clone());
            rows.push("Up/Down choose · Enter review · r reload · Esc back".into());
        } else { rows.extend(["Reading native profile metadata…".into(), "Esc back · nothing starts".into()]); }
        rows.into_iter().take(height).map(|line| crate::paint::truncate_cells(&line, width)).collect()
    }
}
impl CreateReview {
    fn new(offer: Offer, context: Option<CreateContext>, preview: CreatePreview, saved_scroll: usize) -> Result<Self, String> {
        let mut lines = vec![format!("Offer: {}", offer.name), format!("Name: {}", offer.label)];
        if let Some(context) = &context {
            let cwd = context.cwd.to_str().ok_or("Captured create directory cannot be displayed as exact Unicode")?;
            lines.extend([
                format!("Source owner: {}", context.target.owner),
                format!("Source provider: {}", context.target.provider),
                format!("Source flavor: {}", context.target.flavor),
                format!("Source session: {}", context.target.session_id),
                format!("Source directory: {cwd}"),
            ]);
        }
        lines.extend(preview.lines.iter().cloned());
        if lines.iter().any(|line| line.chars().any(char::is_control)) {
            return Err("Captured create context cannot be displayed completely".into());
        }
        Ok(Self { group:None,offer, context, preview, lines, geometry: None, seen: vec![], scroll: 0,
            page_rows: 0, limit: 0, saved_scroll, notice: String::new(), models: None, models_available: false })
    }
    fn invalidate(&mut self) {
        self.geometry = None;
        self.seen.clear();
        self.page_rows = 0;
    }
    fn ready(&self) -> bool {
        self.models.is_none() && self.geometry.is_some_and(|(width, height)| width >= 24 && height >= 4)
            && !self.seen.is_empty() && self.seen.iter().all(|seen| *seen)
    }
    fn page(&mut self, down: bool) {
        self.scroll = if down { self.scroll.saturating_add(self.page_rows).min(self.limit) }
            else { self.scroll.saturating_sub(self.page_rows) };
    }
    fn rows(&mut self, width: usize, height: usize) -> Vec<String> {
        if let Some(models) = &mut self.models { return models.rows(width, height); }
        if self.geometry != Some((width, height)) {
            self.invalidate();
            self.geometry = Some((width, height));
            self.scroll = 0;
        }
        let body: Vec<_> = self.lines.iter().flat_map(|line| crate::paint::wrap_cols(line, width.max(1))).collect();
        if self.seen.len() != body.len() { self.seen = vec![false; body.len()]; }
        self.page_rows = if width >= 24 && height >= 4 { height - 3 } else { 0 };
        self.limit = body.len().saturating_sub(self.page_rows.max(1));
        self.scroll = self.scroll.min(self.limit);
        for seen in self.seen.iter_mut().skip(self.scroll).take(self.page_rows) { *seen = true; }
        let mut rows = vec!["Review new terminal".into()];
        rows.extend(body.into_iter().skip(self.scroll).take(self.page_rows));
        rows.push(if !self.notice.is_empty() { self.notice.clone() }
            else if self.page_rows == 0 { "Needs at least 24 columns and 4 rows".into() }
            else { format!("Reviewed {} / {} rows", self.seen.iter().filter(|s| **s).count(), self.seen.len()) });
        rows.push(match (self.ready(), self.models_available) {
            (true, true) => "Enter create · m model · PgUp/PgDn · Esc cancel",
            (false, true) => "PgUp/PgDn review all · m model · Esc cancel",
            (true, false) => "Enter create · PgUp/PgDn · Esc cancel",
            (false, false) => "PgUp/PgDn review all · Esc cancel",
        }.into());
        rows.into_iter().take(height).map(|line| crate::paint::truncate_cells(&line, width)).collect()
    }
}

pub(super) struct OfferStep {
    pub(super) group:Option<String>,
    offer: Offer,
    start_prompt: bool,
    choices: Option<OfferChoices>,
    selected: usize,
    geometry: Option<(usize, usize)>,
    notice: String,
    saved_scroll: usize,
}

impl OfferStep {
    fn rows(&mut self, width: usize, height: usize) -> Vec<String> {
        self.geometry = (width >= 24 && height >= 4).then_some((width, height));
        let Some(choices) = &self.choices else {
            let rows = vec![format!("New {}", self.offer.label), "Reading what it starts with…".into(), "Esc cancels · nothing starts".into()];
            return rows.into_iter().take(height).map(|line| crate::paint::truncate_cells(&line, width)).collect();
        };
        let selected = &choices.choices[self.selected];
        let mut rows = vec![format!("New {} · {} · {} / {}", self.offer.label, choices.step, self.selected + 1, choices.choices.len())];
        if self.geometry.is_none() {
            rows.push("Needs at least 24 columns and 4 rows".into());
            return rows.into_iter().take(height).map(|line| crate::paint::truncate_cells(&line, width)).collect();
        }
        let body = height - 2;
        let said: Vec<String> = selected.refused.iter().map(|why| format!("Not launchable: {why}"))
            .chain(selected.detail.iter().cloned())
            .flat_map(|line| crate::paint::wrap_cols(&line, width))
            .collect();
        let said = &said[..said.len().min(body - 1)];
        let listed = choices.choices.len().min(body - said.len());
        let top = self.selected.saturating_sub(listed - 1).min(choices.choices.len() - listed);
        for (at, choice) in choices.choices.iter().enumerate().skip(top).take(listed) {
            let mark = if at == self.selected { "> " } else { "  " };
            rows.push(match &choice.refused {
                None => format!("{mark}{}", choice.label),
                Some(_) => {
                    const REFUSED: &str = " · not launchable";
                    let room = width.saturating_sub(crate::paint::cells(mark) + crate::paint::cells(REFUSED));
                    format!("{mark}{}{REFUSED}", crate::paint::truncate_cells(&choice.label, room))
                }
            });
        }
        rows.extend(said.iter().cloned());
        let left = body - listed - said.len();
        rows.extend(choices.notes.iter().flat_map(|note| crate::paint::wrap_cols(note, width)).take(left));
        rows.push(if !self.notice.is_empty() { self.notice.clone() }
            else { "Up/Down choose · Enter start · Esc cancel".into() });
        rows.into_iter().take(height).map(|line| crate::paint::truncate_cells(&line, width)).collect()
    }

    pub(super) fn cancelled_by_restart(&self) -> String {
        match &self.choices {
            Some(choices) => format!("New {} · {} step cancelled (connection restarted); nothing started", self.offer.label, choices.step),
            None => format!("New {} step cancelled (connection restarted); nothing started", self.offer.label),
        }
    }

    fn select(&mut self, at: usize) {
        let Some(choices) = &self.choices else { return };
        self.selected = at.min(choices.choices.len() - 1);
        self.notice.clear();
    }
}

impl UiLoop {
    pub(super) fn frontend_create_review(&mut self, offer: &str, context: Option<CreateContext>, preview: CreatePreview) -> Result<(), String> {
        let offers = match context.as_ref() {
            Some(context) => self.terminals.offers_in(context),
            None => self.terminals.offers(),
        };
        let Some(captured) = offers.into_iter().find(|item| item.name == offer) else {
            self.terminals.cancel_create_preparation(&preview);
            return Err("Exact create offer disappeared".into());
        };
        let review = match CreateReview::new(captured, context, preview.clone(), self.scroll) {
            Ok(review) => review,
            Err(error) => { self.terminals.cancel_create_preparation(&preview); return Err(error); }
        };
        self.create_review = Some(review);
        self.scroll = 0;
        self.dirty = true;
        Ok(())
    }
    pub(super) fn cancel_unsubmitted_create_review(&mut self) {
        if let Some(review) = self.create_review.take() {
            self.terminals.cancel_create_preparation(&review.preview);
            self.scroll = review.saved_scroll;
        }
    }
    pub(super) fn begin_offer_step(&mut self, offer: &str) -> bool {
        self.begin_choice_step(offer, false)
    }

    pub(super) fn begin_start_prompt_step(&mut self, offer: &str) -> bool {
        self.begin_choice_step(offer, true)
    }

    fn begin_choice_step(&mut self, offer: &str, start_prompt: bool) -> bool {
        if self.offer_step.is_some() || self.create_review.is_some() || self.create_chooser.is_some() {
            return true;
        }
        let offered = self.terminals.offers().into_iter().find(|offered| offered.name == offer)
            .unwrap_or_else(|| Offer { name: offer.into(), label: offer.into() });
        let answer = if start_prompt { self.terminals.begin_start_prompt_choices(offer) }
            else { self.terminals.begin_offer_choices(offer) };
        match answer {
            Ok(false) => false,
            Ok(true) => {
                self.offer_step = Some(OfferStep { group:None,offer: offered, start_prompt, choices: None, selected: 0, geometry: None,
                    notice: String::new(), saved_scroll: self.scroll });
                self.scroll = 0;
                self.dirty = true;
                true
            }
            Err(error) => {
                self.transcript.show_status(&format!("{}: {error}", offered.label));
                self.dirty = true;
                true
            }
        }
    }

    pub(super) fn poll_offer_step(&mut self) {
        if self.offer_step.as_ref().is_none_or(|step| step.choices.is_some()) {
            return;
        }
        let Some(answer) = self.terminals.poll_offer_choices() else { return };
        self.dirty = true;
        match answer.and_then(|choices| choices.validate().map(|()| choices)) {
            Ok(choices) => {
                let step = self.offer_step.as_ref().expect("a step being read");
                if step.start_prompt && choices.notes.is_empty()
                    && matches!(choices.choices.as_slice(), [choice]
                        if choice.name == step.offer.name && choice.refused.is_none()
                            && choice.detail.is_none())
                {
                    let step = self.offer_step.take().expect("a step being read");
                    self.scroll = step.saved_scroll;
                    let (name, label, group) = (step.offer.name.clone(), step.offer.label.clone(), step.group);
                    let start = move |ui: &mut UiLoop| {
                        ui.create_offer(&name, &label);
                        ui.retain_create_group(group);
                    };
                    if self.bind_admitted() {
                        if self.making.is_empty() { start(self); } else { self.making_admitted(start); }
                    }
                    return;
                }
                let step = self.offer_step.as_mut().expect("a step being read");
                step.choices = Some(choices);
                step.select(0);
            }
            Err(error) => {
                let step = self.offer_step.take().expect("a step being read");
                self.scroll = step.saved_scroll;
                self.transcript.show_status(&format!("{}: {error}; nothing started", step.offer.label));
            }
        }
    }

    pub(super) fn offer_step_rows(&mut self, chrome: &compose::FooterChrome) -> Option<Vec<String>> {
        let (width, height) = self.create_review_geometry(chrome);
        self.offer_step.as_mut().map(|step| step.rows(width, height))
    }

    pub(super) fn offer_step_key(&mut self, key: KeyEvent) -> Result<Option<i32>, String> {
        let Some(step) = self.offer_step.as_mut() else { return Ok(None) };
        self.dirty = true;
        if key.code == KeyCode::Esc {
            let step = self.offer_step.take().expect("a step");
            self.scroll = step.saved_scroll;
            self.transcript.show_status(&format!("New {} cancelled; nothing started", step.offer.label));
            if matches!(self.frontend.pending.as_ref().map(|p| &p.effect), Some(crate::frontend_control::Effect::Create { admitted: false })) {
                self.complete_frontend(crate::frontend_control::FrontendOutcome::Cancelled);
            }
            return Ok(None);
        }
        let Some(count) = step.choices.as_ref().map(|choices| choices.choices.len()) else { return Ok(None) };
        let at = step.selected;
        match key.code {
            KeyCode::Up => step.select(at.saturating_sub(1)),
            KeyCode::Down => step.select(at + 1),
            KeyCode::PageUp => step.select(at.saturating_sub(10)),
            KeyCode::PageDown => step.select(at + 10),
            KeyCode::Home => step.select(0),
            KeyCode::End => step.select(count - 1),
            KeyCode::Enter => {
                let choice = step.choices.as_ref().expect("answered").choices[at].clone();
                let step = self.offer_step.take().expect("a step");
                self.scroll = step.saved_scroll;
                if !self.bind_admitted() {
                    return Ok(None);
                }
                let label = if choice.name == step.offer.name { step.offer.label.clone() }
                    else { format!("{} · {}", step.offer.label, choice.label) };
                let (name, group) = (choice.name.clone(), step.group);
                let start = move |ui: &mut UiLoop| {
                    ui.create_offer(&name, &label);
                    ui.retain_create_group(group);
                };
                if self.making.is_empty() { start(self); } else { self.making_admitted(start); }
            }
            _ => {}
        }
        Ok(None)
    }
}

impl UiLoop {
    pub(super) fn create_context_waiting(&self) -> bool {
        self.create_context_pending.as_ref().is_some_and(|pending| !pending.discarded)
    }
    pub(super) fn discard_create_context(&mut self) {
        if let Some(pending) = self.create_context_pending.as_mut() {
            pending.discarded = true;
            self.transcript.show_status("Contextual New cancelled; waiting read will be discarded, nothing created");
            self.dirty = true;
        }
    }
    pub(super) fn take_create_context_handoff(&mut self) -> Option<ContextPending> {
        self.discard_create_context();
        self.create_context_pending.take()
    }
    pub(super) fn begin_context_from_row(&mut self, session: crate::sidebar::SessionId) {
        if self.create_context_pending.is_some()
            || matches!(self.frontend.pending.as_ref().map(|p| &p.effect), Some(crate::frontend_control::Effect::Options { .. } | crate::frontend_control::Effect::DirectoryOffer { .. })) {
            self.transcript.show_warning("Original source context read is still pending; wait for it to settle"); self.dirty = true; return;
        }
        let again = session.clone();
        if self.create_chooser.is_some() || self.create_review.is_some()
            || !self.terminals.owns(&session) || !self.bind_admitted()
            || !self.making_admitted(move |ui| ui.begin_context_from_row(again)) { return; }
        self.place_new();
        match self.terminals.begin_create_context(&session) {
            Ok(()) => self.create_context_pending = Some(ContextPending { session, discarded: false }),
            Err(error) => self.transcript.show_warning(&format!("New terminal here: {error}")),
        }
        self.dirty = true;
    }
    pub(super) fn create_context_rows(&self) -> Option<Vec<String>> {
        let pending = self.create_context_pending.as_ref().filter(|p| !p.discarded)?;
        Some(vec!["Reading selected terminal context".into(),
            format!("{} / {} / {}", pending.session.provider, pending.session.flavor, pending.session.native_id),
            "Owner verifies the pane and directory · Esc cancels".into()])
    }
    pub(super) fn poll_create_context(&mut self) {
        self.poll_create_models();
        let Some(pending) = self.create_context_pending.as_ref() else { return; };
        if !self.terminals.owns(&pending.session) {
            self.create_context_pending.as_mut().unwrap().discarded = true;
        }
        let Some(result) = self.terminals.poll_create_context() else { return; };
        let pending = self.create_context_pending.take().unwrap();
        if pending.discarded { self.dirty = true; return; }
        match result {
            Ok(context) if context.target.provider == pending.session.provider
                && context.target.flavor == pending.session.flavor
                && context.target.session_id == pending.session.native_id => self.new_management_task(context),
            Ok(_) => self.transcript.show_warning("Owner returned a different source context; nothing created"),
            Err(error) => self.transcript.show_warning(&format!("Source context unavailable: {error}")),
        }
        self.dirty = true;
    }
    pub(super) fn choose_context_create(&mut self, offers: Vec<Offer>, context: CreateContext) {
        if self.create_review.is_some() || self.create_chooser.is_some() { return; }
        let offers=crate::new_presentation::ordered(self.terminals.as_ref(),offers);
        if offers.is_empty() || offers.iter().any(|offer| offer.name.chars().chain(offer.label.chars()).any(char::is_control)) {
            self.transcript.show_warning("No valid bounded create offers for this source context");
            self.dirty = true; return;
        }
        self.create_chooser = Some(CreateChooser { offers, context, selected: 0, saved_scroll: self.scroll });
        self.scroll = 0;
        self.dirty = true;
    }
    pub(super) fn refresh_create_order(&mut self) {
        if let Some(chooser)=self.create_chooser.as_mut() {
            let selected=chooser.offers.get(chooser.selected).map(|offer|offer.name.clone());
            chooser.offers=crate::new_presentation::ordered(self.terminals.as_ref(),std::mem::take(&mut chooser.offers));
            chooser.selected=selected.and_then(|name|chooser.offers.iter().position(|offer|offer.name==name)).unwrap_or(0);
        }
    }
    pub(super) fn create_chooser_rows(&mut self, chrome: &compose::FooterChrome) -> Option<Vec<String>> {
        let (width, height) = self.create_review_geometry(chrome);
        let chooser = self.create_chooser.as_mut()?;
        let mut rows = vec!["New terminal here".into(), format!("{} / {}", chooser.selected + 1, chooser.offers.len())];
        rows.push(format!("> {}", chooser.offers[chooser.selected].label));
        rows.push("Up/Down choose · Enter review · Esc cancel".into());
        Some(rows.into_iter().take(height).map(|line| crate::paint::truncate_cells(&line, width)).collect())
    }
    pub(super) fn create_chooser_key(&mut self, key: KeyEvent) -> Result<Option<i32>, String> {
        let Some(chooser) = self.create_chooser.as_mut() else { return Ok(None); };
        match key.code {
            KeyCode::Up | KeyCode::Down => {
                chooser.selected = if key.code == KeyCode::Up { chooser.selected.saturating_sub(1) }
                    else { (chooser.selected + 1).min(chooser.offers.len() - 1) };
            }
            KeyCode::Esc => { self.scroll = chooser.saved_scroll; self.create_chooser = None; }
            KeyCode::Enter => {
                let chooser = self.create_chooser.take().unwrap();
                self.scroll = chooser.saved_scroll;
                let offer = &chooser.offers[chooser.selected];
                if !self.review_create_captured(offer.clone(), Some(chooser.context)) {
                    self.transcript.show_warning("This contextual offer has no owner preview; nothing started");
                }
            }
            _ => {},
        }
        self.dirty = true;
        Ok(None)
    }
    pub(super) fn review_create(&mut self, offer: &str, context: Option<CreateContext>) -> bool {
        if self.create_review.is_some() || self.create_chooser.is_some() || self.offer_step.is_some() { return true; }
        let captured = self.terminals.offers().into_iter().find(|item| item.name == offer)
            .unwrap_or_else(|| Offer { name: offer.into(), label: offer.into() });
        self.review_create_captured(captured, context)
    }
    pub(super) fn review_create_captured(&mut self, captured: Offer, context: Option<CreateContext>) -> bool {
        if self.create_review.is_some() || self.create_chooser.is_some() { return true; }
        match self.terminals.preview_create(&captured.name, context.as_ref()) {
            Ok(None) => false,
            Ok(Some(preview)) => {
                match CreateReview::new(captured, context, preview.clone(), self.scroll) {
                    Ok(review) => { self.create_review = Some(review); self.scroll = 0; }
                    Err(error) => { self.terminals.cancel_create_preparation(&preview); self.transcript.show_warning(&error); }
                }
                self.dirty = true;
                true
            }
            Err(error) => { self.transcript.show_warning(&format!("Create preview: {error}")); self.dirty = true; true }
        }
    }
    pub(super) fn create_review_geometry(&self, chrome: &compose::FooterChrome) -> (usize, usize) {
        let width = self.view.main_width().min(usize::from(self.view.cols));
        let height = usize::from(self.view.rows);
        let work = compose::work_rectangle(&self.transcript, "", 0, None, None,
            crate::settings::autocomplete_max_visible(), width, height, chrome);
        (width, height.saturating_sub(work.view.height))
    }
    pub(super) fn create_review_rows(&mut self, chrome: &compose::FooterChrome) -> Option<Vec<String>> {
        let (width, height) = self.create_review_geometry(chrome);
        self.create_review.as_mut().map(|review| {
            review.models_available = self.terminals.has_create_models(&review.preview);
            review.rows(width, height)
        })
    }
    pub(super) fn invalidate_create_review(&mut self) {
        if let Some(review) = self.create_review.as_mut() { review.invalidate(); }
    }
    pub(super) fn create_review_key(&mut self, key: KeyEvent) -> Result<Option<i32>, String> {
        if self.create_review.as_ref().is_some_and(|review| review.models.is_some()) {
            self.create_model_key(key)?;
            self.dirty = true;
            return Ok(None);
        }
        let geometry = self.create_review_geometry(&self.footer_chrome());
        let Some(review) = self.create_review.as_mut() else { return Ok(None); };
        if review.geometry != Some(geometry) { review.invalidate(); }
        match key.code {
            KeyCode::Char('m') if self.terminals.has_create_models(&review.preview) => {
                match self.terminals.begin_create_models(&review.preview) {
                    Ok(true) => review.models = Some(CreateModels::loading()),
                    Ok(false) => review.notice = "This source uses its reviewed profile model".into(),
                    Err(error) => review.notice = error,
                }
            }
            KeyCode::Esc => {
                let review = self.create_review.take().unwrap();
                self.terminals.cancel_create_preparation(&review.preview);
                self.scroll = review.saved_scroll;
                self.transcript.show_status("Create cancelled; nothing started");
                if matches!(self.frontend.pending.as_ref().map(|p| &p.effect), Some(crate::frontend_control::Effect::Create { admitted: false })) {
                    self.complete_frontend(crate::frontend_control::FrontendOutcome::Cancelled);
                }
            }
            KeyCode::PageUp | KeyCode::PageDown => review.page(key.code == KeyCode::PageDown),
            KeyCode::Enter if !review.ready() => {
                review.notice = "Review every settings/path row before creating".into();
            }
            KeyCode::Enter => {
                if !self.bind_admitted() || !self.making_admitted(|ui| { let _ = ui.create_review_key(KeyEvent::from(KeyCode::Enter)); }) {
                    self.dirty = true; return Ok(None);
                }
                let review = self.create_review.take().unwrap();
                self.scroll = review.saved_scroll;
                let (cols, rows) = self.native_size();
                match self.terminals.begin_create_reviewed(&review.offer.name, review.context.as_ref(), &review.preview, cols, rows) {
                    Ok(()) => {
                        self.creating = true;
                        self.creating_group=review.group;
                        self.making.push_back(Instant::now());
                        self.transcript.show_status(&format!("Starting {} · keys typed now are held, not sent", review.offer.label));
                    }
                    Err(error) => self.transcript.show_warning(&format!("Reviewed create: {error}")),
                }
            }
            _ => {},
        }
        self.dirty = true;
        Ok(None)
    }

    fn poll_create_models(&mut self) {
        let Some(review) = self.create_review.as_mut() else { return; };
        let Some(models) = review.models.as_mut() else { return; };
        if models.choices.is_some() || models.error.is_some() { return; }
        let Some(answer) = self.terminals.poll_create_models(&review.preview) else { return; };
        match answer.and_then(|choices| choices.validate().map(|()| choices)) {
            Ok(choices) => models.choices = Some(choices),
            Err(error) => models.error = Some(error),
        }
        self.dirty = true;
    }

    fn create_model_key(&mut self, key: KeyEvent) -> Result<(), String> {
        let review = self.create_review.as_mut().expect("model review");
        let mut models = review.models.take().expect("model picker");
        let mut selection = None;
        match key.code {
            KeyCode::Esc => {
                if models.thinking.take().is_none() { self.terminals.cancel_create_models(&review.preview); return Ok(()); }
            }
            KeyCode::Char('r') => {
                self.terminals.cancel_create_models(&review.preview);
                match self.terminals.begin_create_models(&review.preview) {
                    Ok(true) => models = CreateModels::loading(),
                    Ok(false) => models.error = Some("Per-launch models are unavailable; keep the profile model".into()),
                    Err(error) => models.error = Some(error),
                }
            }
            KeyCode::Up | KeyCode::Down if models.choices.is_some() => {
                let choices = models.choices.as_ref().unwrap();
                let count = if models.thinking.is_some() { choices.choices[models.selected - 1].thinking.len() } else { choices.choices.len() + 1 };
                let selected = models.thinking.as_mut().unwrap_or(&mut models.selected);
                *selected = if key.code == KeyCode::Down { (*selected + 1) % count } else { (*selected + count - 1) % count };
            }
            KeyCode::Enter => {
                if let Some(choices) = &models.choices {
                    if models.selected == 0 { selection = Some((choices.token.clone(), None, None)); }
                    else {
                        let choice = &choices.choices[models.selected - 1];
                        if let Some(thinking) = models.thinking {
                            selection = Some((choices.token.clone(), Some(choice.key.clone()), Some(choice.thinking[thinking].clone())));
                        } else {
                            models.thinking = Some(choice.thinking.iter().position(|level| level == &choice.default_thinking).unwrap_or(0));
                        }
                    }
                }
            }
            _ => {},
        }
        if let Some((catalog, key, thinking)) = selection {
            match self.terminals.select_create_model(&review.preview, &catalog, key.as_deref(), thinking.as_deref()) {
                Ok(preview) => {
                    let mut next = CreateReview::new(review.offer.clone(), review.context.clone(), preview, review.saved_scroll)?;
                    next.group = review.group.clone();
                    *review = next;
                    return Ok(());
                }
                Err(error) => models.error = Some(error),
            }
        }
        review.models = Some(models);
        Ok(())
    }
}

