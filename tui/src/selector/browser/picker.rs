use super::*;
use crate::palette::styled;

fn compact(text: &str, width: usize) -> String {
    let text = clean(text);
    if cells(&text) <= width || width < 5 {
        return truncate_cells(&text, width);
    }
    let suffix = tail(&text, width / 2);
    format!("{}{suffix}", truncate_cells(&text, width - cells(&suffix)))
}

fn field<'a>(view: &BrowserView, row: &'a BrowserRow, key: &str) -> &'a str {
    view.columns.iter().position(|c| c.id == key)
        .and_then(|i| row.cells.get(i)).map_or("", String::as_str)
}

fn mark(view: &BrowserView, row: &BrowserRow) -> String {
    let mut state = field(view, row, "state").to_owned();
    if state.is_empty() { state = field(view, row, "status").to_owned(); }
    if !row.reason.is_empty() { state = if row.word.is_empty() { "Setup".into() } else { row.word.clone() }; }
    if row.current && state.is_empty() { state = "Current".into(); }
    if row.filters.iter().any(|tag| tag == "default") && !state.contains("Default") {
        if !state.is_empty() { state.push_str(" · "); }
        state.push_str("Default");
    }
    if row.filters.iter().any(|tag| tag == "starred") { state.insert_str(0, "* "); }
    state
}

fn verb<'a>(view: &'a BrowserView, row: &'a BrowserRow) -> &'a str {
    if row.step.is_some() && !row.enabled { "Set up" }
    else if row.action.is_empty() { "Details" }
    else if !row.primary.is_empty() { &row.primary }
    else { &view.primary_label }
}

impl Browser {
    fn comparison(&self, row: &BrowserRow) -> Vec<(String, String)> {
        let mut facts = vec![("Selection".into(), row.label.clone())];
        let native = field(&self.view, row, "model");
        if row.id.starts_with("model:") {
            facts.push(("Model ID".into(), row.action.clone()));
            facts.push(("Effect".into(),format!("{} · Stay in this chat",self.view.primary_label)));
        } else if !native.is_empty() {
            facts.push(("Provider".into(), row.category.clone()));
            facts.push(("Model ID".into(), native.to_owned()));
        }
        if !row.reason.is_empty() { facts.push(("Status".into(), row.reason.clone())); }
        let state = mark(&self.view, row);
        if !state.is_empty() { facts.push(("State".into(),state)); }
        facts.extend(row.facts.iter().cloned());
        if !row.description.is_empty() && !row.id.starts_with("model:") && !facts.iter().any(|(_, value)| value == &row.description) {
            facts.push(("Details".into(), self.described(row)));
        }
        facts
    }

    pub(in crate::selector) fn inspect(&self, title: &str) -> crate::ui::detail::Detail {
        let mut lines = vec![clean(&self.view.context), clean(&self.view.summary)];
        if !self.view.next.is_empty() { lines.push(clean(&self.view.next)); }
        if let Some(row) = self.selected_row() {
            lines.push(format!("On return · Enter {}", verb(&self.view, row)));
            for (name, value) in self.comparison(row) {
                lines.push(format!("\n{}\n{}", clean(&name), clean(&value)));
            }
            if row.id.starts_with("model:") {
                if !row.description.is_empty() { lines.push(format!("\n{}",clean(&row.description))); }
                lines.push(format!("\n{}", crate::selector::browser_adapters::MODEL_KEYS));
            }
        } else if self.visible().is_empty() {
            lines.push(self.view.empty_message.clone());
        } else {
            lines.push("No row selected. Use ↑ or ↓ to choose one.".into());
        }
        if !self.view.status.is_empty() { lines.push(format!("\n{}", clean(&self.view.status))); }
        crate::ui::detail::Detail::reader(format!("{title} · Details"), &lines.join("\n"))
    }

    fn inspector(&self, canvas: &mut Canvas, row: &BrowserRow, x: usize, width: usize, top: usize, end: usize) {
        let mut y = top;
        let div = crate::glyphs::pick("│", "│", "|");
        let theme = crate::theme::current();
        for line in top..end {
            canvas.put_style(x - 1, line, 1, div, Style::Border, false, false);
        }
        for (name, value) in self.comparison(row) {
            let lines = crate::paint::wrap_words(&clean(&value), width.saturating_sub(2).max(1));
            if y + 1 + lines.len() > end {
                if y < end {
                    canvas.put_painted(x + 1, y, presentation::hint(&fit("F1  More details", width - 1)));
                }
                break;
            }
            canvas.put_painted(x + 1, y, palette::styled_on(&fit(&name.to_uppercase(), width - 1), Style::Accent, None, true));
            y += 1;
            let semantic = matches!(name.as_str(), "State" | "Status" | "Setup" | "Effect");
            for line in lines {
                if semantic {
                    canvas.put_painted(x + 1, y, presentation::paint_value(&fit(&line, width - 1), None, false, true, &theme));
                } else {
                    canvas.put(x + 1, y, width - 1, &line, Level::Primary, false, false);
                }
                y += 1;
            }
        }
        canvas.hit(x, top, width, end - top, BrowserTarget::Inspect(row.id.clone()));
    }

    fn shortcuts(&self, canvas: &mut Canvas, row: &BrowserRow, x: usize, y: usize, width: usize) {
        let starred = row.filters.iter().any(|tag| tag == "starred");
        let here = row.facts.iter().any(|(name, value)| name == "Price" && value == "on this computer");
        let trial = match (width >= 57, here) {
            (true, false) => "Ctrl+T Trial (may cost)", (false, false) => "^T Trial may cost",
            (true, true) => "Ctrl+T Trial", (false, true) => "^T Trial",
        };
        let star = if starred { "Unstar" } else { "Star" };
        let star = if width >= 57 {format!("Ctrl+F {star} for cycle")} else {format!("^F {star}")};
        let save = if width >= 57 { "Ctrl+S Default" } else { "^S Default" };
        let mut at = x;
        for (ch, label) in [('t',trial),('f',star.as_str()),('s',save)] {
            let size = cells(label);
            if at+size > x+width { break; }
            canvas.put_painted(at, y, presentation::hint(label));
            canvas.hit(at, y, size, 1, BrowserTarget::Shortcut(row.id.clone(), ch));
            at += size+2;
        }
    }

    fn picker_footer(&self, canvas: &mut Canvas, selected: Option<&BrowserRow>, x: usize, y: usize, width: usize) {
        let end = x+width;
        let mut at = x;
        let alternate = match self.state.focus {
            BrowserFocus::Categories if canvas.hits.iter().any(|h| matches!(h.target,BrowserTarget::Category(_) | BrowserTarget::CategoryCycle)) =>
                Some(("Next group",BrowserTarget::CategoryCycle)),
            BrowserFocus::Filters if canvas.hits.iter().any(|h| matches!(h.target,BrowserTarget::Filter(_) | BrowserTarget::FilterCycle)) =>
                Some(("Next filter",BrowserTarget::FilterCycle)),
            BrowserFocus::Layout if canvas.hits.iter().any(|h|matches!(h.target,BrowserTarget::ToggleLayout)) =>
                Some(("Toggle layout",BrowserTarget::ToggleLayout)),
            BrowserFocus::Secondary => self.view.secondary.as_ref().map(|(text,_)|(text.as_str(),BrowserTarget::Secondary)),
            _ => None,
        };
        if let Some((action,target)) = alternate {
            let text=fit(&format!("Enter {action}"),width);
            canvas.put_style(at,y,cells(&text),&text,Style::Accent,true,true);
            canvas.hit(at,y,cells(&text),1,target);
            at+=cells(&text)+2;
            if let Some(row)=selected {
                let label=verb(&self.view,row);
                if at+cells(label)<end {
                    canvas.put(at,y,cells(label),label,Level::Primary,false,false);
                    canvas.hit(at,y,cells(label),1,BrowserTarget::Apply(row.id.clone()));
                    at+=cells(label)+2;
                }
            }
        } else if let Some(row) = selected {
            let action = verb(&self.view, row);
            let label = if cells(action)+15 <= width {format!("Enter {action}")} else {
                let short=match action {
                    "Choose for start"=>"Choose","Use now"=>"Use","Clear next"=>"Clear",
                    "Open browser"=>"Browser","Use environment"=>"Use env","Keep current"=>"Keep",
                    "Find provider"=>"Find",other=>other,
                };
                format!("{} {}",crate::glyphs::pick("↵","↵","Ent"),short)
            };
            let size = cells(&label).min(width);
            canvas.put_style(at, y, size, &label, Style::Accent, true, true);
            canvas.hit(at, y, size, 1, BrowserTarget::Apply(row.id.clone()));
            at += size+2;
        } else {
            let label = match (self.visible().is_empty(), self.state.query.is_empty()) {
                (false, false) => "↑↓ Choose  Esc clear",
                (false, true) => "↑↓ Choose  Esc back",
                (true, false) => "Esc clear filter",
                (true, true) => "Esc back",
            };
            canvas.put_painted(at, y, presentation::hint(&fit(label, width)));
            at += cells(label)+2;
        }
        if let Some((label,_)) = self.view.secondary.as_ref().filter(|_| self.state.focus!=BrowserFocus::Secondary) {
            if at+cells(label) <= end {
                canvas.put_style(at, y, cells(label), label, Style::Accent, self.state.focus==BrowserFocus::Secondary, false);
                canvas.hit(at, y, cells(label), 1, BrowserTarget::Secondary);
                at += cells(label)+2;
            }
        }
        if let Some(row) = selected {
            let back = if self.state.query.is_empty() {"Esc back"} else {"Esc clear"};
            let remaining = end.saturating_sub(at);
            let label = if remaining >= 14 { "F1 Details" } else { "F1" };
            if remaining >= cells(label) {
                canvas.put_painted(at, y, presentation::hint(label));
                canvas.hit(at, y, cells(label), 1, BrowserTarget::Inspect(row.id.clone()));
                at += cells(label)+1;
            }
            let back = if at+cells(back)<=end {back} else {"Esc"};
            if at+cells(back)<=end {
                let help = if at+cells(back)+26<=end {format!("↑↓ Move  Ctrl+B Layout  {back}")} else {back.to_owned()};
                canvas.put_painted(end-cells(&help), y, presentation::hint(&help));
            }
        }
    }

    fn note(&self, selected: Option<&BrowserRow>, width: usize) -> String {
        let Some(row) = selected else {
            return if !self.visible().is_empty() { "No row selected".into() }
                else if self.state.query.is_empty() { String::new() } else { "Esc clears search".into() };
        };
        if !row.reason.is_empty() { return row.reason.clone(); }
        if row.always { return self.described(row); }
        if !self.view.status.is_empty() { return self.view.status.clone(); }
        if let Some((_,trial)) = row.facts.iter().find(|(key,_)| key=="Trial") { return trial.clone(); }
        let window = field(&self.view, row, "window");
        if window.is_empty() { return self.described(row); }
        let cost = field(&self.view, row, "price");
        let cost = if cost.contains('/') {format!("${cost} per 1M")} else {cost.into()};
        let tools = row.facts.iter().find(|(name,_)|name=="Tools").map_or("Unknown",|(_,v)|v.as_str());
        if width < 36 { format!("{window} · {cost}") } else { format!("{window}  ·  {cost}  ·  Tools {tools}") }
    }

    pub(super) fn render_picker(&self, overlay: &Overlay, width: usize, rows: usize, pad: usize, painted: bool) -> OverlayView {
        let mut canvas = Canvas::new(width, rows);
        let batch = self.visible();
        let focus = batch.iter().position(|row| Some(&row.id) == self.state.selected.as_ref());
        let selected = focus.map(|index| batch[index]);
        let count = batch.iter().filter(|row| !row.divider && !row.always).count();
        let inner = width - 2 * pad;
        let wide = width >= 96 && rows >= 17;
        let list = if wide { (inner * 58 / 100).max(51) } else { inner };
        let scope = rows >= 6;
        let title = rows >= 9;
        let facets = rows >= 11 && inner>=24 && (!self.view.categories.is_empty() || !self.view.filters.is_empty());
        let next_lines = if rows>=8 && cells(&self.view.summary)+3+cells(&self.view.next)>inner {
            wrapped(&self.view.next,inner,rows.saturating_sub(10).max(1))
        } else {Vec::new()};
        let query_y = usize::from(title) + usize::from(scope) + next_lines.len();
        let heading = rows >= 10 && inner >= 38;
        let top = query_y + usize::from(rows >= 3) + usize::from(facets) + usize::from(heading);
        let model = overlay.kind == Kind::Model;
        let hints = model && rows >= 6;
        let controls = 1 + usize::from(hints);
        let keep = focus.zip(self.state.result_offset.get())
            .and_then(|(index, first)| index.checked_sub(first))
            .filter(|&row| row < self.state.capacity.get())
            .map_or(1, |row| row + 1);
        let note = if rows>=5 && (!model || rows>=9 || !self.view.status.is_empty()) {
            let room = rows.saturating_sub(top+controls+keep);
            let note = self.note(selected,inner);
            wrapped(&note,inner,room.min(if self.view.status.is_empty() {2} else {4}))
        } else { Vec::new() };
        let rule = rows>=14 && top+controls+note.len()+keep.max(3)<rows;
        let foot = controls + note.len() + usize::from(rule);
        let end = rows.saturating_sub(foot);
        let space = end.saturating_sub(top);
        self.state.capacity.set(space.max(1));
        self.state.category_capacity.set(1);
        if title {
            let layout = if self.state.mode == LayoutMode::Browser { "[Compact]" } else { "[Browse]" };
            let heading = if self.view.context.is_empty() { overlay.title.clone() }
                else { format!("{} · {}", overlay.title, self.view.context) };
            let size = if inner >= 35 && cells(&heading) + 1 + cells(layout) <= inner { cells(layout) } else { 0 };
            let room = if size == 0 { inner } else { inner - size - 1 };
            canvas.put_painted(pad, 0, styled(&compact(&heading, room), Style::Accent));
            canvas.put(width-pad-size, 0, size, layout, Level::Secondary, self.state.focus==BrowserFocus::Layout, false);
            canvas.hit(width-pad-size, 0, size, 1, BrowserTarget::ToggleLayout);
        }
        if scope {
            let y=usize::from(title);
            let extra=cells(&self.view.next);
            let available=if !next_lines.is_empty() || extra==0 {inner} else {inner.saturating_sub((extra+3).min(inner/2))};
            let now=compact(&self.view.summary, available);
            canvas.put(pad, y, available, &now, Level::Primary, false, false);
            if !next_lines.is_empty() {
                for (i,line) in next_lines.iter().enumerate() {
                    canvas.put_painted(pad,y+1+i,styled(&fit(line,inner),Style::Status(crate::status_style::Role::Attention)));
                }
            } else if extra>0 {
                let x=cells(&now)+3;
                let room=inner.saturating_sub(x);
                canvas.put_painted(pad+x,y,styled(&compact(&self.view.next,room),Style::Status(crate::status_style::Role::Attention)));
            }
        }
        if rows >= 3 {
            let counter = if inner < 32 { String::new() } else if count == 1 { "1 result".into() } else {format!("{count} results")};
            let room = inner.saturating_sub(cells(&counter) + 1);
            let query = tail(&self.state.query, room.saturating_sub(3));
            canvas.put_style(pad, query_y, 2, "> ", Style::Accent, false, true);
            if room > 2 {
                canvas.put(pad + 2, query_y, room - 2, &query, Level::Primary, false, true);
            }
            canvas.hit(pad, query_y, room, 1, BrowserTarget::Query);
            canvas.put_style(width-pad-cells(&counter), query_y, cells(&counter), &counter, Style::Metadata, false, false);
            if self.state.focus == BrowserFocus::Query {
                canvas.cursor = Some((query_y, (pad + 2 + cells(&query)).min(width - 1)));
            }
        }
        if facets { self.render_facets(&mut canvas, pad, query_y + 1, inner, true); }
        let state_w = if list >= 62 { 19 } else if list >= 34 { 13 }
            else if model {list.saturating_sub(14).min(4)} else { list.saturating_sub(13).min(8) };
        let source_w = if list >= 45 && self.view.columns.iter().any(|c| c.id == "provider") { 14 }
            else if list >= 39 && matches!(overlay.kind, Kind::Login | Kind::Logout) { 11 } else { 0 };
        let size_w = if model && list >= 45 { 9 } else { 0 };
        let label_w = list.saturating_sub(state_w + source_w + size_w);
        let col_div = crate::glyphs::pick("│ ", "│ ", "| ");
        let theme = crate::theme::current();
        let show_div = list >= 44;
        if heading {
            let y = top - 1;
            let hdr_cell = |text: &str, w: usize| {
                let s = super::pad(&fit(text, w), w);
                if painted {
                    format!("\x1b[4m{}", palette::styled_on(&s, Style::Accent, None, true))
                } else {
                    s
                }
            };
            let noun = match overlay.kind { Kind::Model => "Model", Kind::Login | Kind::Logout => "Connection", _ => "Choice" };
            canvas.put_painted(pad+2, y, hdr_cell(noun, label_w.saturating_sub(3)));
            let source = if self.view.columns.iter().any(|c|c.id=="models") {"Models"}
                else if self.view.columns.iter().any(|c|c.id=="provider") {"Source"} else {"Method"};
            if source_w > 0 {
                let off = if show_div && source_w >= 6 { 2 } else { 0 };
                if off > 0 { canvas.put_style(pad + label_w, y, 2, col_div, Style::Border, false, false); }
                canvas.put_painted(pad + label_w + off, y, hdr_cell(source, source_w - off));
            }
            if size_w > 0 {
                let off = if show_div && size_w >= 7 { 2 } else { 0 };
                if off > 0 { canvas.put_style(pad + label_w + source_w, y, 2, col_div, Style::Border, false, false); }
                canvas.put_painted(pad + label_w + source_w + off, y, hdr_cell("Window", size_w - off));
            }
            if state_w > 0 {
                let off = if show_div && state_w >= 6 { 2 } else { 0 };
                if off > 0 { canvas.put_style(pad + list - state_w, y, 2, col_div, Style::Border, false, false); }
                let state_label = self.view.columns.iter().find(|column|column.id=="state").map_or("State",|column|column.label.as_str());
                canvas.put_painted(pad + list - state_w + off, y, hdr_cell(state_label, state_w - off));
            }
        }
        let offset = self.result_start(focus, batch.len(), space, space / 2);
        canvas.hit(pad, top, list, space, BrowserTarget::Results);
        if batch.is_empty() {
            canvas.put(pad, top, list, &self.view.empty_message, Level::Secondary, false, false);
        }
        let has_groups = batch.iter().any(|row| row.divider && !row.label.is_empty());
        for (at, row) in batch.iter().enumerate().skip(offset).take(space) {
            let y = top + at - offset;
            if row.divider {
                if !row.label.is_empty() {
                    canvas.put_painted(pad, y, presentation::section_heading(&row.label, list, painted));
                } else {
                    canvas.put_style(pad, y, list, &crate::glyphs::pick("─", "─", "-").repeat(list), Style::Border, false, false);
                }
                continue;
            }
            let chosen = focus == Some(at);
            if chosen {
                canvas.select_band(pad, y, list);
            }
            let bg = chosen.then_some(theme.selected_bg);
            let marker = if chosen { crate::glyphs::pick("› ", "› ", "> ") } else { "  " };
            let mut x = pad;
            if chosen {
                canvas.put_style(x, y, 2, marker, Style::Accent, true, true);
            } else {
                canvas.put(x, y, 2, marker, Level::Primary, false, false);
            }
            x += 2;
            let under = has_groups
                && (0..at).rev().any(|prev| batch[prev].divider && !batch[prev].label.is_empty());
            let is_last = under && (at + 1 >= batch.len() || batch[at + 1].divider);
            if under && label_w >= 14 {
                canvas.put_style(x, y, 2, presentation::rail(true, is_last), Style::Border, chosen, false);
                x += 2;
            }
            if let Some(badge) = &row.badge {
                let icon = if chosen { &badge.selected } else { &badge.normal };
                if label_w >= (x - pad) + cells(icon) + 6 {
                    canvas.put_painted(x, y, icon.clone());
                    x += cells(icon)+1;
                }
            }
            let owner = field(&self.view, row, "provider");
            let mut source = if owner.is_empty() {field(&self.view, row, "with")} else {owner};
            if source.is_empty() { source = field(&self.view, row, "models"); }
            let room = (pad+label_w).saturating_sub(x);
            let room = if row.always || list<34 && model && mark(&self.view,row).is_empty() { list.saturating_sub(x - pad) } else { room };
            let label = if model && cells(&row.label) >= room {
                row.label.strip_suffix(":latest").unwrap_or(&row.label)
            } else { &row.label };
            let label = if source_w == 0 && !owner.is_empty() {
                if list < 34 {
                    let source = crate::paint::truncate_cells(owner,3);
                    format!("{source}/{}",compact(label,room.saturating_sub(cells(&source)+2)))
                } else {format!("{owner}/{label}")}
            } else { label.to_owned() };
            let muted = !row.enabled || !row.reason.is_empty() || row.filters.iter().any(|v| v=="over-context");
            canvas.put(x, y, room, &super::pad(&compact(&label, room.saturating_sub(1)), room),
                if muted {Level::Secondary} else {Level::Primary}, chosen, chosen);
            if !row.always {
                let mut state = mark(&self.view, row);
                let state_off = if show_div && state_w >= 6 { 2 } else { 0 };
                let state_room = state_w.saturating_sub(state_off);
                if cells(&state)>state_room { state=state.replace("Current","Now").replace("Default","Def").replace(" · "," "); }
                if state.is_empty() && row.cells.is_empty() { state.clone_from(&row.primary); }
                if state_room < 8 { state=state.replace("Current","Now").replace("Running","Up").replace("No answer","Offline"); }
                if source_w > 0 {
                    let off = if show_div && source_w >= 6 { 2 } else { 0 };
                    if off > 0 { canvas.put_style(pad + label_w, y, 2, col_div, Style::Border, chosen, false); }
                    let w = source_w - off;
                    let src_padded = super::pad(&compact(source, w.saturating_sub(1)), w);
                    if painted && matches!(overlay.kind, Kind::Login | Kind::Logout) {
                        canvas.put_painted(pad + label_w + off, y, presentation::paint_value(&src_padded, bg, chosen, false, &theme));
                    } else {
                        canvas.put(pad + label_w + off, y, w, &src_padded, Level::Secondary, chosen, false);
                    }
                }
                if size_w > 0 {
                    let off = if show_div && size_w >= 7 { 2 } else { 0 };
                    if off > 0 { canvas.put_style(pad + label_w + source_w, y, 2, col_div, Style::Border, chosen, false); }
                    let w = size_w - off;
                    canvas.put_style(pad + label_w + source_w + off, y, w, &super::pad(field(&self.view, row, "window"), w), Style::Metadata, chosen, false);
                }
                if state_w > 0 {
                    if state_off > 0 { canvas.put_style(pad + list - state_w, y, 2, col_div, Style::Border, chosen, false); }
                    let w = state_w - state_off;
                    let state_padded = super::pad(&fit(&state, w), w);
                    if painted {
                        canvas.put_painted(
                            pad + list - state_w + state_off,
                            y,
                            presentation::paint_value(&state_padded, bg, chosen, false, &theme),
                        );
                    } else {
                        canvas.put(pad + list - state_w + state_off, y, w, &state_padded, Level::Primary, chosen, chosen);
                    }
                }
            }
            let target = BrowserTarget::Row(row.id.clone());
            for fragment in &canvas.rows[y] {
                if fragment.x<pad || fragment.x>=pad+list {continue;}
                let occupied = cells(fragment.text.trim_end());
                if occupied>0 {
                    canvas.hits.push(BrowserHit{rect:BrowserRect{x:fragment.x, y, width:occupied, height:1},target:target.clone()});
                }
            }
        }
        if wide {
            if let Some(row) = selected {
                self.inspector(&mut canvas, row, pad+list+2, inner-list-2, query_y+1+usize::from(facets), end);
            }
        }
        if rule {
            canvas.put_painted(pad,end,styled(&crate::glyphs::pick("─","─","-").repeat(inner),Style::Border));
        }
        for (i,line) in note.iter().enumerate() {
            canvas.put(pad, end+usize::from(rule)+i,inner,line,Level::Secondary,false,false);
        }
        if hints {
            if let Some(row) = selected.filter(|row| !row.always && row.enabled) {
                self.shortcuts(&mut canvas, row, pad, rows-2, inner);
            }
        }
        self.picker_footer(&mut canvas, selected, pad, rows-1, inner);
        self.remember_focus(&canvas);
        canvas.finish(painted)
    }
}
