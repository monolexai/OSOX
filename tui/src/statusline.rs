use crate::paint::cells;
use crate::sidebar::SessionId;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Availability {
    #[default]
    Available,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limit {
    pub window_minutes: u64,
    pub used_basis_points: u32,
    pub resets_at: Option<i64>,
    pub stale: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub session: SessionId,
    pub availability: Availability,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub next_model: Option<String>,
    pub next_effort: Option<String>,
    pub context_tokens: Option<u64>,
    pub context_window: Option<u64>,
    pub context_remaining_percent: Option<u8>,
    pub session_tokens: Option<u64>,
    pub session_cost_micros: Option<u64>,
    pub usage_partial: bool,
    pub today_all_cost_micros: Option<u64>,
    pub today_partial: bool,
    pub limits: Vec<Limit>,
    pub permissions: Option<String>,
    pub approval: Option<String>,
    pub reviewer: Option<String>,
    pub fast: Option<bool>,
    pub state: Option<String>,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    pub observed_at_secs: i64,
    pub estimate: Option<Estimate>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EstimateTone { Working, Attention, Interrupted, Quiet }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Estimate { pub text: String, pub tone: EstimateTone }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    Auto,
    Compact,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone { Model, Context, Number, Path, Branch, Quiet, Working, Warning, Error }

#[derive(Clone, Debug)]
struct Segment {
    text: String,
    short: Option<String>,
    tone: Tone,
    priority: u8,
}

fn clean(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_control() && !matches!(*ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .take(256).collect::<String>().trim().to_owned()
}

fn named(text: Option<&str>) -> Option<String> {
    text.map(clean).filter(|text| !text.is_empty())
}

fn tokens(value: u64) -> String { crate::paint::format_tokens(value) }

fn money(micros: u64) -> String {
    if micros > 0 && micros < 10_000 { format!("~${:.3}", micros as f64 / 1_000_000.0) }
    else { format!("~${:.2}", micros as f64 / 1_000_000.0) }
}

fn countdown(seconds: i64) -> String {
    let minutes = seconds.max(0) / 60;
    if minutes >= 1440 { format!("{}d{}h", minutes / 1440, minutes % 1440 / 60) }
    else if minutes >= 60 { format!("{}h{}m", minutes / 60, minutes % 60) }
    else if minutes > 0 { format!("{minutes}m") }
    else { "<1m".into() }
}

fn pressure(left: u8) -> Tone {
    if left <= 5 { Tone::Error } else if left <= 20 { Tone::Warning } else { Tone::Context }
}

impl Snapshot {
    pub(crate) fn reports(&self) -> bool {
        self.model.is_some() || self.effort.is_some() || self.next_model.is_some() || self.next_effort.is_some()
            || self.context_tokens.is_some() || self.context_window.is_some() || self.context_remaining_percent.is_some()
            || self.session_tokens.is_some() || self.session_cost_micros.is_some() || self.today_all_cost_micros.is_some()
            || !self.limits.is_empty() || self.permissions.is_some() || self.approval.is_some() || self.reviewer.is_some()
            || self.fast.is_some() || self.state.is_some() || self.estimate.is_some()
    }

    fn segments(&self, mode: Mode) -> Vec<Segment> {
        if mode == Mode::Off { return vec![]; }
        let mut out = Vec::new();
        let mut add = |text: String, short: Option<String>, tone: Tone, priority: u8| {
            if !text.is_empty() { out.push(Segment { text, short, tone, priority }); }
        };
        if let Some(estimate) = &self.estimate {
            let (tone, priority) = match estimate.tone {
                EstimateTone::Attention => (Tone::Warning, 97),
                EstimateTone::Interrupted => (Tone::Error, 97),
                EstimateTone::Working => (Tone::Working, 60),
                EstimateTone::Quiet => (Tone::Quiet, 60),
            };
            add(clean(&estimate.text), None, tone, priority);
        }
        let unavailable = self.availability == Availability::Unavailable;
        if unavailable {
            add("status unavailable".into(), None, Tone::Warning, 100);
        } else if let Some(left) = self.context_remaining_percent.filter(|left| *left <= 100) {
            let short = format!("ctx {left}% left");
            let full = self.context_window.filter(|window| *window > 0)
                .map_or_else(|| short.clone(), |window| format!("{short} / {}", tokens(window)));
            add(full, Some(short), pressure(left), 100);
        } else if let Some(used) = self.context_tokens {
            let text = match self.context_window.filter(|window| *window > 0) {
                Some(window) => format!("ctx {} / {}", tokens(used), tokens(window)),
                None => format!("ctx {} tokens", tokens(used)),
            };
            add(text, None, Tone::Context, 85);
        } else if let Some(window) = self.context_window.filter(|window| *window > 0) {
            add(format!("{} window", tokens(window)), None, Tone::Quiet, 35);
        }
        if !self.session.provider.is_empty() {
            add(clean(&self.session.provider), None, Tone::Quiet, 92);
        }
        if let Some(model) = named(self.model.as_deref()).filter(|_| !unavailable) {
            let label = match named(self.effort.as_deref()) {
                Some(effort) => format!("{model} {effort}"), None => model,
            };
            let short = (cells(&label) > 28).then(|| shorten(&label, 28));
            add(label, short, Tone::Model, 90);
        }
        if !unavailable {
            let next = [named(self.next_model.as_deref()), named(self.next_effort.as_deref())]
                .into_iter().flatten().collect::<Vec<_>>().join(" ");
            if !next.is_empty() { add(format!("next {next}"), None, Tone::Model, 84); }
            for limit in self.limits.iter().take(4) {
                if limit.used_basis_points > 10_000 || limit.window_minutes == 0
                    || limit.resets_at.is_some_and(|reset| reset <= self.observed_at_secs) { continue; }
                let label = match limit.window_minutes {
                    300 => "5h".to_owned(), 10_080 => "wk".to_owned(),
                    minutes if minutes % 1440 == 0 => format!("{}d", minutes / 1440),
                    minutes if minutes % 60 == 0 => format!("{}h", minutes / 60),
                    minutes => format!("{minutes}m"),
                };
                let left = ((10_000 - limit.used_basis_points) as f64 / 100.0).round() as u8;
                let stale = if limit.stale { " stale" } else { "" };
                let short = format!("{label} {left}% left{stale}");
                let full = limit.resets_at.map_or_else(|| short.clone(), |reset| {
                    format!("{short} ({})", countdown(reset.saturating_sub(self.observed_at_secs)))
                });
                add(full, Some(short), if limit.stale { Tone::Quiet } else { pressure(left) }, if left <= 20 { 99 } else { 75 });
            }
            if let Some(permission) = named(self.permissions.as_deref()) {
                let (label, warning) = match permission.as_str() {
                    "bypassPermissions" => ("bypass permissions".to_owned(), true),
                    "danger-full-access" => ("full access".to_owned(), true),
                    "read-only" => ("read only".into(), false),
                    "workspace-write" => ("workspace write".into(), false),
                    "acceptEdits" => ("accept edits".into(), false),
                    "plan" => ("plan mode".into(), false),
                    "auto" => ("auto mode".into(), false),
                    "default" => ("normal permissions".into(), false),
                    _ => (permission, false),
                };
                add(label, None, if warning { Tone::Warning } else { Tone::Quiet }, if warning { 95 } else { 45 });
            }
            if let Some(approval) = named(self.approval.as_deref()) {
                let reviewed = approval != "never" && self.reviewer.as_deref() == Some("auto_review");
                if reviewed { add(format!("approval {approval} · auto-review"), None, Tone::Quiet, 45); }
                else { add(format!("approval {approval}"), None, Tone::Quiet, 25); }
            }
            if let Some(fast) = self.fast {
                add(if fast { "fast on" } else { "fast off" }.into(), None, Tone::Branch, 50);
            }
            if let Some(state) = named(self.state.as_deref()) {
                let active = matches!(state.as_str(), "working" | "blocked" | "waiting");
                add(state, None, if active { Tone::Working } else { Tone::Quiet }, if active { 80 } else { 30 });
            }
            if mode != Mode::Compact {
                let partial = if self.usage_partial { " partial" } else { "" };
                if let Some(cost) = self.session_cost_micros {
                    add(format!("{} session{partial}", money(cost)), None, Tone::Number, 55);
                }
                if let Some(total) = self.session_tokens {
                    add(format!("{} total", tokens(total)), None, Tone::Number, 40);
                }
                if let Some(cost) = self.today_all_cost_micros {
                    let partial = if self.today_partial { " partial" } else { "" };
                    add(format!("{} today (all){partial}", money(cost)), None, Tone::Number, 20);
                }
            }
        }
        if let Some(cwd) = named(self.cwd.as_deref()) {
            let short = cwd.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(&cwd).to_owned();
            add(cwd, Some(short), Tone::Path, 30);
        }
        if let Some(branch) = named(self.branch.as_deref()) {
            add(branch, None, Tone::Branch, 35);
        }
        if mode != Mode::Compact && !self.session.native_id.is_empty() {
            let id = clean(&self.session.native_id);
            let short = id.chars().take(8).collect();
            add(id, Some(short), Tone::Quiet, 10);
        }
        out
    }

    pub(crate) fn full_width(&self, mode: Mode) -> usize {
        let parts = self.segments(mode);
        parts.iter().map(|part| cells(&part.text)).sum::<usize>() + parts.len().saturating_sub(1) * 3
    }

    pub(crate) fn render(&self, width: usize, mode: Mode) -> String {
        if width == 0 { return String::new(); }
        let mut parts = self.segments(mode);
        let size = |parts: &[Segment]| parts.iter().map(|part| cells(&part.text)).sum::<usize>() + parts.len().saturating_sub(1) * 3;
        if size(&parts) > width {
            for part in &mut parts {
                if let Some(short) = part.short.take() { part.text = short; }
            }
        }
        while size(&parts) > width && parts.len() > 1 {
            let index = parts.iter().enumerate().min_by_key(|(index, part)| (part.priority, std::cmp::Reverse(*index)))
                .map(|(index, _)| index).unwrap_or(0);
            parts.remove(index);
        }
        if size(&parts) > width { return String::new(); }
        let separator = crate::palette::styled(" · ", crate::palette::Style::Dim);
        parts.iter().map(|part| paint(&part.text, part.tone)).collect::<Vec<_>>().join(&separator)
    }
}

fn shorten(text: &str, width: usize) -> String {
    if cells(text) <= width { return text.to_owned(); }
    format!("{}…", crate::paint::truncate_cells(text, width.saturating_sub(1)))
}

fn paint(text: &str, tone: Tone) -> String {
    use crate::palette::{styled, Style};
    use crate::status_style::Role;
    let style = match tone {
        Tone::Model => Style::Normal,
        Tone::Context | Tone::Number | Tone::Branch | Tone::Path => Style::Dim,
        Tone::Working => Style::Status(Role::Working),
        Tone::Warning => Style::Status(Role::Attention),
        Tone::Error => Style::Status(Role::Interrupted),
        Tone::Quiet => Style::Metadata,
    };
    styled(text, style)
}

