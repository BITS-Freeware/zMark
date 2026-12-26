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

/// `PackedRawDef::flags` bit 0: destination indexes chunk-local `def_text_buf`
/// instead of `src`.
pub(crate) const RAW_DEF_DEST_IN_BUF: u8 = 1 << 0;
/// `PackedRawDef::flags` bit 1: optional title is present (`title_start != u32::MAX`).
pub(crate) const RAW_DEF_HAS_TITLE: u8 = 1 << 1;
/// `PackedRawDef::flags` bit 2: title indexes chunk-local `def_text_buf`
/// instead of `src`.
pub(crate) const RAW_DEF_TITLE_IN_BUF: u8 = 1 << 2;
/// `PackedRawDef::flags` bit 3: normalized key indexes chunk-local
/// `def_text_buf` instead of `src`.
pub(crate) const RAW_DEF_KEY_IN_BUF: u8 = 1 << 3;

/// One 28-byte POD CommonMark §4.7 link reference definition occurrence
/// recorded in strict document order WITHOUT deduplication, so speculative
/// chunks can trim invalid prefixes and clear in O(1) with zero per-def
/// allocations or drops before first-wins resolution runs once over the
/// surviving log.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PackedRawDef {
    pub(crate) key_start: u32,
    pub(crate) key_end: u32,
    pub(crate) dest_start: u32,
    pub(crate) dest_end: u32,
    /// `u32::MAX` when no title is present (`(flags & RAW_DEF_HAS_TITLE) == 0`).
    pub(crate) title_start: u32,
    pub(crate) title_end: u32,
    /// Bit 0: dest in chunk `def_text_buf`; bit 1: has title; bit 2: title in
    /// chunk `def_text_buf`; bit 3: key in chunk `def_text_buf`.
    pub(crate) flags: u8,
}

const _: () = assert!(core::mem::size_of::<PackedRawDef>() == 28);
const _: () = assert!(!core::mem::needs_drop::<PackedRawDef>());

impl PackedRawDef {
    /// Resolves the normalized key against `(src, def_text_buf)`.
    #[inline]
    pub(crate) fn key_str<'a>(&self, src: &'a str, def_text_buf: &'a str) -> &'a str {
        if (self.flags & RAW_DEF_KEY_IN_BUF) != 0 {
            &def_text_buf[self.key_start as usize..self.key_end as usize]
        } else {
            &src[self.key_start as usize..self.key_end as usize]
        }
    }
}

/// Whether `label` is already a normalized ASCII link key (non-empty ASCII,
/// no uppercase, no leading/trailing whitespace, no tabs/newlines/control
/// whitespace, and no consecutive spaces), so it can borrow directly from `src`.
#[inline]
fn is_already_normalized_ascii(label: &str) -> bool {
    let bytes = label.as_bytes();
    if bytes.is_empty() || bytes[0] == b' ' || bytes[bytes.len() - 1] == b' ' {
        return false;
    }
    let mut prev_space = false;
    for &b in bytes {
        if b >= 0x80
            || b.is_ascii_uppercase()
            || matches!(b, b'\t' | b'\x0B' | b'\x0C' | b'\n' | b'\r')
        {
            return false;
        }
        if b == b' ' {
            if prev_space {
                return false;
            }
            prev_space = true;
        } else {
            prev_space = false;
        }
    }
    true
}

/// Checked range extraction when `slice` lies within `[src_base, src_end]`.
#[inline]
fn within_src_u32(slice: &str, src_base: usize, src_end: usize) -> Option<(u32, u32)> {
    let p = slice.as_ptr() as usize;
    let end = p + slice.len();
    if p >= src_base && end <= src_end {
        let rel_start = u32::try_from(p - src_base).ok()?;
        let rel_end = u32::try_from(end - src_base).ok()?;
        Some((rel_start, rel_end))
    } else {
        None
    }
}

/// Checked append into a chunk-local `def_text_buf` with `u32` bounds.
#[inline]
pub(crate) fn push_checked_u32(buf: &mut String, s: &str) -> Option<(u32, u32)> {
    push_checked_u32_with_base(buf, s, buf.len())
}

#[inline]
fn push_checked_u32_with_base(buf: &mut String, s: &str, base: usize) -> Option<(u32, u32)> {
    let end = base.checked_add(s.len())?;
    let start_u32 = u32::try_from(base).ok()?;
    let end_u32 = u32::try_from(end).ok()?;
    buf.push_str(s);
    Some((start_u32, end_u32))
}

/// Extracts every leading link reference definition from `text` into the
/// append-only POD occurrence log `out_defs` (preserving duplicates), storing
/// any normalized/decoded/non-source payloads in `def_text_buf`. Returns the
/// number of bytes consumed or `None` on `u32` offset overflow.
pub(crate) fn extract_packed_link_defs(
    text: &str,
    src: &str,
    out_defs: &mut Vec<PackedRawDef>,
    def_text_buf: &mut String,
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

        let mut flags = 0u8;
        let (key_start, key_end) = if is_already_normalized_ascii(scanned.label) {
            if let Some(range) = within_src_u32(scanned.label, src_base, src_end) {
                range
            } else {
                flags |= RAW_DEF_KEY_IN_BUF;
                push_checked_u32(def_text_buf, scanned.label)?
            }
        } else {
            flags |= RAW_DEF_KEY_IN_BUF;
            let mut stack_buf = [0u8; 256];
            let key_str: &str = match normalize_ascii_label(scanned.label, &mut stack_buf) {
                Some(len) => std::str::from_utf8(&stack_buf[..len]).expect("ASCII is valid UTF-8"),
                None => {
                    crate::parser::normalize_label_into(scanned.label, label_buf);
                    label_buf.as_str()
                }
            };
            push_checked_u32(def_text_buf, key_str)?
        };

        let dest_cow = clean_borrowed_or_unescape(scanned.destination, src);
        let (dest_start, dest_end, dest_in_buf) =
            pack_cow_text(dest_cow, src_base, src_end, def_text_buf)?;
        if dest_in_buf {
            flags |= RAW_DEF_DEST_IN_BUF;
        }

        let (title_start, title_end) = match scanned.title {
            Some(raw) => {
                flags |= RAW_DEF_HAS_TITLE;
                let title_cow = clean_title_borrowed(raw, src);
                let (ts, te, title_in_buf) =
                    pack_cow_text(title_cow, src_base, src_end, def_text_buf)?;
                if title_in_buf {
                    flags |= RAW_DEF_TITLE_IN_BUF;
                }
                (ts, te)
            }
            None => (u32::MAX, 0),
        };

        out_defs.push(PackedRawDef {
            key_start,
            key_end,
            dest_start,
            dest_end,
            title_start,
            title_end,
            flags,
        });
        consumed += skip + scanned.consumed;
    }
    Some(consumed)
}

#[inline]
fn pack_cow_text(
    cow: Cow<'_, str>,
    src_base: usize,
    src_end: usize,
    def_text_buf: &mut String,
) -> Option<(u32, u32, bool)> {
    match cow {
        Cow::Borrowed(s) => {
            if let Some((start, end)) = within_src_u32(s, src_base, src_end) {
                Some((start, end, false))
            } else {
                let (start, end) = push_checked_u32(def_text_buf, s)?;
                Some((start, end, true))
            }
        }
        Cow::Owned(s) => {
            let (start, end) = push_checked_u32(def_text_buf, &s)?;
            Some((start, end, true))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        PackedRawDef, RAW_DEF_DEST_IN_BUF, RAW_DEF_HAS_TITLE, RAW_DEF_KEY_IN_BUF,
        RAW_DEF_TITLE_IN_BUF, extract_packed_link_defs, push_checked_u32_with_base,
    };

    #[test]
    fn packed_raw_def_borrows_clean_and_buffers_decoded_or_normalized() {
        let src = "[clean]: /url \"title\"\n[Mixed  Key]: /a&amp;b \"t\\&quot;x\"\n";
        let mut defs = Vec::new();
        let mut buf = String::new();
        let mut label_buf = String::new();
        let consumed = extract_packed_link_defs(src, src, &mut defs, &mut buf, &mut label_buf)
            .expect("fits in u32");
        assert_eq!(consumed, src.len());
        assert_eq!(defs.len(), 2);

        let d0 = defs[0];
        assert_eq!(d0.flags & RAW_DEF_KEY_IN_BUF, 0);
        assert_eq!(d0.flags & RAW_DEF_DEST_IN_BUF, 0);
        assert_ne!(d0.flags & RAW_DEF_HAS_TITLE, 0);
        assert_eq!(d0.flags & RAW_DEF_TITLE_IN_BUF, 0);
        assert_eq!(d0.key_str(src, &buf), "clean");
        assert_eq!(&src[d0.dest_start as usize..d0.dest_end as usize], "/url");
        assert_eq!(
            &src[d0.title_start as usize..d0.title_end as usize],
            "title"
        );

        let d1 = defs[1];
        assert_ne!(d1.flags & RAW_DEF_KEY_IN_BUF, 0);
        assert_ne!(d1.flags & RAW_DEF_DEST_IN_BUF, 0);
        assert_ne!(d1.flags & RAW_DEF_HAS_TITLE, 0);
        assert_ne!(d1.flags & RAW_DEF_TITLE_IN_BUF, 0);
        assert_eq!(d1.key_str(src, &buf), "mixed key");
        assert_eq!(&buf[d1.dest_start as usize..d1.dest_end as usize], "/a&b");
        assert_eq!(
            &buf[d1.title_start as usize..d1.title_end as usize],
            "t&quot;x"
        );
    }

    #[test]
    fn push_checked_u32_detects_overflow_without_mutating_buf() {
        let mut buf = String::from("ok");
        assert!(push_checked_u32_with_base(&mut buf, "abc", u32::MAX as usize - 1).is_none());
        assert!(push_checked_u32_with_base(&mut buf, "a", usize::MAX).is_none());
        assert_eq!(buf, "ok");
        assert_eq!(core::mem::size_of::<PackedRawDef>(), 28);
        assert!(!core::mem::needs_drop::<PackedRawDef>());
    }
}
