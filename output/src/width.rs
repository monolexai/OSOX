use unicode_segmentation::UnicodeSegmentation;

pub(crate) fn display_width(text: &str) -> usize {
    text.graphemes(true).fold(0, |column, segment| {
        column + if segment == "\t" { 4 - column % 4 } else { super::unicode::width(segment) }
    })
}

pub(crate) fn char_width(ch: char) -> usize {
    let mut buffer = [0; 4];
    display_width(ch.encode_utf8(&mut buffer))
}

pub(crate) fn usable_content_width(total: usize, reserved: usize) -> Option<usize> {
    total.checked_sub(reserved).filter(|width| *width > 0)
}

pub(crate) fn usable_content_width_u16(total: u16, reserved: u16) -> Option<usize> {
    usable_content_width(total.into(), reserved.into())
}
