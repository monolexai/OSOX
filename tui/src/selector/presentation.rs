use super::{Item, ItemTone, Kind, Overlay, OverlayView, SEARCH_PROMPT};
use crate::{
    glyphs, paint,
    palette::{self, Style},
    status_style::Role,
    theme::{Colour, Theme},
    ui::text_style::{self, Level},
};
use unicode_segmentation::UnicodeSegmentation;

pub(crate) fn table_gap(width: usize) -> &'static str {
    if width >= 44 {
        glyphs::pick(" │ ", " │ ", " | ")
    } else {
        "  "
    }
}

pub(crate) fn marker(selected: bool, informational: bool) -> &'static str {
    if !selected {
        "  "
    } else if informational {
        "i "
    } else {
        glyphs::pick("› ", "› ", "> ")
    }
}

pub(crate) fn fit_cell(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let clean: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    if paint::cells(&clean) <= width {
        return clean;
    }
    if width == 1 {
        return paint::truncate_cells(&clean, 1);
    }
    let ell = glyphs::pick("…", "…", ".");
    format!("{}{ell}", paint::truncate_cells(&clean, width - 1))
}

pub(crate) fn pad_cell(text: &str, width: usize) -> String {
    let fitted = fit_cell(text, width);
    format!(
        "{fitted}{}",
        " ".repeat(width.saturating_sub(paint::cells(&fitted)))
    )
}

pub(crate) fn rail(under_section: bool, is_last: bool) -> &'static str {
    if !under_section {
        ""
    } else if is_last {
        glyphs::pick("╰ ", "╰ ", "+ ")
    } else {
        glyphs::pick("├ ", "├ ", "+ ")
    }
}

pub(crate) fn section_heading(label: &str, width: usize, painted: bool) -> String {
    let rule = glyphs::pick("─", "─", "-");
    let lead = format!("{rule}{rule} ");
    let label = fit_cell(label, width.saturating_sub(paint::cells(&lead) + 1));
    let used = paint::cells(&lead) + paint::cells(&label);
    let tail = if width > used + 2 {
        format!(" {}", rule.repeat(width - used - 1))
    } else {
        String::new()
    };
    if !painted || !palette::colour_allowed() {
        return format!("{lead}{label}{tail}");
    }
    format!(
        "{}{}{}",
        palette::styled(&lead, Style::Border),
        palette::styled_on(&label, Style::Accent, None, true),
        palette::styled(&tail, Style::Border),
    )
}

pub(crate) fn table_header(
    left: &str,
    right: &str,
    col_w: usize,
    rail_w: usize,
    width: usize,
    painted: bool,
) -> String {
    let gap = table_gap(width);
    let lead = " ".repeat(2 + rail_w);
    let left_cell = pad_cell(left, col_w);
    let right_w = width.saturating_sub(2 + rail_w + col_w + paint::cells(gap));
    let right_cell = fit_cell(right, right_w);
    if !painted || !palette::colour_allowed() {
        return format!("{lead}{left_cell}{gap}{right_cell}");
    }
    let l = format!("\x1b[4m{}", palette::styled_on(&left_cell, Style::Accent, None, true));
    let r = format!("\x1b[4m{}", palette::styled_on(&right_cell, Style::Accent, None, true));
    format!("{lead}{l}{}{r}", palette::styled(gap, Style::Border))
}

pub(crate) fn thinking_colour(word: &str, theme: &Theme) -> Option<Colour> {
    match word.trim().to_ascii_lowercase().as_str() {
        "minimal" => Some(theme.thinking_minimal),
        "low" => Some(theme.thinking_low),
        "medium" => Some(theme.thinking_medium),
        "high" => Some(theme.thinking_high),
        "xhigh" => Some(theme.thinking_xhigh),
        "max" => Some(theme.thinking_max),
        _ => None,
    }
}

pub(crate) fn token_style(word: &str) -> Option<Style> {
    let w = word.trim();
    if w.is_empty() {
        return None;
    }
    if w.starts_with('/') && w.len() > 1 && !w[1..].contains('/') && !w.chars().any(char::is_whitespace) {
        return Some(Style::Accent);
    }
    if (w.starts_with('<') && w.ends_with('>')) || (w.starts_with('[') && w.ends_with(']')) {
        return Some(Style::Status(Role::Attention));
    }
    let low = w.to_ascii_lowercase();
    match low.as_str() {
        "on" | "(on)" | "true" | "yes" | "enabled" | "ready" | "running" | "up" | "installed"
        | "live" | "attached" | "active" | "trusted" | "always" | "open" | "✓" | "✔" => {
            Some(Style::Status(Role::Complete))
        }
        "current" | "now" | "this chat" | "new chat" | "auto" | "browser" => {
            Some(Style::Status(Role::Current))
        }
        "default" | "def" | "native default" | "runtime default" | "workspace default"
        | "starred" | "★" | "*" | "options" | "continue" | "code" | "streaming" => {
            Some(Style::Accent)
        }
        "reading…" | "reading..." | "loading…" | "loading..." | "working" | "waiting" => {
            Some(Style::Status(Role::Working))
        }
        "setup" | "set up" | "sign in" | "login" | "pending" | "retry" | "over-context"
        | "unlisted" | "unverified" | "missing" | "not found" | "off path" | "blocked"
        | "needs setup" | "needs sign-in" | "selection kept" => {
            Some(Style::Status(Role::Attention))
        }
        "error" | "failed" | "offline" | "no answer" | "refused" | "delete" | "remove"
        | "stop" | "archive" | "quit" | "clear" => Some(Style::Status(Role::Interrupted)),
        "off" | "(off)" | "false" | "no" | "none" | "disabled" | "unavailable" | "never"
        | "hidden" | "terminal" | "history" | "child" | "—" => Some(Style::Dim),
        _ if low.starts_with("ready")
            || low.starts_with("installed")
            || low.starts_with("running")
            || low.starts_with("✓") =>
        {
            Some(Style::Status(Role::Complete))
        }
        _ if low.starts_with("setup")
            || low.starts_with("needs")
            || low.starts_with("missing")
            || low.starts_with("not ")
            || low.starts_with("unlisted")
            || low.starts_with("pending")
            || low.starts_with("waiting") =>
        {
            Some(Style::Status(Role::Attention))
        }
        _ if low.starts_with("failed")
            || low.starts_with("error")
            || low.starts_with("offline") =>
        {
            Some(Style::Status(Role::Interrupted))
        }
        _ => None,
    }
}

pub(crate) fn paint_value(
    text: &str,
    bg: Option<Colour>,
    selected: bool,
    bold_default: bool,
    theme: &Theme,
) -> String {
    if !palette::colour_allowed() || text.is_empty() {
        return text.to_owned();
    }
    let mut out = String::new();
    let rest = if let Some(after) = text.strip_prefix("* ") {
        out.push_str(&palette::styled_on("* ", Style::Accent, bg, true));
        after
    } else if let Some(after) = text.strip_prefix("★ ") {
        out.push_str(&palette::styled_on("★ ", Style::Accent, bg, true));
        after
    } else {
        text
    };
    let sep = if rest.contains(" · ") {
        " · "
    } else if rest.contains(" / ") {
        " / "
    } else {
        ""
    };
    if sep.is_empty() {
        out.push_str(&paint_value_piece(rest, bg, selected, bold_default, theme));
        return out;
    }
    for (idx, piece) in rest.split(sep).enumerate() {
        if idx > 0 {
            out.push_str(&palette::styled_on(sep, Style::Metadata, bg, false));
        }
        out.push_str(&paint_value_piece(piece, bg, selected, bold_default, theme));
    }
    out
}

fn paint_value_piece(
    piece: &str,
    bg: Option<Colour>,
    selected: bool,
    bold_default: bool,
    theme: &Theme,
) -> String {
    let trimmed = piece.trim();
    if let Some(colour) = thinking_colour(trimmed, theme) {
        return palette::colour_on(piece, colour, bg, selected || bold_default);
    }
    if let Some(style) = token_style(trimmed) {
        let bold = selected || (bold_default && style != Style::Dim);
        return palette::styled_on(piece, style, bg, bold);
    }
    if let Some(at) = piece.rfind(" ✓").or_else(|| piece.rfind(" ★")) {
        let head = &piece[..at];
        let tail = &piece[at..];
        let mark_style = if tail.contains('★') {
            Style::Accent
        } else {
            Style::Status(Role::Complete)
        };
        return format!(
            "{}{}",
            paint_value_piece(head, bg, selected, bold_default, theme),
            palette::styled_on(tail, mark_style, bg, true),
        );
    }
    text_style::paint(
        piece,
        if selected && bold_default { Level::Primary } else { Level::Secondary },
        bg,
        selected,
        selected && bold_default,
    )
}

pub(crate) fn paint_description(
    text: &str,
    bg: Option<Colour>,
    selected: bool,
    theme: &Theme,
) -> String {
    if !palette::colour_allowed() || text.is_empty() {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut quiet = String::new();
    let flush = |quiet: &mut String, out: &mut String| {
        if !quiet.is_empty() {
            out.push_str(&text_style::paint(quiet, Level::Secondary, bg, selected, false));
            quiet.clear();
        }
    };
    for token in text.split_inclusive(char::is_whitespace) {
        let word = token.trim_end();
        let ws = &token[word.len()..];
        let trimmed = word.trim_matches(|ch: char| matches!(ch, ',' | '.' | ';' | ':' | '(' | ')'));
        let style = if trimmed.starts_with('/') && trimmed.len() > 1 && !trimmed[1..].contains('/') {
            Some((Style::Accent, false))
        } else if (trimmed.starts_with('<') && trimmed.ends_with('>'))
            || (trimmed.starts_with('[') && trimmed.ends_with(']'))
            || (trimmed.contains('|') && trimmed.len() <= 24 && !trimmed.contains("://"))
        {
            Some((Style::Status(Role::Attention), false))
        } else if is_key_token(trimmed) {
            Some((Style::Accent, true))
        } else if trimmed == "✓" {
            Some((Style::Status(Role::Complete), true))
        } else if trimmed == "★" {
            Some((Style::Accent, true))
        } else if thinking_colour(trimmed, theme).is_some()
            && matches!(trimmed, "minimal" | "xhigh")
        {
            None
        } else {
            None
        };
        if let Some((st, bold)) = style {
            flush(&mut quiet, &mut out);
            out.push_str(&palette::styled_on(word, st, bg, selected || bold));
            if !ws.is_empty() {
                quiet.push_str(ws);
            }
        } else {
            quiet.push_str(token);
        }
    }
    flush(&mut quiet, &mut out);
    out
}

pub(crate) fn is_key_token(word: &str) -> bool {
    let low = word.to_ascii_lowercase();
    matches!(
        low.as_str(),
        "enter"
            | "enter/space"
            | "esc"
            | "escape"
            | "tab"
            | "shift+tab"
            | "left/right"
            | "up/down"
            | "↑/↓"
            | "↑↓"
            | "←/→"
            | "←→"
            | "pgup/pgdn"
            | "f1"
            | "f2"
            | "f3"
            | "f4"
            | "space"
    ) || low.starts_with("ctrl+")
        || low.starts_with("alt+")
        || low.starts_with("shift+")
        || (word.starts_with('^') && word.len() == 2 && word.as_bytes()[1].is_ascii_alphabetic())
}

pub(crate) fn paint_label(
    text: &str,
    kind: Kind,
    tone: ItemTone,
    bg: Option<Colour>,
    selected: bool,
    informational: bool,
    theme: &Theme,
) -> String {
    if !palette::colour_allowed() {
        return text.to_owned();
    }
    if tone == ItemTone::Caution {
        return palette::styled_on(text, Style::Status(Role::Attention), bg, selected);
    }
    if tone == ItemTone::Destructive {
        return palette::styled_on(text, Style::Error, bg, selected);
    }
    let trimmed = text.trim();
    if kind == Kind::Thinking {
        let base = trimmed.trim_end_matches(" ✓").trim_end_matches(" · default");
        if let Some(colour) = thinking_colour(base, theme) {
            return palette::colour_on(text, colour, bg, true);
        }
        if base.eq_ignore_ascii_case("off") {
            return text_style::paint(text, Level::Secondary, bg, selected, selected);
        }
    }
    if trimmed.starts_with('/') && trimmed.len() > 1 && !trimmed[1..].contains('/') {
        return palette::styled_on(text, Style::Accent, bg, selected);
    }
    if kind == Kind::Help && informational {
        return palette::styled_on(text, Style::Accent, bg, true);
    }
    if trimmed.starts_with("Start ") {
        return palette::styled_on(text, Style::Status(Role::Complete), bg, true);
    }
    if informational {
        return text_style::paint(text, Level::Secondary, bg, selected, selected);
    }
    text_style::paint(text, Level::Primary, bg, selected, selected)
}

impl Overlay {
    pub(crate) fn painted_view(&self, width: usize, height: usize) -> OverlayView {
        if self.detail.is_none() {
            if let Some(browser) = &self.browser {
                return browser.render(self, width, height, palette::colour_allowed());
            }
        }
        let mut view = self.view(width, height);
        fit_input(&mut view, width.max(1));
        if !palette::colour_allowed() {
            return view;
        }
        let width = width.max(1);
        let theme = crate::theme::current();
        if self.detail.is_some() {
            let last = view.lines.len().saturating_sub(1);
            for (row, line) in view.lines.iter_mut().enumerate() {
                if row == 0 {
                    *line = palette::styled_on(line, Style::Accent, None, true);
                } else if row == 1 || row == last {
                    *line = hint(line);
                } else if let Some(kv) = paint_kv_line(line, &theme) {
                    *line = kv;
                }
            }
            return view;
        }
        let title = view
            .lines
            .iter()
            .enumerate()
            .find_map(|(row, line)| (!line.is_empty() && !view.border_rows.contains(&row)).then_some(row));
        let filtered = self.filtered();
        let has_sections = super::has_sections(&filtered, self.kind);
        let value_col = self.uses_value_column();
        for (row, line) in view.lines.iter_mut().enumerate() {
            if view.border_rows.contains(&row) || line.is_empty() {
                continue;
            }
            if view.header_rows.contains(&row) {
                *line = paint_header_line(line, width);
            } else if Some(row) == title && !view.items.iter().any(|(at, _)| *at == row) {
                *line = paint_title(line, self.kind);
            } else if Some(row) == view.search_row {
                *line = paint_search_line(line);
            } else if let Some((_, index)) = view.items.iter().find(|(at, _)| *at == row) {
                if let Some(item) = filtered.get(*index) {
                    let selected = *index == self.index;
                    if super::is_section_at(&filtered, *index, self.kind) {
                        *line = section_heading(&item.label, width, true);
                    } else if view.col_width > 0 {
                        let under = has_sections && super::under_section(&filtered, *index, self.kind);
                        let last = under && super::is_last_in_section(&filtered, *index, self.kind);
                        *line = paint_table_item(
                            self,
                            item,
                            selected,
                            view.col_width,
                            under,
                            last,
                            value_col,
                            width,
                            &theme,
                        );
                    } else {
                        *line = paint_plain_item(self, line, item, selected, width, &theme);
                    }
                }
            } else if let Some(kv) = paint_kv_line(line, &theme) {
                *line = kv;
            } else {
                *line = hint(line);
            }
        }
        view
    }

    fn uses_value_column(&self) -> bool {
        self.menu_values
            || matches!(
                self.kind,
                Kind::Settings
                    | Kind::Scoped
                    | Kind::Skills
                    | Kind::Jev
                    | Kind::Runtimes
                    | Kind::RuntimePlugins
                    | Kind::RuntimeSetup
                    | Kind::Browse
            )
    }
}

fn paint_header_line(line: &str, width: usize) -> String {
    let gap = table_gap(width);
    if let Some((left, right)) = line.split_once(gap) {
        let lead_len = left.len() - left.trim_start_matches(' ').len();
        let (lead, left_body) = left.split_at(lead_len);
        let l = format!("\x1b[4m{}", palette::styled_on(left_body, Style::Accent, None, true));
        let r = format!("\x1b[4m{}", palette::styled_on(right, Style::Accent, None, true));
        return format!("{lead}{l}{}{r}", palette::styled(gap, Style::Border));
    }
    palette::styled_on(line, Style::Accent, None, true)
}

fn paint_title(line: &str, kind: Kind) -> String {
    if kind == Kind::Resume {
        if let Some((left, right)) = line.split_once("  ") {
            let trimmed_right = right.trim_start();
            let gap = " ".repeat(right.len() - trimmed_right.len() + 2);
            return format!(
                "{}{gap}{}",
                palette::styled_on(left, Style::Accent, None, true),
                paint_resume_meta(trimmed_right),
            );
        }
    }
    palette::styled_on(line, Style::Accent, None, true)
}

fn paint_resume_meta(text: &str) -> String {
    let mut out = String::new();
    for (idx, part) in text.split("  ").enumerate() {
        if idx > 0 {
            out.push_str("  ");
        }
        if part.contains(" | ") {
            for (s, seg) in part.split(" | ").enumerate() {
                if s > 0 {
                    out.push_str(&palette::styled(" | ", Style::Border));
                }
                if seg.starts_with('◉') {
                    out.push_str(&palette::styled_on(seg, Style::Accent, None, true));
                } else {
                    out.push_str(&palette::styled(seg, Style::Dim));
                }
            }
        } else if let Some((k, v)) = part.split_once(": ") {
            out.push_str(&palette::styled(&format!("{k}: "), Style::Dim));
            out.push_str(&palette::styled_on(v, Style::Accent, None, false));
        } else {
            out.push_str(&palette::styled(part, Style::Dim));
        }
    }
    out
}

fn paint_search_line(line: &str) -> String {
    for prompt in [SEARCH_PROMPT, "› "] {
        if let Some(text) = line.strip_prefix(prompt) {
            return format!(
                "{}{text}",
                palette::styled_on(prompt, Style::Accent, None, true),
            );
        }
    }
    line.to_owned()
}

#[allow(clippy::too_many_arguments)]
fn paint_table_item(
    overlay: &Overlay,
    item: &Item,
    selected: bool,
    col_w: usize,
    under_section: bool,
    is_last: bool,
    value_col: bool,
    width: usize,
    theme: &Theme,
) -> String {
    let bg = selected.then_some(theme.selected_bg);
    let info = overlay.informational(item);
    let mark = marker(selected, info);
    let rail_str = rail(under_section, is_last);
    let gap = table_gap(width);
    let label_raw = if overlay.kind == Kind::Settings
        && item.value == "model-thinking"
        && paint::cells(&item.label) > col_w
    {
        "Effort per model"
    } else {
        item.label.as_str()
    };
    let left_text = pad_cell(label_raw, col_w);
    let used_left = paint::cells(mark) + paint::cells(rail_str) + col_w;
    let gap_w = paint::cells(gap);
    let right_w = width.saturating_sub(used_left + gap_w);
    let desc_raw = if overlay.kind == Kind::Browse
        && !overlay.in_scope(crate::browse::SESSION_PICKER)
        && matches!(item.status.as_str(), "attached" | "history" | "child")
    {
        item.status.as_str()
    } else {
        item.description.as_str()
    };
    let right_fitted = if desc_raw.is_empty() || right_w == 0 {
        String::new()
    } else if overlay.path_descriptions
        && (desc_raw.starts_with('/') || desc_raw.starts_with("~/"))
    {
        super::input_tail(desc_raw, right_w)
    } else {
        fit_cell(desc_raw, right_w)
    };
    let mark_painted = if selected {
        palette::styled_on(
            mark,
            if info { Style::Dim } else { Style::Accent },
            bg,
            true,
        )
    } else {
        text_style::paint(mark, Level::Primary, bg, false, false)
    };
    let rail_painted = if rail_str.is_empty() {
        String::new()
    } else {
        palette::styled_on(rail_str, Style::Border, bg, false)
    };
    let left_painted = paint_label(&left_text, overlay.kind, item.tone, bg, selected, info, theme);
    let mut out = format!("{mark_painted}{rail_painted}{left_painted}");
    let mut used = used_left;
    if right_w > 0 {
        out.push_str(&palette::styled_on(gap, Style::Border, bg, false));
        used += gap_w;
        if !right_fitted.is_empty() {
            let right_painted = if value_col {
                paint_value(&right_fitted, bg, selected, selected, theme)
            } else {
                paint_description(&right_fitted, bg, selected, theme)
            };
            out.push_str(&right_painted);
            used += paint::cells(&right_fitted);
        }
    }
    if selected && width > used {
        out.push_str(&text_style::paint(
            &" ".repeat(width - used),
            Level::Primary,
            bg,
            true,
            false,
        ));
    }
    out
}

fn paint_plain_item(
    overlay: &Overlay,
    line: &str,
    item: &Item,
    selected: bool,
    width: usize,
    theme: &Theme,
) -> String {
    let bg = selected.then_some(theme.selected_bg);
    let info = overlay.informational(item);
    let (mark, body) = if let Some(rest) = line.strip_prefix("→ ") {
        (glyphs::pick("› ", "› ", "> "), rest)
    } else if let Some(rest) = line.strip_prefix("› ") {
        ("› ", rest)
    } else if let Some(rest) = line.strip_prefix("> ") {
        ("> ", rest)
    } else if let Some(rest) = line.strip_prefix("i ") {
        ("i ", rest)
    } else if let Some(rest) = line.strip_prefix("  ") {
        ("  ", rest)
    } else {
        ("", line)
    };
    let mark_painted = if selected {
        palette::styled_on(mark, if info { Style::Dim } else { Style::Accent }, bg, true)
    } else {
        text_style::paint(mark, Level::Primary, bg, false, false)
    };
    let body_painted = if overlay.kind == Kind::Trust && body.ends_with(" ✓") {
        let head = &body[..body.len() - 4];
        format!(
            "{}{}",
            paint_label(head, overlay.kind, item.tone, bg, selected, info, theme),
            palette::styled_on(" ✓", Style::Status(Role::Complete), bg, true),
        )
    } else if !item.description.is_empty() {
        if let Some(at) = body.rfind(&item.description) {
            format!(
                "{}{}",
                paint_label(&body[..at], overlay.kind, item.tone, bg, selected, info, theme),
                paint_value(&body[at..], bg, selected, false, theme),
            )
        } else {
            paint_label(body, overlay.kind, item.tone, bg, selected, info, theme)
        }
    } else {
        paint_label(body, overlay.kind, item.tone, bg, selected, info, theme)
    };
    let mut out = format!("{mark_painted}{body_painted}");
    let used = paint::cells(mark) + paint::cells(body);
    if selected && width > used {
        out.push_str(&text_style::paint(
            &" ".repeat(width - used),
            Level::Primary,
            bg,
            true,
            false,
        ));
    }
    out
}

pub(crate) fn paint_kv_line(line: &str, theme: &Theme) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.starts_with('(') && trimmed.ends_with(')') && trimmed.contains('/') {
        return Some(palette::styled(line, Style::Metadata));
    }
    if let Some(rest) = line.strip_prefix("  Now ") {
        if let Some((now_val, next_part)) = rest.split_once("  →  Enter ") {
            return Some(format!(
                "{}{}{}{}{}",
                palette::styled("  Now ", Style::Dim),
                paint_value(now_val, None, false, true, theme),
                palette::styled("  →  ", Style::Border),
                palette::styled_on("Enter ", Style::Accent, None, true),
                paint_value(next_part, None, false, true, theme),
            ));
        }
    }
    for sep in [" │ ", " | "] {
        if let Some((left, right)) = line.split_once(sep) {
            let lead_len = left.len() - left.trim_start_matches(' ').len();
            let (lead, key) = left.split_at(lead_len);
            if !key.trim().is_empty() && paint::cells(key.trim()) <= 24 {
                return Some(format!(
                    "{lead}{}{}{}",
                    palette::styled(key, Style::Dim),
                    palette::styled(sep, Style::Border),
                    paint_value(right, None, false, true, theme),
                ));
            }
        }
    }
    for prefix in ["Saved decision: ", "Current session: ", "Directory: "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            let lead_len = line.len() - line.trim_start_matches(' ').len();
            let lead = &line[..lead_len];
            return Some(format!(
                "{lead}{}{}",
                palette::styled(prefix, Style::Dim),
                paint_value(rest, None, false, true, theme),
            ));
        }
    }
    let lead_len = line.len() - line.trim_start_matches(' ').len();
    let (lead, body) = line.split_at(lead_len);
    if let Some((key, val)) = body.split_once("  ") {
        let key_trim = key.trim();
        let val_trim = val.trim();
        if matches!(
            key_trim,
            "Directory"
                | "Model"
                | "Provider"
                | "Effort"
                | "Workspace"
                | "Runtime"
                | "Saved"
                | "Saved effort"
                | "Now"
                | "Enter"
        ) && !val_trim.is_empty()
        {
            let spaces = " ".repeat(val.len() - val.trim_start_matches(' ').len() + 2);
            let key_painted = if key_trim == "Enter" {
                palette::styled_on(key, Style::Accent, None, true)
            } else {
                palette::styled(key, Style::Dim)
            };
            return Some(format!(
                "{lead}{key_painted}{spaces}{}",
                paint_value(val_trim, None, false, true, theme),
            ));
        }
    }
    None
}

fn fit_input(view: &mut OverlayView, width: usize) {
    let Some(row) = view.search_row else { return };
    let Some(line) = view.lines.get_mut(row) else { return };
    let plain = line
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>();
    let room = width.saturating_sub(1);
    if paint::cells(&plain) <= room {
        *line = plain;
    } else {
        let prefix = if plain.starts_with(SEARCH_PROMPT) {
            paint::truncate_cells(SEARCH_PROMPT, room)
        } else {
            String::new()
        };
        let available = room.saturating_sub(paint::cells(&prefix));
        let text = plain.strip_prefix(SEARCH_PROMPT).unwrap_or(&plain);
        let mut tail = Vec::new();
        let mut used = 0;
        for grapheme in text.graphemes(true).rev() {
            let cells = paint::cells(grapheme);
            if used + cells > available.saturating_sub(1) {
                break;
            }
            used += cells;
            tail.push(grapheme);
        }
        tail.reverse();
        *line = format!(
            "{prefix}{}{}",
            if available > 0 { "…" } else { "" },
            tail.concat()
        );
    }
    view.search_col = Some(u16::try_from(paint::cells(line)).unwrap_or(u16::MAX));
}

pub(crate) fn hint(text: &str) -> String {
    if !palette::colour_allowed() {
        return text.to_owned();
    }
    let theme = crate::theme::current();
    let sep = if text.contains(" · ") {
        " · "
    } else if text.contains(" | ") {
        " | "
    } else {
        ""
    };
    if sep.is_empty() {
        return hint_segment(text, &theme);
    }
    let mut out = String::new();
    for (idx, seg) in text.split(sep).enumerate() {
        if idx > 0 {
            out.push_str(&palette::styled(sep, Style::Border));
        }
        out.push_str(&hint_segment(seg, &theme));
    }
    out
}

fn hint_segment(seg: &str, theme: &Theme) -> String {
    let mut out = String::new();
    let mut quiet = String::new();
    let mut first_word = true;
    for token in seg.split_inclusive(char::is_whitespace) {
        let word = token.trim_end();
        let ws = &token[word.len()..];
        let short_key = first_word
            && !ws.is_empty()
            && word.len() == 1
            && matches!(word.as_bytes()[0], b'1'..=b'9' | b'q' | b'r' | b'x' | b'?' | b'/' | b'!');
        if !word.is_empty() {
            first_word = false;
        }
        if is_key_token(word) || short_key {
            if !quiet.is_empty() {
                out.push_str(&text_style::paint(&quiet, Level::Secondary, None, false, false));
                quiet.clear();
            }
            out.push_str(&palette::styled_on(word, Style::Accent, None, true));
            if !ws.is_empty() {
                quiet.push_str(ws);
            }
        } else if matches!(word, "(on)" | "(off)") {
            if !quiet.is_empty() {
                out.push_str(&text_style::paint(&quiet, Level::Secondary, None, false, false));
                quiet.clear();
            }
            out.push_str(&paint_value(word, None, false, false, theme));
            if !ws.is_empty() {
                quiet.push_str(ws);
            }
        } else {
            quiet.push_str(token);
        }
    }
    if !quiet.is_empty() {
        out.push_str(&text_style::paint(&quiet, Level::Secondary, None, false, false));
    }
    out
}
