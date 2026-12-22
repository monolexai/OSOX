use icu_properties::{
    props::{DefaultIgnorableCodePoint, EastAsianWidth, GeneralCategory},
    CodePointMapData, CodePointSetData,
};

fn category(ch: char) -> GeneralCategory {
    CodePointMapData::<GeneralCategory>::new().get(ch)
}

fn mark(ch: char) -> bool {
    matches!(
        category(ch),
        GeneralCategory::NonspacingMark
            | GeneralCategory::SpacingMark
            | GeneralCategory::EnclosingMark
    )
}

fn spacing_mark(ch: char) -> bool {
    (category(ch) == GeneralCategory::SpacingMark
        && !matches!(ch, '\u{1734}' | '\u{302e}' | '\u{302f}'))
        || matches!(ch, '\u{065f}' | '\u{0f7f}' | '\u{102b}' | '\u{102c}' | '\u{1031}' | '\u{1033}'..='\u{1035}' | '\u{1038}' | '\u{103a}'..='\u{103e}')
}

fn nonprinting(ch: char) -> bool {
    CodePointSetData::new::<DefaultIgnorableCodePoint>().contains(ch)
        || mark(ch)
        || matches!(
            category(ch),
            GeneralCategory::Control | GeneralCategory::Format | GeneralCategory::Surrogate
        )
}

fn east_asian(ch: char) -> usize {
    if matches!(
        CodePointMapData::<EastAsianWidth>::new().get(ch),
        EastAsianWidth::Wide | EastAsianWidth::Fullwidth
    ) {
        2
    } else {
        1
    }
}

pub fn width(segment: &str) -> usize {
    if segment == "\t" {
        return 3;
    }
    if segment.bytes().all(|byte| (0x20..=0x7e).contains(&byte)) {
        return segment.len();
    }
    if segment.chars().all(spacing_mark) {
        return segment.chars().count();
    }
    if segment.chars().all(nonprinting) {
        return 0;
    }
    let cp = segment.chars().next().map(u32::from).unwrap_or(0);
    let possible_emoji = (0x1f000..=0x1fbff).contains(&cp)
        || (0x2300..=0x23ff).contains(&cp)
        || (0x2600..=0x27bf).contains(&cp)
        || (0x2b50..=0x2b55).contains(&cp)
        || segment.contains('\u{fe0f}')
        || segment.encode_utf16().count() > 2;
    if possible_emoji && emojis::get(segment).is_some_and(|emoji| emoji.as_str() == segment) {
        return 2;
    }
    let mut base = segment.chars().skip_while(|ch| nonprinting(*ch));
    let Some(first) = base.next() else { return 0 };
    if ('\u{1f1e6}'..='\u{1f1ff}').contains(&first) {
        return 2;
    }
    let mut width = east_asian(first);
    let mut follows_mark = false;
    for ch in base {
        if spacing_mark(ch) {
            width += 1;
            follows_mark = false;
        } else if mark(ch) {
            follows_mark = true;
        } else if !nonprinting(ch) {
            if follows_mark || ('\u{ff00}'..='\u{ffef}').contains(&ch) {
                width += east_asian(ch);
            } else if matches!(ch, '\u{0e33}' | '\u{0eb3}') {
                width += 1;
            }
            follows_mark = false;
        }
    }
    width
}

