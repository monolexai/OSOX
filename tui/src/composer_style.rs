use lib_presentation::composer::{Border,Bottom,Chrome,Fill,Lead,Marker,Pack,Separator,StatusSeat,Top};
use std::{cell::RefCell,sync::Arc};
thread_local! {static ACTIVE:RefCell<Option<Arc<Pack>>>=const {RefCell::new(None)};}

pub(crate) fn current()->Option<Arc<Pack>> {ACTIVE.with(|active|active.borrow().clone())}
pub(crate) fn label()->String {current().map_or_else(||"Classic".into(),|pack|format!("{} {}",pack.name,pack.version))}
pub(crate) fn set(pack:Option<Arc<Pack>>) {ACTIVE.with(|active|*active.borrow_mut()=pack);}
pub(crate) fn chrome()->Option<Chrome> {current().map(|pack|pack.chrome.clone())}
pub(crate) fn preview<T>(pack:Option<Arc<Pack>>,render:impl FnOnce()->T)->T {
    struct Restore(Option<Arc<Pack>>);
    impl Drop for Restore {fn drop(&mut self){set(self.0.take());}}
    let _restore=Restore(current());set(pack);render()
}
pub(crate) fn prefix(padding:usize)->Option<String> {
    let chrome=chrome()?;
    if chrome.lead!=Lead::Legacy || chrome.top!=Top::Legacy {
        let lead=match chrome.lead {
            Lead::Chevron=>crate::glyphs::pick("❯ ","❯ ","> "),
            Lead::Curve=>crate::glyphs::pick("╰─ ","╰─ ","+- "),
            Lead::Caps=>crate::glyphs::pick("▐","▐","|"),
            Lead::Rail=>crate::glyphs::pick("▎","▎","|"),
            Lead::None=>"",Lead::Legacy=>match chrome.marker {Marker::Chevron=>crate::glyphs::pick("❯ ","❯ ","> "),Marker::Dot=>"· ",Marker::Plain=>""},
        };
        if matches!(chrome.lead,Lead::Caps|Lead::Rail) {return Some(format!("{lead}{}"," ".repeat(padding+usize::from(chrome.inset))));}
        let side=if chrome.top==Top::Rounded {crate::glyphs::pick("│","│","|")} else {""};
        return Some(format!("{side}{}{lead}"," ".repeat(padding+usize::from(chrome.inset))));
    }
    let mark=match chrome.marker {Marker::Chevron=>crate::glyphs::pick("❯ ","❯ ","> "),Marker::Dot=>crate::glyphs::pick("· ","· ","* "),Marker::Plain=>""};
    Some(format!("{}{}{mark}",if chrome.border==Border::Box {crate::glyphs::pick("│","│","|")}else{""}," ".repeat(padding+usize::from(chrome.inset))))
}
pub(crate) fn continuation(origin:usize)->String {
    let side=chrome().map(|chrome|match chrome.lead {Lead::Caps=>crate::glyphs::pick("▐","▐","|"),Lead::Rail=>crate::glyphs::pick("▎","▎","|"),_=>if chrome.top==Top::Rounded||chrome.top==Top::Legacy&&chrome.border==Border::Box {crate::glyphs::pick("│","│","|")} else {""}}).unwrap_or("");
    if !side.is_empty()&&origin>0 {format!("{side}{}"," ".repeat(origin-1))}
    else {" ".repeat(origin)}
}
pub(crate) fn right_cells()->usize {chrome().map_or(0,|chrome|if chrome.top==Top::Rounded {if chrome.bottom==Bottom::Merged {2}else{1}}else{usize::from(chrome.lead==Lead::Caps||chrome.top==Top::Legacy&&chrome.border==Border::Box)})}
pub(crate) fn finish_row(mut row:String,width:usize)->String {
    if extended() {return row;}
    if right_cells()>0 {
        row.push_str(&" ".repeat(width.saturating_sub(1).saturating_sub(crate::paint::cells(&row))));
        row.push_str(crate::glyphs::pick("│","│","|"));
    }
    row
}
pub(crate) fn border(width:usize,top:bool)->Option<String> {
    let chrome=chrome()?;
    if top&&chrome.top!=Top::Legacy {return top_row(width,"");}
    if !top&&chrome.bottom!=Bottom::Legacy {return bottom_row(width);}
    let row=match chrome.border {
        Border::None=>return None,
        Border::Rule=>crate::glyphs::pick("─","─","-").repeat(width),
        Border::Box if width<2=>crate::glyphs::pick("─","─","-").repeat(width),
        Border::Box=>format!("{}{}{}",if crate::glyphs::ascii(){'+'}else if top {'╭'}else{'╰'},crate::glyphs::pick("─","─","-").repeat(width-2),if crate::glyphs::ascii(){'+'}else if top {'╮'}else{'╯'}),
    };
    Some(crate::palette::styled(&row,crate::palette::Style::Border))
}

pub(crate) fn extended()->bool {chrome().is_some_and(|c|c.top!=Top::Legacy||c.bottom!=Bottom::Legacy||c.lead!=Lead::Legacy)}
pub(crate) fn seat()->StatusSeat {chrome().map_or(StatusSeat::Legacy,|c|c.status_seat)}
pub(crate) fn band()->bool {chrome().is_some_and(|c|c.top==Top::Band)}
pub(crate) fn gap()->usize {usize::from(chrome().is_some_and(|c|c.gap))}
pub(crate) fn top_rows()->usize {chrome().map_or(1,|c|usize::from(if c.top==Top::Legacy {c.border!=Border::None} else {c.top!=Top::None}))}
pub(crate) fn bottom_rows(caret_on_last:bool)->usize {chrome().map_or(1,|c|usize::from(match c.bottom {Bottom::Legacy=>c.border!=Border::None,Bottom::None=>false,Bottom::Rule=>true,Bottom::Merged=>caret_on_last}))}
pub(crate) fn top_row(width:usize,status:&str)->Option<String> {
    let chrome=chrome()?;
    let rule=crate::glyphs::pick("─","─","-");
    let row=match chrome.top {
        Top::Legacy=>return border(width,true),Top::None=>return None,
        Top::Band=>return Some(band_row(status,width)),
        Top::Rule|Top::RuleChip=>{
            let chip=if chrome.top==Top::RuleChip||chrome.status_seat==StatusSeat::OnRule {crate::paint::truncate_cells(status,width.saturating_sub(2))}else{String::new()};
            if chip.is_empty(){rule.repeat(width)}else{format!("{} {chip}{rule}",rule.repeat(width.saturating_sub(crate::paint::cells(&chip)+2)))}
        }
        Top::Rounded=>{
            if width<2 {return Some(rule.repeat(width));}
            let inset=usize::from(chrome.inset).min(width-2);
            let status=crate::paint::truncate_cells(status,width.saturating_sub(2+inset));
            format!("{}{}{}{}",crate::glyphs::pick("╭","╭","+"),rule.repeat(inset),status,
                format!("{}{}",rule.repeat(width.saturating_sub(2+inset+crate::paint::cells(&status))),crate::glyphs::pick("╮","╮","+")))
        }
    };
    Some(crate::palette::styled(&row,crate::palette::Style::Border))
}
fn band_row(status:&str,width:usize)->String {
    if status.is_empty()||width==0 {return String::new();}
    let left=crate::glyphs::pick("◖","\u{e0b6}","[");
    let right=crate::glyphs::pick("◗","\u{e0b4}","]");
    let cap_width=crate::paint::cells(left)+crate::paint::cells(right);
    if width<cap_width {return crate::paint::truncate_cells(left,width);}
    let pad=usize::from(width>=cap_width+2);
    let text=crate::paint::truncate_cells(status,width.saturating_sub(cap_width+2*pad));
    let interior=format!("{}{text}{}"," ".repeat(pad)," ".repeat(pad));
    if !crate::palette::colour_allowed(){return format!("{left}{interior}{right}");}
    let theme=crate::theme::current();
    let cap=crate::palette::foreground(theme.selected_bg);
    let body=crate::palette::tinted(&format!("{}{interior}",crate::palette::foreground(theme.selected_text)),theme.selected_bg);
    format!("{}{cap}{left}{body}{}{cap}{right}{}",crate::palette::RESET,crate::palette::RESET,crate::palette::RESET)
}
pub(crate) fn bottom_row(width:usize)->Option<String> {
    let chrome=chrome()?;
    match chrome.bottom {
        Bottom::Legacy=>border(width,false),Bottom::None=>None,
        Bottom::Rule=>Some(crate::palette::styled(&crate::glyphs::pick("─","─","-").repeat(width),crate::palette::Style::Border)),
        Bottom::Merged=>Some(if width<2 {crate::glyphs::pick("─","─","-").repeat(width)} else {format!("{}{}{}",crate::glyphs::pick("╰","╰","+"),crate::glyphs::pick("─","─","-").repeat(width-2),crate::glyphs::pick("╯","╯","+"))}),
    }
}
pub(crate) fn frame_row(mut row:String,width:usize,last:bool,caret_row:bool)->String {
    if !extended()||caret_row {return row;}
    let Some(chrome)=chrome() else{return row;};
    let merged=chrome.bottom==Bottom::Merged&&last;
    if merged&&row.starts_with(crate::glyphs::pick("│","│","|")) {
        let origin=crate::paint::cells(&prefix(crate::settings::editor_pad()).unwrap_or_default());
        let source=row.chars().skip(origin).collect::<String>();
        row=format!("{}{}{}",crate::glyphs::pick("╰─","╰─","+-")," ".repeat(origin.saturating_sub(2)),source);
    }
    let tail=if merged {crate::glyphs::pick("─╯","─╯","-+")} else if chrome.top==Top::Rounded {crate::glyphs::pick("│","│","|")} else if chrome.lead==Lead::Caps {crate::glyphs::pick("▌","▌","|")} else {""};
    if !tail.is_empty(){row.push_str(&" ".repeat(width.saturating_sub(crate::paint::cells(tail)+crate::paint::cells(&row))));row.push_str(tail);}
    row
}
pub(crate) fn background_mode()->Option<crate::settings::ComposerBackground> {
    let chrome=chrome()?;
    match if chrome.fill==Fill::Legacy {chrome.composer_background}else{chrome.fill} {
        Fill::Legacy=>None,Fill::Theme=>Some(crate::settings::ComposerBackground::Theme),Fill::Subtle=>Some(crate::settings::ComposerBackground::Subtle),Fill::None=>Some(crate::settings::ComposerBackground::None),
    }
}
pub(crate) fn workzone_separator()->Option<Option<&'static str>> {
    match chrome()?.workzone_separator {Separator::Legacy=>None,Separator::Off=>Some(None),Separator::Bottom|Separator::Lower|Separator::Center=>Some(Some(crate::glyphs::pick("─","─","-")))}
}

