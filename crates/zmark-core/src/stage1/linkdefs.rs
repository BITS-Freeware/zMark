//! Zero-`SpannedDef`, zero-`TextMap` link reference definition scanner and
//! normalizer for the one-call HTML block-tape pipeline.
//!
//! Normalizes ASCII labels on a 256-byte stack buffer, reuses key `String`
//! allocations across `Session` calls via `recycled_strings`, and borrows
//! clean destinations and titles directly from `src` (`Cow::Borrowed`) so
//! reference link resolution in `inline/mod.rs` performs zero heap clones.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::node::LinkDef;
use crate::parser::gathered;

use super::scan_leaf::scan_link_def;
use super::tape::take_recycled_string;

/// Extracts every leading CommonMark §4.7 link reference definition from
/// `text`, inserting first-wins entries into `link_defs` (recycling key
/// `String`s from `recycled` and borrowing clean destinations/titles from
/// `src`) and returning the number of bytes consumed.
pub(crate) fn extract_link_defs<'a>(
    text: &str,
    src: &'a str,
    link_defs: &mut HashMap<String, LinkDef<'a>>,
    recycled: &mut Vec<String>,
    label_buf: &mut String,
) -> usize {
    let mut consumed = 0usize;
    let bytes = text.as_bytes();
    loop {
        let mut skip = 0usize;
        while bytes.get(consumed + skip) == Some(&b'\n') {
            skip += 1;
        }
        let rest = &text[consumed + skip..];
        if !rest.starts_with('[') {
            break;
        }
        let Some(scanned) = scan_link_def(rest) else {
            break;
        };
        let mut stack_buf = [0u8; 256];
        let key_str: &str = match normalize_ascii_label(scanned.label, &mut stack_buf) {
            Some(len) => std::str::from_utf8(&stack_buf[..len]).expect("ASCII is valid UTF-8"),
            None => {
                crate::parser::normalize_label_into(scanned.label, label_buf);
                label_buf.as_str()
            }
        };
        if !link_defs.contains_key(key_str) {
            if link_defs.is_empty() {
                link_defs.reserve((text.len() / 48).clamp(32, 256));
            }
            let mut key = take_recycled_string(recycled);
            key.push_str(key_str);
            let destination = clean_borrowed_or_unescape(scanned.destination, src);
            let title = scanned.title.map(|raw| clean_title_borrowed(raw, src));
            let def = LinkDef {
                // One-call HTML never reads `LinkDef::label`.
                label: Cow::Borrowed(""),
                destination,
                title,
            };
            link_defs.insert(key, def);
        }
        consumed += skip + scanned.consumed;
    }
    consumed
}

/// Normalizes an ASCII link label into `out`, collapsing runs of
/// `[' ', '\t', '\x0B', '\x0C', '\n', '\r']` to a single `' '` and
/// lowercasing ASCII letters. Returns `None` if `label` contains any
/// non-ASCII byte or exceeds `out.len()`.
#[inline]
fn normalize_ascii_label(label: &str, out: &mut [u8; 256]) -> Option<usize> {
    let bytes = label.as_bytes();
    if bytes.len() > out.len() {
        return None;
    }
    let mut len = 0usize;
    let mut pending_ws = false;
    for &b in bytes {
        if b >= 0x80 {
            return None;
        }
        if matches!(b, b' ' | b'\t' | b'\x0B' | b'\x0C' | b'\n' | b'\r') {
            pending_ws = true;
            continue;
        }
        if pending_ws && len > 0 {
            out[len] = b' ';
            len += 1;
        }
        pending_ws = false;
        out[len] = b.to_ascii_lowercase();
        len += 1;
    }
    Some(len)
}

#[inline]
fn clean_borrowed_or_unescape<'a>(raw: &str, src: &'a str) -> Cow<'a, str> {
    let bytes = raw.as_bytes();
    if !bytes.contains(&b'\\') && !bytes.contains(&b'&') {
        if let Some(slice) = gathered::within(raw, src) {
            return Cow::Borrowed(slice);
        }
        return Cow::Owned(raw.to_owned());
    }
    gathered::rebase(crate::inline::unescape(raw), src)
}

#[inline]
fn clean_title_borrowed<'a>(raw: &str, src: &'a str) -> Cow<'a, str> {
    let inner = if raw.len() >= 2 {
        &raw[1..raw.len() - 1]
    } else {
        raw
    };
    let bytes = inner.as_bytes();
    if !bytes.contains(&b'\\') && !bytes.contains(&b'&') {
        if let Some(slice) = gathered::within(inner, src) {
            return Cow::Borrowed(slice);
        }
        return Cow::Owned(inner.to_owned());
    }
    gathered::rebase(crate::inline::clean_title(raw), src)
}

/// Decoded text payload for one logged link reference definition.
///
/// Stores either a zero-copy byte range inside the original document `src`
/// or an owned decoded string (for entities, backslash escapes, multiline
/// reconstruction, NUL replacement, or split tabs), keeping the occurrence
/// log `'static + Send + Sync`.
#[derive(Clone, Debug)]
pub(crate) enum RawDefText {
    Src(u32, u32),
    Owned(String),
}

/// One CommonMark §4.7 link reference definition occurrence recorded in
/// strict document order WITHOUT deduplication, so speculative chunks can
/// trim invalid prefixes before first-wins resolution runs once over the
/// surviving log.
#[derive(Clone, Debug)]
pub(crate) struct RawLinkDef {
    pub(crate) key: String,
    pub(crate) dest: RawDefText,
    pub(crate) title: Option<RawDefText>,
}

/// Extracts every leading link reference definition from `text` into the
/// append-only occurrence log `out_defs` (preserving duplicates), returning
/// the number of bytes consumed or `None` on `u32` offset overflow.
pub(crate) fn extract_raw_link_defs(
    text: &str,
    src: &str,
    out_defs: &mut Vec<RawLinkDef>,
    recycled: &mut Vec<String>,
    label_buf: &mut String,
) -> Option<usize> {
    let mut consumed = 0usize;
    let bytes = text.as_bytes();
    let src_base = src.as_ptr() as usize;
    let src_end = src_base + src.len();
    loop {
        let mut skip = 0usize;
        while bytes.get(consumed + skip) == Some(&b'\n') {
            skip += 1;
        }
        let rest = &text[consumed + skip..];
        if !rest.starts_with('[') {
            break;
        }
        let Some(scanned) = scan_link_def(rest) else {
            break;
        };
        let mut stack_buf = [0u8; 256];
        let key_str: &str = match normalize_ascii_label(scanned.label, &mut stack_buf) {
            Some(len) => std::str::from_utf8(&stack_buf[..len]).expect("ASCII is valid UTF-8"),
            None => {
                crate::parser::normalize_label_into(scanned.label, label_buf);
                label_buf.as_str()
            }
        };
        let mut key = take_recycled_string(recycled);
        key.push_str(key_str);

        let dest_cow = clean_borrowed_or_unescape(scanned.destination, src);
        let dest = cow_to_raw_def_text(dest_cow, src_base, src_end)?;
        let title = match scanned.title {
            Some(raw) => {
                let title_cow = clean_title_borrowed(raw, src);
                Some(cow_to_raw_def_text(title_cow, src_base, src_end)?)
            }
            None => None,
        };
        out_defs.push(RawLinkDef { key, dest, title });
        consumed += skip + scanned.consumed;
    }
    Some(consumed)
}

#[inline]
fn cow_to_raw_def_text(cow: Cow<'_, str>, src_base: usize, src_end: usize) -> Option<RawDefText> {
    match cow {
        Cow::Borrowed(s) => {
            let p = s.as_ptr() as usize;
            let end = p + s.len();
            if p >= src_base && end <= src_end {
                let rel_start = u32::try_from(p - src_base).ok()?;
                let rel_end = u32::try_from(end - src_base).ok()?;
                Some(RawDefText::Src(rel_start, rel_end))
            } else {
                Some(RawDefText::Owned(s.to_owned()))
            }
        }
        Cow::Owned(s) => Some(RawDefText::Owned(s)),
    }
}
