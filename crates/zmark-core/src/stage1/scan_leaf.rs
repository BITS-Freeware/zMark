//! Line cursor and CommonMark/GFM block-start/end scanners for the
//! arena-free Stage-2 block tape parser.
//!
//! Mirrors `parser/cursor.rs` and `parser/leaf.rs` byte for byte, using
//! zero-allocation `LineCursor` and reusing `crate::inline::{scan_html_tag,
//! scan_link_label, scan_link_url, scan_link_title}` and
//! `zmark_simd::find_table_cell_end`.

use crate::inline::{scan_html_tag, scan_link_label, scan_link_title, scan_link_url};

/// Block-level HTML tag names that start an HTML block of kind 6.
const BLOCK_TAGS: [&str; 62] = [
    "address",
    "article",
    "aside",
    "base",
    "basefont",
    "blockquote",
    "body",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frame",
    "frameset",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hr",
    "html",
    "iframe",
    "legend",
    "li",
    "link",
    "main",
    "menu",
    "menuitem",
    "nav",
    "noframes",
    "ol",
    "optgroup",
    "option",
    "p",
    "param",
    "search",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "track",
    "ul",
];

/// Compact tab-aware cursor over one line (without line ending).
#[derive(Clone, Copy, Debug)]
pub(crate) struct LineCursor<'t> {
    line: &'t [u8],
    pos: usize,
    col: usize,
    partial_tab: usize,
    /// Cached `(start, nonspace_pos, nonspace_col)` so repeated container
    /// indentation queries stay O(1) per line.
    ns_start: usize,
    ns_pos: usize,
    ns_col: usize,
}

impl<'t> LineCursor<'t> {
    #[inline(always)]
    pub(crate) fn new(line: &'t [u8]) -> Self {
        LineCursor {
            line,
            pos: 0,
            col: 0,
            partial_tab: 0,
            ns_start: usize::MAX,
            ns_pos: 0,
            ns_col: 0,
        }
    }

    #[inline(always)]
    pub(crate) fn line(&self) -> &'t [u8] {
        self.line
    }

    #[inline(always)]
    pub(crate) fn pos(&self) -> usize {
        self.pos
    }

    #[inline(always)]
    pub(crate) fn col(&self) -> usize {
        self.col
    }

    #[inline(always)]
    pub(crate) fn rest_is_slice(&self) -> bool {
        self.partial_tab == 0
    }

    #[inline(always)]
    pub(crate) fn rest_len(&self) -> usize {
        self.line.len() - self.pos
    }

    #[inline(always)]
    pub(crate) fn at_end(&self) -> bool {
        self.pos >= self.line.len()
    }

    #[inline(always)]
    pub(crate) fn peek(&self) -> Option<u8> {
        self.line.get(self.pos).copied()
    }

    #[inline(always)]
    pub(crate) fn bump(&mut self) {
        let Some(&byte) = self.line.get(self.pos) else {
            return;
        };
        if byte == b'\t' {
            self.col = self.col.saturating_add(4 - (self.col & 3));
        } else {
            self.col = self.col.saturating_add(usize::from(byte & 0xC0 != 0x80));
        }
        self.pos += 1;
        self.partial_tab = 0;
    }

    #[inline]
    pub(crate) fn bump_n(&mut self, n: usize) {
        for _ in 0..n.min(self.rest_len()) {
            self.bump();
        }
        while self.line.get(self.pos).is_some_and(|&b| b & 0xC0 == 0x80) {
            self.pos += 1;
        }
    }

    #[inline(always)]
    pub(crate) fn bump_all(&mut self) {
        self.pos = self.line.len();
        self.partial_tab = 0;
    }

    #[inline(always)]
    pub(crate) fn set_pos_col(&mut self, pos: usize, col: usize) {
        self.pos = pos;
        self.col = col;
        self.partial_tab = 0;
    }

    #[inline(always)]
    pub(crate) fn find_nonspace(&mut self) -> (usize, usize) {
        if self.ns_start <= self.pos && self.pos < self.ns_pos {
            return (self.ns_pos, self.ns_col);
        }
        let mut pos = self.pos;
        let mut col = self.col;
        while let Some(&b) = self.line.get(pos) {
            if b == b' ' {
                col = col.saturating_add(1);
            } else if b == b'\t' {
                col = col.saturating_add(4 - (col & 3));
            } else {
                break;
            }
            pos += 1;
        }
        if pos > self.pos {
            self.ns_start = self.pos;
            self.ns_pos = pos;
            self.ns_col = col;
        }
        (pos, col)
    }

    #[inline(always)]
    pub(crate) fn blank_from_here(&mut self) -> bool {
        let (pos, _) = self.find_nonspace();
        pos >= self.line.len()
    }

    #[inline(always)]
    pub(crate) fn skip_to_content(&mut self) {
        let (pos, col) = self.find_nonspace();
        self.pos = pos;
        self.col = col;
        self.partial_tab = 0;
    }

    #[inline]
    pub(crate) fn advance_cols(&mut self, n: usize) -> bool {
        let mut left = n;
        while left > 0 {
            let Some(&b) = self.line.get(self.pos) else {
                return false;
            };
            if b == b' ' {
                self.pos += 1;
                self.col = self.col.saturating_add(1);
                left -= 1;
                self.partial_tab = 0;
            } else if b == b'\t' {
                let chars_to_tab = 4 - (self.col & 3);
                if chars_to_tab > left {
                    self.col = self.col.saturating_add(left);
                    self.partial_tab = chars_to_tab - left;
                    return true;
                }
                self.col = self.col.saturating_add(chars_to_tab);
                self.pos += 1;
                left -= chars_to_tab;
                self.partial_tab = 0;
            } else {
                self.pos += 1;
                self.col = self.col.saturating_add(1);
                left -= 1;
                self.partial_tab = 0;
                while self.line.get(self.pos).is_some_and(|&b| b & 0xC0 == 0x80) {
                    self.pos += 1;
                }
            }
        }
        true
    }

    #[inline]
    pub(crate) fn skip_up_to_cols(&mut self, n: usize) {
        let mut left = n;
        while left > 0 {
            match self.peek() {
                Some(b' ') => {
                    self.bump();
                    left -= 1;
                }
                Some(b'\t') => {
                    let cols = (4 - self.col % 4).min(left);
                    self.advance_cols(cols);
                    left -= cols;
                }
                _ => break,
            }
        }
    }

    /// Appends the cursor's remaining bytes (expanding any partial tab into
    /// spaces) directly into `out`, with checked `u32` bounds, returning
    /// `(start, end)` in `out`.
    #[inline]
    pub(crate) fn push_rest_into(&self, out: &mut String) -> Option<(u32, u32)> {
        let start = out.len();
        let start_u32 = u32::try_from(start).ok()?;
        if self.partial_tab > 0 {
            let tail = &self.line[self.pos + 1..];
            let end = start
                .checked_add(self.partial_tab)?
                .checked_add(tail.len())?;
            u32::try_from(end).ok()?;
            for _ in 0..self.partial_tab {
                out.push(' ');
            }
            match std::str::from_utf8(tail) {
                Ok(s) => out.push_str(s),
                Err(_) => out.push_str(&String::from_utf8_lossy(tail)),
            }
        } else {
            let tail = &self.line[self.pos..];
            let end = start.checked_add(tail.len())?;
            u32::try_from(end).ok()?;
            match std::str::from_utf8(tail) {
                Ok(s) => out.push_str(s),
                Err(_) => out.push_str(&String::from_utf8_lossy(tail)),
            }
        }
        let actual_end = u32::try_from(out.len()).ok()?;
        Some((start_u32, actual_end))
    }
}

/// A list marker found at the start of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ListMarker {
    pub(crate) ordered: bool,
    pub(crate) char: u8,
    pub(crate) width: usize,
    pub(crate) start: u64,
}

/// A fenced code block start found at the start of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FenceStart {
    pub(crate) ch: u8,
    pub(crate) len: usize,
}

/// Whether `first` can start any built-in CommonMark block construct.
#[inline(always)]
pub(crate) const fn may_start_block(first: u8) -> bool {
    matches!(
        first,
        b'>' | b'#' | b'`' | b'~' | b'<' | b'=' | b'-' | b'*' | b'_' | b'+' | b'0'..=b'9'
    )
}

/// Thematic break check with quadratic-defense `dead` range.
#[inline]
pub(crate) fn thematic_break(line: &[u8], start: usize, dead: &mut (usize, usize)) -> bool {
    let Some(&first) = line.get(start) else {
        return false;
    };
    if !matches!(first, b'-' | b'*' | b'_') {
        return false;
    }
    let (dead_start, dead_stop) = *dead;
    if dead_start <= start && start < dead_stop {
        return false;
    }
    let mut count = 0usize;
    let mut pos = start;
    while let Some(&b) = line.get(pos) {
        if b == first {
            count += 1;
            pos += 1;
        } else if b == b' ' || b == b'\t' {
            pos += 1;
        } else {
            *dead = (start, pos);
            return false;
        }
    }
    if count >= 3 {
        true
    } else {
        *dead = (start, pos);
        false
    }
}

/// Setext heading underline check (`=` -> 1, `-` -> 2).
#[inline]
pub(crate) fn setext_underline(line: &[u8], start: usize) -> Option<u8> {
    let first = *line.get(start)?;
    if first != b'=' && first != b'-' {
        return None;
    }
    let mut pos = start;
    while line.get(pos) == Some(&first) {
        pos += 1;
    }
    while matches!(line.get(pos), Some(b' ') | Some(b'\t')) {
        pos += 1;
    }
    if pos >= line.len() {
        Some(if first == b'=' { 1 } else { 2 })
    } else {
        None
    }
}

/// ATX heading scanner returning `(level, content_pos, content_len)`.
#[inline]
pub(crate) fn atx_heading(line: &[u8], start: usize) -> Option<(u8, usize, usize)> {
    let mut pos = start;
    let mut level = 0usize;
    while line.get(pos) == Some(&b'#') {
        level += 1;
        pos += 1;
    }
    if level == 0 || level > 6 {
        return None;
    }
    match line.get(pos) {
        None | Some(b' ') | Some(b'\t') => {
            while matches!(line.get(pos), Some(b' ') | Some(b'\t')) {
                pos += 1;
            }
        }
        Some(_) => return None,
    }
    let mut content: &[u8] = &line[pos..];
    let mut end = content.len();
    while end > 0 && (content[end - 1] == b' ' || content[end - 1] == b'\t') {
        end -= 1;
    }
    let mut hash_end = end;
    while hash_end > 0 && content[hash_end - 1] == b'#' {
        hash_end -= 1;
    }
    if hash_end == 0 || matches!(content[hash_end - 1], b' ' | b'\t') {
        content = &content[..hash_end];
    }
    let mut len = content.len();
    while len > 0 && matches!(content[len - 1], b' ' | b'\t' | b'\x0B' | b'\x0C') {
        len -= 1;
    }
    Some((level as u8, pos, len))
}

/// Fenced code block start scanner.
#[inline]
pub(crate) fn fence_start(line: &[u8], start: usize) -> Option<FenceStart> {
    let first = *line.get(start)?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let mut pos = start;
    while line.get(pos) == Some(&first) {
        pos += 1;
    }
    let len = pos - start;
    if len < 3 {
        return None;
    }
    let info_bytes = &line[pos..];
    if first == b'`' && info_bytes.contains(&b'`') {
        return None;
    }
    Some(FenceStart { ch: first, len })
}

/// Fenced code block closer check.
#[inline]
pub(crate) fn fence_close(cursor: &mut LineCursor<'_>, ch: u8, len: usize) -> bool {
    let (pos, col) = cursor.find_nonspace();
    if col - cursor.col() > 3 {
        return false;
    }
    let line = cursor.line();
    let mut p = pos;
    let mut run = 0usize;
    while line.get(p) == Some(&ch) {
        run += 1;
        p += 1;
    }
    if run < len {
        return false;
    }
    while matches!(line.get(p), Some(b' ') | Some(b'\t')) {
        p += 1;
    }
    p >= line.len()
}

#[inline(always)]
fn is_html_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\x0B' | b'\x0C' | b'\r' | b'\n')
}

#[inline(always)]
fn starts_with_ignore_case(bytes: &[u8], prefix: &[u8]) -> bool {
    bytes.len() >= prefix.len() && bytes[..prefix.len()].eq_ignore_ascii_case(prefix)
}

#[inline]
fn contains_substring(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// HTML block start scanner returning `Some(kind)` (`1..=7`).
#[inline(always)]
pub(crate) fn html_block_start(line: &[u8], start: usize, allow_kind7: bool) -> Option<u8> {
    if line.get(start) != Some(&b'<') {
        return None;
    }
    html_block_start_slow(&line[start..], allow_kind7)
}

#[inline(never)]
fn html_block_start_slow(rest: &[u8], allow_kind7: bool) -> Option<u8> {
    for tag in ["<pre", "<script", "<style", "<textarea"] {
        if starts_with_ignore_case(rest, tag.as_bytes()) {
            let after = tag.len();
            match rest.get(after) {
                None | Some(b'>') => return Some(1),
                Some(&b) if is_html_space(b) => return Some(1),
                Some(_) => {}
            }
        }
    }
    if rest.starts_with(b"<!--") {
        return Some(2);
    }
    if rest.starts_with(b"<?") {
        return Some(3);
    }
    if rest.starts_with(b"<![CDATA[") {
        return Some(5);
    }
    if rest.starts_with(b"<!") && rest.get(2).is_some_and(u8::is_ascii_alphabetic) {
        return Some(4);
    }
    if block_tag_at(&rest[1..]) || (rest.starts_with(b"</") && block_tag_at(&rest[2..])) {
        return Some(6);
    }
    if !allow_kind7 {
        return None;
    }
    if let Some(tag_len) = scan_html_tag(rest, 1) {
        if rest[1 + tag_len..]
            .iter()
            .all(|&b| matches!(b, b' ' | b'\t' | b'\x0C' | b'\n'))
        {
            return Some(7);
        }
    }
    None
}

fn block_tag_at(rest: &[u8]) -> bool {
    let mut name_end = 0usize;
    while name_end < rest.len() && rest[name_end].is_ascii_alphanumeric() {
        name_end += 1;
    }
    if name_end == 0 {
        return false;
    }
    let name = &rest[..name_end];
    if !BLOCK_TAGS
        .iter()
        .any(|tag| tag.as_bytes().eq_ignore_ascii_case(name))
    {
        return false;
    }
    match rest.get(name_end) {
        None | Some(b'>') => true,
        Some(&b) if is_html_space(b) => true,
        Some(b'/') if rest.get(name_end + 1) == Some(&b'>') => true,
        Some(_) => false,
    }
}

/// HTML block end condition for kinds 1..=5, including ALL FOUR kind-1
/// closing tags (`</pre>`, `</script>`, `</style>`, `</textarea>`).
#[inline(never)]
pub(crate) fn html_block_end(kind: u8, line: &[u8]) -> bool {
    match kind {
        1 => line.windows(2).enumerate().any(|(at, pair)| {
            pair == b"</"
                && ["</pre>", "</script>", "</style>", "</textarea>"]
                    .iter()
                    .any(|tag| starts_with_ignore_case(&line[at..], tag.as_bytes()))
        }),
        2 => contains_substring(line, b"-->"),
        3 => contains_substring(line, b"?>"),
        4 => line.contains(&b'>'),
        5 => contains_substring(line, b"]]>"),
        _ => false,
    }
}

/// List marker scanner.
#[inline]
pub(crate) fn list_marker(line: &[u8], pos: usize) -> Option<ListMarker> {
    let first = *line.get(pos)?;
    if matches!(first, b'-' | b'+' | b'*') {
        return Some(ListMarker {
            ordered: false,
            char: first,
            width: 1,
            start: 0,
        });
    }
    if !first.is_ascii_digit() {
        return None;
    }
    let mut digits = 0usize;
    let mut value: u64 = 0;
    while line.get(pos + digits).is_some_and(u8::is_ascii_digit) {
        value = value * 10 + u64::from(line[pos + digits] - b'0');
        digits += 1;
        if digits > 9 {
            return None;
        }
    }
    let delimiter = *line.get(pos + digits)?;
    if delimiter != b'.' && delimiter != b')' {
        return None;
    }
    Some(ListMarker {
        ordered: true,
        char: delimiter,
        width: digits + 1,
        start: value,
    })
}

/// Whether `line[pos + width]` is CommonMark marker whitespace or EOL.
#[inline]
pub(crate) fn marker_followed_by_space(line: &[u8], pos: usize, width: usize) -> bool {
    match line.get(pos + width) {
        None => true,
        Some(b' ' | b'\t' | b'\x0B' | b'\x0C' | b'\r') => true,
        Some(_) => false,
    }
}

/// One link reference definition scanned by [`scan_link_def`].
pub(crate) struct ScannedDef<'t> {
    pub(crate) label: &'t str,
    pub(crate) destination: &'t str,
    pub(crate) title: Option<&'t str>,
    pub(crate) consumed: usize,
}

/// Scans one CommonMark §4.7 link reference definition at the start of `text`.
#[inline]
pub(crate) fn scan_link_def(text: &str) -> Option<ScannedDef<'_>> {
    let bytes = text.as_bytes();
    let (label, mut i) = scan_link_label(text, 0)?;
    if label.is_empty() || bytes.get(i) != Some(&b':') {
        return None;
    }
    i += 1;
    while matches!(bytes.get(i), Some(b' ') | Some(b'\t')) {
        i += 1;
    }
    if bytes.get(i) == Some(&b'\n') {
        i += 1;
    }
    let (dest_len, dest_start, inner_len) = scan_link_url(bytes, i)?;
    if dest_len == 0 {
        return None;
    }
    let destination = &text[dest_start..dest_start + inner_len];
    i += dest_len;

    let mut j = i;
    while matches!(bytes.get(j), Some(b' ') | Some(b'\t')) {
        j += 1;
    }
    let mut advanced = j > i;
    if bytes.get(j) == Some(&b'\n') {
        j += 1;
        advanced = true;
    }
    let mut title: Option<&str> = None;
    if advanced {
        match scan_link_title(bytes, j) {
            Some(len) => {
                title = Some(&text[j..j + len]);
                j += len;
            }
            None => j = i,
        }
    }
    let end_ok = |mut k: usize| -> Option<usize> {
        while matches!(bytes.get(k), Some(b' ') | Some(b'\t')) {
            k += 1;
        }
        match bytes.get(k) {
            None => Some(k),
            Some(b'\n') => Some(k + 1),
            Some(_) => None,
        }
    };
    if let Some(consumed) = end_ok(j) {
        return Some(ScannedDef {
            label,
            destination,
            title,
            consumed,
        });
    }
    if title.is_some() {
        if let Some(consumed) = end_ok(i) {
            return Some(ScannedDef {
                label,
                destination,
                title: None,
                consumed,
            });
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Single-pass borrow-free SWAR + SIMD GFM table row scanner
// ---------------------------------------------------------------------------

#[cfg(feature = "native-gfm")]
const SWAR_LO: u64 = 0x0101_0101_0101_0101;
#[cfg(feature = "native-gfm")]
const SWAR_HI: u64 = 0x8080_8080_8080_8080;

#[cfg(feature = "native-gfm")]
#[inline(always)]
fn eq_exact(word: u64, byte: u8) -> u64 {
    let x = word ^ (SWAR_LO * u64::from(byte));
    !(((x & !SWAR_HI).wrapping_add(!SWAR_HI)) | x | !SWAR_HI)
}

#[cfg(feature = "native-gfm")]
#[inline(always)]
fn is_scanner_space_byte(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\x0b' | b'\x0c')
}

#[cfg(feature = "native-gfm")]
#[inline(always)]
fn scan_pipe_and_space(input: &[u8], offset: usize) -> usize {
    if input.get(offset) != Some(&b'|') {
        return 0;
    }
    let mut end = offset + 1;
    while input.get(end).is_some_and(|&b| is_scanner_space_byte(b)) {
        end += 1;
    }
    end - offset
}

#[cfg(feature = "native-gfm")]
#[inline(always)]
fn push_trimmed_scanned_cell(
    input: &[u8],
    cell_start: usize,
    cell_end: usize,
    escaped: bool,
    out: &mut Vec<super::tape::ScannedCell>,
) {
    let mut lead = cell_start;
    while lead < cell_end && matches!(input[lead], b' ' | b'\t') {
        lead += 1;
    }
    let mut end = cell_end;
    while end > lead && matches!(input[end - 1], b' ' | b'\t') {
        end -= 1;
    }
    out.push(super::tape::ScannedCell {
        start: lead,
        end,
        escaped,
    });
}

/// Scans a GFM table row out of `input` (whose lines have `\r` stripped)
/// into `out`, returning `Some(paragraph_offset)` where the last row-shaped
/// line starts, or `None` when `input` does not end with a valid row.
///
/// Single-pass borrow-free 8-byte SWAR loop extracting multiple narrow cells
/// per `u64` word and handing wide cells (`>= 16 B`) to
/// `zmark_simd::find_table_cell_end` when `simd` is enabled (and ready for
/// `zmark_simd::table_pipe_masks` once merged). Handles terminal `\n`
/// without double-counting the final cell.
#[cfg(feature = "native-gfm")]
#[inline(never)]
pub(crate) fn scan_table_row_into(
    input: &[u8],
    out: &mut Vec<super::tape::ScannedCell>,
) -> Option<usize> {
    out.clear();
    let len = input.len();
    let mut at = scan_pipe_and_space(input, 0);
    let mut cell_start = at;
    let mut paragraph_offset = 0usize;
    let mut prev_bs: u64 = 0;
    let mut escaped = false;

    loop {
        if at + 8 <= len {
            let word = u64::from_le_bytes(input[at..at + 8].try_into().expect("8 bytes"));
            let pipes = eq_exact(word, b'|');
            let bs = eq_exact(word, b'\\');
            let nls = eq_exact(word, b'\n');
            let escaped_pipes = ((bs << 8) | prev_bs) & pipes;
            let mut stops = (pipes & !escaped_pipes) | nls;

            if stops == 0 {
                escaped |= escaped_pipes != 0;
                prev_bs = bs >> 56;
                at += 8;
                #[cfg(feature = "simd")]
                if zmark_simd::VECTORS && at - cell_start >= 16 {
                    let resume = if prev_bs != 0 { at - 1 } else { at };
                    if len - resume >= 16 {
                        let (end, escaped_tail) = zmark_simd::find_table_cell_end(input, resume);
                        escaped |= escaped_tail;
                        at = end;
                        prev_bs = 0;
                        if at == len {
                            push_trimmed_scanned_cell(input, cell_start, at, escaped, out);
                            break;
                        }
                        if input[at] == b'|' {
                            push_trimmed_scanned_cell(input, cell_start, at, escaped, out);
                            at += scan_pipe_and_space(input, at);
                            cell_start = at;
                            escaped = false;
                            if at == len {
                                break;
                            }
                            continue;
                        }
                        // input[at] == b'\n'
                        if at > cell_start {
                            push_trimmed_scanned_cell(input, cell_start, at, escaped, out);
                        }
                        at += 1;
                        if at == len {
                            break;
                        }
                        paragraph_offset = at;
                        out.clear();
                        at += scan_pipe_and_space(input, at);
                        cell_start = at;
                        escaped = false;
                        continue;
                    }
                }
                continue;
            }

            let word_end = at + 8;
            let mut word_pos = at;
            while stops != 0 {
                let lane = (stops.trailing_zeros() / 8) as usize;
                let stop_pos = at + lane;
                let from_lane = word_pos - at;
                let mask_hi = if lane == 0 {
                    0
                } else {
                    u64::MAX >> (64 - lane * 8)
                };
                let mask_lo = if from_lane == 0 {
                    u64::MAX
                } else {
                    u64::MAX << (from_lane * 8)
                };
                escaped |= (escaped_pipes & mask_hi & mask_lo) != 0;

                if input[stop_pos] == b'|' {
                    push_trimmed_scanned_cell(input, cell_start, stop_pos, escaped, out);
                    let mut next = stop_pos + 1;
                    while next < len && is_scanner_space_byte(input[next]) {
                        next += 1;
                    }
                    cell_start = next;
                    escaped = false;
                    if next >= word_end {
                        at = next;
                        prev_bs = 0;
                        break;
                    }
                    word_pos = next;
                    let keep_shift = (next - at) * 8;
                    stops &= u64::MAX << keep_shift;
                    if stops == 0 {
                        escaped = (escaped_pipes & (u64::MAX << keep_shift)) != 0;
                        prev_bs = bs >> 56;
                        at = word_end;
                        break;
                    }
                } else {
                    // input[stop_pos] == b'\n'
                    if stop_pos > cell_start {
                        push_trimmed_scanned_cell(input, cell_start, stop_pos, escaped, out);
                    }
                    let next = stop_pos + 1;
                    if next == len {
                        at = len;
                        cell_start = len;
                        break;
                    }
                    paragraph_offset = next;
                    out.clear();
                    at = next + scan_pipe_and_space(input, next);
                    cell_start = at;
                    prev_bs = 0;
                    escaped = false;
                    break;
                }
            }
            if at == len {
                if at > cell_start {
                    push_trimmed_scanned_cell(input, cell_start, at, escaped, out);
                }
                break;
            }
            continue;
        }

        // Scalar tail (< 8 bytes remaining).
        let mut prev_was_bs = prev_bs != 0;
        while at < len {
            let byte = input[at];
            if byte == b'\n' {
                if at > cell_start {
                    push_trimmed_scanned_cell(input, cell_start, at, escaped, out);
                }
                at += 1;
                if at == len {
                    cell_start = len;
                    break;
                }
                paragraph_offset = at;
                out.clear();
                at += scan_pipe_and_space(input, at);
                cell_start = at;
                prev_was_bs = false;
                escaped = false;
                continue;
            }
            if byte == b'|' {
                if prev_was_bs {
                    escaped = true;
                    prev_was_bs = false;
                    at += 1;
                    continue;
                }
                push_trimmed_scanned_cell(input, cell_start, at, escaped, out);
                at += scan_pipe_and_space(input, at);
                cell_start = at;
                prev_was_bs = false;
                escaped = false;
                continue;
            }
            prev_was_bs = byte == b'\\';
            at += 1;
        }
        if at == len && at > cell_start {
            push_trimmed_scanned_cell(input, cell_start, at, escaped, out);
        }
        break;
    }

    if out.is_empty() {
        return None;
    }
    Some(paragraph_offset)
}

/// Scans a single unterminated GFM table body row (no `\n` or `\r`) in one
/// pass, using `zmark_simd::table_pipe_masks` (`[u64; 16]` = 1 KiB block
/// masks) when `simd` is enabled and `line.len() <= 1024`, or borrow-free
/// 8-byte SWAR otherwise, invoking `emit_cell(lead, end, escaped)` for each
/// trimmed cell.
#[cfg(feature = "native-gfm")]
#[inline]
pub(crate) fn for_each_table_row_cell(
    line: &[u8],
    mut emit_cell: impl FnMut(usize, usize, bool) -> bool,
) -> Option<usize> {
    let len = line.len();
    if len == 0 {
        return None;
    }

    #[cfg(feature = "simd")]
    if zmark_simd::VECTORS && len <= 1024 {
        let mut masks = [0u64; 16];
        let mut has_escaped = false;
        let blocks = zmark_simd::table_pipe_masks(line, &mut masks, &mut has_escaped);
        let mut cell_start = 0usize;
        if (masks[0] & 1) != 0 {
            masks[0] &= !1;
            cell_start = 1;
            while cell_start < len && is_scanner_space_byte(line[cell_start]) {
                cell_start += 1;
            }
        }
        let mut found = 0usize;
        for (b, &raw_mask) in masks.iter().take(blocks).enumerate() {
            let mut m = raw_mask;
            let base = b << 6;
            while m != 0 {
                let pipe_pos = base + m.trailing_zeros() as usize;
                m &= m - 1;
                let mut lead = cell_start;
                while lead < pipe_pos && matches!(line[lead], b' ' | b'\t') {
                    lead += 1;
                }
                let mut end = pipe_pos;
                while end > lead && matches!(line[end - 1], b' ' | b'\t') {
                    end -= 1;
                }
                let esc = has_escaped && line[lead..end].contains(&b'|');
                found += 1;
                if !emit_cell(lead, end, esc) {
                    return None;
                }
                let mut next = pipe_pos + 1;
                while next < len && is_scanner_space_byte(line[next]) {
                    next += 1;
                }
                cell_start = next;
            }
        }
        if cell_start < len {
            let mut lead = cell_start;
            while lead < len && matches!(line[lead], b' ' | b'\t') {
                lead += 1;
            }
            let mut end = len;
            while end > lead && matches!(line[end - 1], b' ' | b'\t') {
                end -= 1;
            }
            let esc = has_escaped && line[lead..end].contains(&b'|');
            found += 1;
            if !emit_cell(lead, end, esc) {
                return None;
            }
        }
        return (found > 0).then_some(found);
    }

    let mut at = scan_pipe_and_space(line, 0);
    let mut cell_start = at;
    let mut prev_bs: u64 = 0;
    let mut escaped = false;
    let mut found = 0usize;

    macro_rules! push_cell {
        ($cstart:expr, $cend:expr, $esc:expr) => {{
            let mut lead = $cstart;
            while lead < $cend && matches!(line[lead], b' ' | b'\t') {
                lead += 1;
            }
            let mut end = $cend;
            while end > lead && matches!(line[end - 1], b' ' | b'\t') {
                end -= 1;
            }
            found += 1;
            if !emit_cell(lead, end, $esc) {
                return None;
            }
        }};
    }

    loop {
        if at + 8 <= len {
            let word = u64::from_le_bytes(line[at..at + 8].try_into().expect("8 bytes"));
            let pipes = eq_exact(word, b'|');
            let bs = eq_exact(word, b'\\');
            let escaped_pipes = ((bs << 8) | prev_bs) & pipes;
            let mut stops = pipes & !escaped_pipes;

            if stops == 0 {
                escaped |= escaped_pipes != 0;
                prev_bs = bs >> 56;
                at += 8;
                #[cfg(feature = "simd")]
                if zmark_simd::VECTORS && at - cell_start >= 16 {
                    let resume = if prev_bs != 0 { at - 1 } else { at };
                    if len - resume >= 16 {
                        let (end, escaped_tail) = zmark_simd::find_table_cell_end(line, resume);
                        escaped |= escaped_tail;
                        at = end;
                        prev_bs = 0;
                        if at == len {
                            push_cell!(cell_start, at, escaped);
                            break;
                        }
                        push_cell!(cell_start, at, escaped);
                        at += scan_pipe_and_space(line, at);
                        cell_start = at;
                        escaped = false;
                        if at == len {
                            break;
                        }
                        continue;
                    }
                }
                continue;
            }

            let word_end = at + 8;
            let mut word_pos = at;
            while stops != 0 {
                let lane = (stops.trailing_zeros() / 8) as usize;
                let stop_pos = at + lane;
                let from_lane = word_pos - at;
                let mask_hi = if lane == 0 {
                    0
                } else {
                    u64::MAX >> (64 - lane * 8)
                };
                let mask_lo = if from_lane == 0 {
                    u64::MAX
                } else {
                    u64::MAX << (from_lane * 8)
                };
                escaped |= (escaped_pipes & mask_hi & mask_lo) != 0;

                push_cell!(cell_start, stop_pos, escaped);
                let mut next = stop_pos + 1;
                while next < len && is_scanner_space_byte(line[next]) {
                    next += 1;
                }
                cell_start = next;
                escaped = false;
                if next >= word_end {
                    at = next;
                    prev_bs = 0;
                    break;
                }
                word_pos = next;
                let keep_shift = (next - at) * 8;
                stops &= u64::MAX << keep_shift;
                if stops == 0 {
                    escaped = (escaped_pipes & (u64::MAX << keep_shift)) != 0;
                    prev_bs = bs >> 56;
                    at = word_end;
                    break;
                }
            }
            if at == len {
                if at > cell_start {
                    push_cell!(cell_start, at, escaped);
                }
                break;
            }
            continue;
        }

        let mut prev_was_bs = prev_bs != 0;
        while at < len {
            let byte = line[at];
            if byte == b'|' {
                if prev_was_bs {
                    escaped = true;
                    prev_was_bs = false;
                    at += 1;
                    continue;
                }
                push_cell!(cell_start, at, escaped);
                at += scan_pipe_and_space(line, at);
                cell_start = at;
                prev_was_bs = false;
                escaped = false;
                continue;
            }
            prev_was_bs = byte == b'\\';
            at += 1;
        }
        if at == len && at > cell_start {
            push_cell!(cell_start, at, escaped);
        }
        break;
    }

    (found > 0).then_some(found)
}

#[cfg(all(test, feature = "native-gfm"))]
mod tests {
    use super::{for_each_table_row_cell, scan_table_row_into};
    use crate::stage1::tape::ScannedCell;

    fn collect_for_each(line: &[u8]) -> Option<Vec<ScannedCell>> {
        let mut out = Vec::new();
        let count = for_each_table_row_cell(line, |start, end, escaped| {
            out.push(ScannedCell {
                start,
                end,
                escaped,
            });
            true
        })?;
        assert_eq!(count, out.len());
        Some(out)
    }

    #[test]
    fn scan_table_row_into_does_not_double_count_terminal_newline() {
        let mut cells = Vec::new();
        for case in [
            b"a\n".as_slice(),
            b"aaaaaaa\n".as_slice(),
            b"aaaaaaaa\n".as_slice(),
            b"aaaaaaaaaaaaaaaaaaaaaaaaaaaa\n".as_slice(),
            b"| a | b\n".as_slice(),
            b"a | b |\n".as_slice(),
            b"p1\na | b\n".as_slice(),
        ] {
            let off = scan_table_row_into(case, &mut cells).expect("row");
            let trimmed = &case[off..case.len() - 1];
            let expected = collect_for_each(trimmed).expect("single row");
            assert_eq!(
                cells.len(),
                expected.len(),
                "terminal newline cell count mismatch for {:?}",
                String::from_utf8_lossy(case)
            );
            for (got, exp) in cells.iter().zip(&expected) {
                assert_eq!(got.start - off, exp.start);
                assert_eq!(got.end - off, exp.end);
                assert_eq!(got.escaped, exp.escaped);
            }
        }
    }

    #[test]
    fn for_each_table_row_cell_matches_scan_table_row_into() {
        let mut cases: Vec<String> = vec![
            "|".into(),
            "|   ".into(),
            "| |".into(),
            "|\x0b|".into(),
            "a | b | c".into(),
            "| a | b | c |".into(),
            r"| a\|b | c\\|d | e\\\|f |".into(),
            r"\|".into(),
            r"| \| |".into(),
            "| a\x0b | b\x0c |".into(),
        ];
        // Lengths straddling 8 B, 16 B, 64 B, and 1024 B SIMD/SWAR boundaries.
        for pad in [
            0, 1, 6, 7, 8, 15, 16, 62, 63, 64, 65, 127, 128, 1020, 1024, 1030, 1100,
        ] {
            let fill = "x".repeat(pad);
            cases.push(format!("| {fill} | y |"));
            cases.push(format!("| {fill}\\|z | y |"));
            cases.push(format!("{fill}|a|b"));
        }

        let mut scanned = Vec::new();
        for case in &cases {
            let bytes = case.as_bytes();
            let got_scan = scan_table_row_into(bytes, &mut scanned).map(|off| {
                assert_eq!(off, 0);
                scanned.clone()
            });
            let got_each = collect_for_each(bytes);
            assert_eq!(
                got_each.as_ref().map(|v| v.len()),
                got_scan.as_ref().map(|v| v.len()),
                "mismatch for len={} case={case:?}",
                bytes.len()
            );
            if let (Some(a), Some(b)) = (got_each, got_scan) {
                for (ca, cb) in a.iter().zip(&b) {
                    assert_eq!(
                        (ca.start, ca.end, ca.escaped),
                        (cb.start, cb.end, cb.escaped)
                    );
                }
            }
        }
    }

    #[test]
    fn line_cursor_tab_columns_saturate_without_overflow() {
        let mut cursor = super::LineCursor::new(b"\t  a");
        cursor.set_pos_col(0, usize::MAX - 2);
        let (ns_pos, ns_col) = cursor.find_nonspace();
        assert_eq!(ns_pos, 3);
        assert_eq!(ns_col, usize::MAX);
        cursor.bump();
        assert_eq!(cursor.col(), usize::MAX);
        assert!(cursor.advance_cols(2));
        assert_eq!(cursor.col(), usize::MAX);
    }
}
