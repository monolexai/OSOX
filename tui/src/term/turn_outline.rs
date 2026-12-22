use unicode_segmentation::UnicodeSegmentation;

struct Cell {from:usize,to:usize,col:usize,width:usize,blank:bool}
fn cells(text:&str)->Option<Vec<Cell>> {
    let mut out=Vec::new();let mut at=0;let mut col=0;
    while at<text.len() {
        if text.as_bytes()[at]==0x1b {
            let end=crate::paint::ansi_sequence_end(text,at).filter(|end|*end>at)?;
            let sequence=&text[at..end];
            if !sequence.starts_with("\x1b]")&&!(sequence.starts_with("\x1b[")&&sequence.ends_with('m')) {return None;}
            at=end;continue;
        }
        let end=text[at..].find('\x1b').map_or(text.len(),|offset|at+offset);
        for (offset,grapheme) in text[at..end].grapheme_indices(true) {
            if grapheme.chars().any(char::is_control) {return None;}
            let width=crate::paint::cells(grapheme);
            out.push(Cell {from:at+offset,to:at+offset+grapheme.len(),col,width,
                blank:grapheme.chars().all(char::is_whitespace)});
            col+=width;
        }
        at=end;
    }
    Some(out)
}

fn row(text:&str,width:usize,prefix:usize,horizontal:bool,vertical:bool)->String {
    let Some(cells)=cells(text) else{return text.to_owned();};
    if horizontal&&cells.iter().any(|cell|!cell.blank) {return text.to_owned();}
    let occupied=cells.last().map_or(0,|cell|cell.col+cell.width);
    let horizontal_mark=if crate::glyphs::ascii(){"."}else{"·"};
    let vertical_mark=if crate::glyphs::ascii(){":"}else{"┊"};
    let mut out=String::new();let mut copied=0;
    for cell in &cells {
        out.push_str(&text[copied..cell.from]);
        if horizontal&&cell.blank&&cell.col+cell.width<=width {
            out.push_str(&horizontal_mark.repeat(cell.width));
        }else if vertical&&prefix>0&&cell.col==0&&cell.width==1&&cell.blank {
            out.push_str(vertical_mark);
        }else {out.push_str(&text[cell.from..cell.to]);}
        copied=cell.to;
    }
    out.push_str(&text[copied..]);
    if occupied<width {
        let count=width-occupied;
        if horizontal {out.push_str(&horizontal_mark.repeat(count));}
        else if vertical {
            if occupied==0&&width>1 {out.push_str(vertical_mark);out.push_str(&" ".repeat(width-2));}
            else {out.push_str(&" ".repeat(count.saturating_sub(1)));}
            out.push_str(vertical_mark);
        }
    }
    out
}

pub(super) fn decorate(raw:&[String],selected:&[bool],prefixes:&[usize],body:usize,width:usize)->Option<Vec<String>> {
    let body=body.min(raw.len()).min(selected.len());
    if width==0||!selected[..body].iter().any(|selected|*selected) {return None;}
    let blank:Vec<_>=raw[..body].iter().map(|text|cells(text).is_some_and(|cells|cells.iter().all(|cell|cell.blank))).collect();
    let mut horizontal=vec![false;body];
    for i in 0..body {
        if !selected[i] {continue;}
        if i==0||!selected[i-1] {
            if blank[i] {horizontal[i]=true;}else if i>0&&blank[i-1] {horizontal[i-1]=true;}
        }
        if i+1==body||!selected[i+1] {
            if blank[i] {horizontal[i]=true;}else if i+1<body&&blank[i+1] {horizontal[i+1]=true;}
        }
    }
    let mut display=raw.to_vec();
    for i in 0..body {
        if selected[i]||horizontal[i] {
            display[i]=row(&raw[i],width,prefixes.get(i).copied().unwrap_or(0),horizontal[i],selected[i]);
        }
    }
    Some(display)
}
