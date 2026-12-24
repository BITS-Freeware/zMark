//! HTML entity scanning for the inline phase: numeric and named
//! character references. The name and code point tables live in the
//! generated `entity_table` module (see `tools/gen_entities.py`).

use std::borrow::Cow;

use super::entity_table::{
    ENTITY_COUNT, ENTITY_NAME_ENDS, ENTITY_NAMES, ENTITY_VALUE_ENDS, ENTITY_VALUES,
};

/// The longest entity name, limiting the scan for the semicolon.
const MAX_NAME_LENGTH: usize = 32;

/// The decoded replacement of one character reference: either a named
/// reference's static table slice or one code point from a numeric
/// reference, kept on the stack with no heap allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entity {
    Named(&'static str),
    Numeric(char),
}

impl Entity {
    /// Appends the decoded replacement to `out`.
    #[inline]
    fn push_to(self, out: &mut String) {
        match self {
            Entity::Named(text) => out.push_str(text),
            Entity::Numeric(ch) => out.push(ch),
        }
    }
}

/// Decodes one entity at the start of `src`, which directly follows an
/// `&`. Returns the decoded text and the bytes consumed, including the
/// terminating semicolon. Neither named nor numeric references allocate.
pub(crate) fn scan_entity(src: &str) -> Option<(Entity, usize)> {
    let bytes = src.as_bytes();
    if bytes.first() == Some(&b'#') && bytes.len() >= 3 {
        return scan_numeric_entity(bytes);
    }
    // A named entity: up to 32 characters, then a semicolon. The scan
    // stops at a space, as the reference parser's does.
    let max = bytes.len().min(MAX_NAME_LENGTH);
    for i in 2..max {
        match bytes[i] {
            b';' => {
                return Some((Entity::Named(lookup(&src[..i])?), i + 1));
            }
            b' ' => return None,
            _ => {}
        }
    }
    None
}

/// Decodes a numeric character reference (`&#dd;` or `&#xhh;`).
fn scan_numeric_entity(bytes: &[u8]) -> Option<(Entity, usize)> {
    let mut codepoint: u32 = 0;
    let mut i = 1usize;

    let (num_digits, max_digits) = if bytes.get(1).is_some_and(|b| b.is_ascii_digit()) {
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            codepoint = codepoint
                .saturating_mul(10)
                .saturating_add(u32::from(bytes[i] - b'0'));
            i += 1;
        }
        (i - 1, 7)
    } else if bytes.get(1) == Some(&b'x') || bytes.get(1) == Some(&b'X') {
        i = 2;
        while i < bytes.len() && bytes[i].is_ascii_hexdigit() {
            codepoint = codepoint
                .saturating_mul(16)
                .saturating_add(hex_value(bytes[i]));
            i += 1;
        }
        (i - 2, 6)
    } else {
        return None;
    };
    if (1..=max_digits).contains(&num_digits) && bytes.get(i) == Some(&b';') {
        // Zero, surrogates and out-of-range values become U+FFFD.
        let ch = char::from_u32(codepoint)
            .filter(|&c| c != '\0')
            .unwrap_or(char::REPLACEMENT_CHARACTER);
        return Some((Entity::Numeric(ch), i + 1));
    }
    None
}

/// The value of one ASCII hex digit.
fn hex_value(b: u8) -> u32 {
    match b {
        b'0'..=b'9' => u32::from(b - b'0'),
        _ => u32::from((b | 32) - b'a' + 10),
    }
}

/// Looks up a named entity by its exact name; returns its replacement
/// text. The five that XML has, which most documents use, are matched
/// directly; any other is found by a binary search over the entries
/// whose names begin with its first byte.
fn lookup(name: &str) -> Option<&'static str> {
    match name {
        "amp" => return Some("&"),
        "lt" => return Some("<"),
        "gt" => return Some(">"),
        "quot" => return Some("\""),
        "apos" => return Some("'"),
        _ => {}
    }
    let first = usize::from(*name.as_bytes().first()?);
    let (mut low, mut high) = (usize::from(FIRST[first]), usize::from(FIRST[first + 1]));
    while low < high {
        let mid = low + (high - low) / 2;
        match entry(ENTITY_NAMES, &ENTITY_NAME_ENDS, mid).cmp(name) {
            std::cmp::Ordering::Less => low = mid + 1,
            std::cmp::Ordering::Greater => high = mid,
            std::cmp::Ordering::Equal => {
                return Some(entry(ENTITY_VALUES, &ENTITY_VALUE_ENDS, mid));
            }
        }
    }
    None
}

/// Where the entries whose names begin with each byte start: those
/// beginning with `b` are `FIRST[b]..FIRST[b + 1]`, since the names
/// are sorted bytewise. Worked out when compiling.
static FIRST: [u16; 257] = {
    let names = ENTITY_NAMES.as_bytes();
    let mut counts = [0u16; 257];
    let mut index = 0;
    while index < ENTITY_COUNT {
        let start = if index == 0 {
            0
        } else {
            ENTITY_NAME_ENDS[index - 1] as usize
        };
        counts[names[start] as usize + 1] += 1;
        index += 1;
    }
    let mut byte = 1;
    while byte < 257 {
        counts[byte] += counts[byte - 1];
        byte += 1;
    }
    counts
};

/// Entry `index` of a packed table: the text between the previous
/// entry's end and its own.
fn entry(packed: &'static str, ends: &[u16], index: usize) -> &'static str {
    let start = index
        .checked_sub(1)
        .map_or(0, |before| usize::from(ends[before]));
    &packed[start..usize::from(ends[index])]
}

/// Decodes every entity in `text`, leaving unparseable `&` characters
/// alone; text without an `&` comes back borrowed.
pub(crate) fn unescape_html_f(text: &str) -> Cow<'_, str> {
    let first = crate::scan::find_any(text.as_bytes(), 0, *b"&");
    if first == text.len() {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..first]);
    let mut rest = &text[first..];
    // `rest` starts at an `&` on every pass.
    while !rest.is_empty() {
        match scan_entity(&rest[1..]) {
            Some((replacement, consumed)) => {
                replacement.push_to(&mut out);
                rest = &rest[1 + consumed..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
        let run = crate::scan::find_any(rest.as_bytes(), 0, *b"&");
        out.push_str(&rest[..run]);
        rest = &rest[run..];
    }
    Cow::Owned(out)
}

/// Resolves the backslash escapes and the character references of a
/// destination, a title, a label or an info string in one pass, as the
/// specification reads them (decision 0096): an escaped `&` starts no
/// reference, and a character a reference stands for escapes nothing.
/// `\&amp;` is `&amp;`, and `&#92;*` is `\*`. Text without either comes
/// back borrowed.
pub(crate) fn unescape(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    let mut at = crate::scan::find_any(bytes, 0, *b"&\\");
    if at == bytes.len() {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    // Where the text not yet copied starts.
    let mut run = 0;
    while at < bytes.len() {
        let next = at + 1;
        if bytes[at] == b'\\' {
            if bytes.get(next).is_some_and(u8::is_ascii_punctuation) {
                out.push_str(&text[run..at]);
                // The escaped character starts the next run, and the
                // search goes on after it.
                run = next;
                at = next + 1;
            } else {
                at = next;
            }
        } else if let Some((replacement, consumed)) = scan_entity(&text[next..]) {
            out.push_str(&text[run..at]);
            replacement.push_to(&mut out);
            run = next + consumed;
            at = run;
        } else {
            at = next;
        }
        at = crate::scan::find_any(bytes, at, *b"&\\");
    }
    out.push_str(&text[run..]);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::{
        ENTITY_COUNT, ENTITY_NAME_ENDS, ENTITY_NAMES, ENTITY_VALUE_ENDS, ENTITY_VALUES, entry,
        lookup,
    };

    #[test]
    fn every_entity_is_found_with_its_own_text() {
        for index in 0..ENTITY_COUNT {
            let name = entry(ENTITY_NAMES, &ENTITY_NAME_ENDS, index);
            assert_eq!(
                lookup(name),
                Some(entry(ENTITY_VALUES, &ENTITY_VALUE_ENDS, index)),
                "{name}"
            );
        }
    }

    #[test]
    fn a_name_not_in_the_table_is_not_found() {
        for name in ["", "ampx", "am", "AMp", "lT", "zzzz", "\u{e9}", "0", "~"] {
            assert_eq!(lookup(name), None, "{name}");
        }
    }

    #[test]
    fn numeric_entities_decode_to_scalar_chars() {
        use super::{Entity, scan_entity};
        for (src, expected) in [
            ("#64;rest", Some((Entity::Numeric('@'), 4))),
            ("#0064;", Some((Entity::Numeric('@'), 6))),
            ("#x40;", Some((Entity::Numeric('@'), 5))),
            ("#X1F600;", Some((Entity::Numeric('\u{1F600}'), 8))),
            ("#0;", Some((Entity::Numeric('\u{FFFD}'), 3))),
            ("#xD800;", Some((Entity::Numeric('\u{FFFD}'), 7))),
            ("#9999999;", Some((Entity::Numeric('\u{FFFD}'), 9))),
            ("#12345678;", None),
            ("#x1234567;", None),
            ("#;", None),
            ("#x;", None),
        ] {
            assert_eq!(scan_entity(src), expected, "{src:?}");
        }
    }
}
