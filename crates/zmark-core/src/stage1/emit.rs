//! Linear Stage-3 tape-to-HTML emitter (zero `Vec<Step>` work stack).
//!
//! Walks the 16-byte POD [`BlockOp`] tape once in document order, tracking
//! list tightness in a `u64` bit register (spilling to `tight_overflow`
//! past depth 64), emitting `LEAF_CLEAN` / `CELL_CLEAN` leaves via direct
//! `memcpy`, `LEAF_HTML_ESC_ONLY` / `CELL_HTML_ESC_ONLY` via direct
//! escaping, simple whole-leaf constructs (single code spans, emphasis,
//! strong, GFM strikethrough, simple inline links) directly into `out`,
//! dense code blocks via 64-byte `zmark_simd::html_special_masks`, and
//! remaining complex leaves through [`InlineSession`] against one shared
//! document-order reference budget using the static
//! `&crate::prepared::PLAIN.dispatch` (zero 1,624 B stack copy).

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use crate::basic_html::{RAW_HTML_OMITTED, escape_href_into, escape_html_into, is_dangerous_url};
use crate::extension::{CodeHighlighter, Options, RawHtml};
use crate::inline::{InlineSession, InlineSink, ReferenceBudget};
use crate::node::LinkDef;
use crate::prepared::GfmMask;

use super::parallel_seam::{EmitOutcome, EmitScratch, TapeLinkDefs};

use super::tape::{
    BlockOp, CODE_FENCED, LEAF_CLEAN, LEAF_HTML_ESC_ONLY, LIST_ORDERED, LIST_START_OVERFLOW,
    LIST_TIGHT, NO_INFO, OP_FRAGMENTED, OpTag, TapeScratch,
};

#[cfg(feature = "native-gfm")]
use super::tape::{
    CELL_CLEAN, CELL_HTML_ESC_ONLY, CELL_NO_GFM_INLINE, ITEM_TASK_MASK, LEAF_NO_GFM_INLINE,
};

const HEADING_OPEN: [&str; 6] = ["<h1>", "<h2>", "<h3>", "<h4>", "<h5>", "<h6>"];
const HEADING_CLOSE: [&str; 6] = [
    "</h1>\n", "</h2>\n", "</h3>\n", "</h4>\n", "</h5>\n", "</h6>\n",
];

#[cfg(feature = "native-gfm")]
const TH_OPEN: [&str; 4] = [
    "<th>",
    "<th align=\"left\">",
    "<th align=\"center\">",
    "<th align=\"right\">",
];
#[cfg(feature = "native-gfm")]
const TD_OPEN: [&str; 4] = [
    "<td>",
    "<td align=\"left\">",
    "<td align=\"center\">",
    "<td align=\"right\">",
];
#[cfg(feature = "native-gfm")]
const TD_EMPTY: [&str; 4] = [
    "<td></td>",
    "<td align=\"left\"></td>",
    "<td align=\"center\"></td>",
    "<td align=\"right\"></td>",
];

// ---------------------------------------------------------------------------
// Whole-leaf simple-construct fast path (code, *em*, **strong**, ~~strike~~,
// and [label](url)) writing directly into `out` with zero `InlineSession`
// setup or `LinkData` construction.
// ---------------------------------------------------------------------------

const BIT_CM_STOP: u8 = 1 << 0;
const BIT_HTML: u8 = 1 << 1;
const BIT_USCORE: u8 = 1 << 2;
const BIT_GFM_TILDE: u8 = 1 << 3;
const BIT_GFM_AT: u8 = 1 << 4;
const BIT_GFM_BIGRAM: u8 = 1 << 5;

const SIMPLE_CLASS: [u8; 256] = {
    let mut t = [0u8; 256];
    t[b'\n' as usize] |= BIT_CM_STOP;
    t[b'\r' as usize] |= BIT_CM_STOP;
    t[b'!' as usize] |= BIT_CM_STOP;
    t[b'&' as usize] |= BIT_CM_STOP | BIT_HTML;
    t[b'*' as usize] |= BIT_CM_STOP;
    t[b'<' as usize] |= BIT_CM_STOP | BIT_HTML;
    t[b'[' as usize] |= BIT_CM_STOP;
    t[b'\\' as usize] |= BIT_CM_STOP;
    t[b']' as usize] |= BIT_CM_STOP;
    t[b'`' as usize] |= BIT_CM_STOP;
    t[b'>' as usize] |= BIT_HTML;
    t[b'"' as usize] |= BIT_HTML;
    t[b'_' as usize] |= BIT_USCORE;
    t[b'~' as usize] |= BIT_GFM_TILDE;
    t[b'@' as usize] |= BIT_GFM_AT;
    t[b'w' as usize] |= BIT_GFM_BIGRAM;
    t[b':' as usize] |= BIT_GFM_BIGRAM;
    t
};

const HREF_DIRECT_SAFE: [bool; 256] = {
    let mut t = [false; 256];
    let mut i = 0usize;
    while i < 256 {
        let c = i as u8;
        t[i] = c.is_ascii_alphanumeric()
            || matches!(
                c,
                b'-' | b'_'
                    | b'.'
                    | b'+'
                    | b'!'
                    | b'*'
                    | b'('
                    | b')'
                    | b','
                    | b'%'
                    | b'#'
                    | b'@'
                    | b'?'
                    | b'='
                    | b';'
                    | b':'
                    | b'/'
                    | b'$'
                    | b'~'
            );
        i += 1;
    }
    t
};

#[inline(always)]
fn rtrimmed_len(bytes: &[u8]) -> usize {
    let mut len = bytes.len();
    while len > 0
        && matches!(
            bytes[len - 1],
            b' ' | b'\t' | b'\x0B' | b'\x0C' | b'\r' | b'\n'
        )
    {
        len -= 1;
    }
    len
}

#[inline]
fn all_underscores_intraword(bytes: &[u8]) -> bool {
    let len = bytes.len();
    let mut i = 0usize;
    while i < len {
        if bytes[i] == b'_' {
            if i == 0 || !bytes[i - 1].is_ascii_alphanumeric() {
                return false;
            }
            let mut end = i + 1;
            while end < len && bytes[end] == b'_' {
                end += 1;
            }
            if end >= len || !bytes[end].is_ascii_alphanumeric() {
                return false;
            }
            i = end + 1;
        } else {
            i += 1;
        }
    }
    true
}

#[inline]
fn has_gfm_bigram_simple(bytes: &[u8]) -> bool {
    #[cfg(feature = "native-gfm")]
    {
        crate::native_gfm::find_gfm_autolink_bigram(bytes, 0) < bytes.len()
    }
    #[cfg(not(feature = "native-gfm"))]
    {
        let _ = bytes;
        false
    }
}

/// Attempts to emit a whole leaf (typically a table cell, short heading, or
/// list item) consisting of a single simple inline construct straight into
/// `out` without initializing `InlineSession`:
/// - `` `code` `` (single backtick, single line, zero-alloc space strip)
/// - `*em*` or `**strong**` (ASCII alphanumeric endpoints, clean interior)
/// - `~~strike~~` when `inline_gfm.contains(GfmMask::STRIKETHROUGH)`
/// - `[label](url)` (clean label, simple ASCII URL, exact URL safety policy)
///
/// Falls back (`false`) on any ambiguous or multi-construct input.
#[inline]
fn try_emit_simple_leaf(text: &str, inline_gfm: GfmMask, out: &mut String) -> bool {
    let raw = text.as_bytes();
    let len = if raw.last().is_some_and(|&b| b > b' ') {
        raw.len()
    } else {
        rtrimmed_len(raw)
    };
    if len == 0 {
        return true;
    }
    if len < 3 {
        return false;
    }
    let has_strike = inline_gfm.contains(GfmMask::STRIKETHROUGH);
    let has_autolink = inline_gfm.contains(GfmMask::AUTOLINK);
    let bytes = &raw[..len];
    match bytes[0] {
        // Single backtick code span: `` `...` `` with no interior backtick or
        // line ending (eliminates `normalized_code` allocation).
        b'`' if bytes[len - 1] == b'`' && bytes[1] != b'`' && bytes[len - 2] != b'`' => {
            let inner = &bytes[1..len - 1];
            let mut has_html = false;
            let mut all_spaces = true;
            for &b in inner {
                if matches!(b, b'`' | b'\n' | b'\r') {
                    return false;
                }
                if matches!(b, b'&' | b'<' | b'>' | b'"') {
                    has_html = true;
                }
                if b != b' ' {
                    all_spaces = false;
                }
            }
            let (s, e) = if inner.len() >= 2
                && inner[0] == b' '
                && inner[inner.len() - 1] == b' '
                && !all_spaces
            {
                (2usize, len - 2)
            } else {
                (1usize, len - 1)
            };
            out.push_str("<code>");
            if has_html {
                escape_html_into(out, &text[s..e]);
            } else {
                out.push_str(&text[s..e]);
            }
            out.push_str("</code>");
            true
        }
        // Single `*em*` or `**strong**`.
        b'*' if bytes[len - 1] == b'*' => {
            let (is_strong, open_len) = if len >= 5 && bytes[1] == b'*' && bytes[len - 2] == b'*' {
                (true, 2usize)
            } else {
                (false, 1usize)
            };
            let inner_start = open_len;
            let inner_end = len - open_len;
            if inner_start >= inner_end
                || !bytes[inner_start].is_ascii_alphanumeric()
                || !bytes[inner_end - 1].is_ascii_alphanumeric()
            {
                return false;
            }
            let inner = &bytes[inner_start..inner_end];
            let mut flags = 0u8;
            for &b in inner {
                flags |= SIMPLE_CLASS[usize::from(b)];
            }
            let mut bad = BIT_CM_STOP;
            if has_strike {
                bad |= BIT_GFM_TILDE;
            }
            if has_autolink {
                bad |= BIT_GFM_AT;
            }
            if (flags & bad) != 0 {
                return false;
            }
            if has_autolink && (flags & BIT_GFM_BIGRAM) != 0 && has_gfm_bigram_simple(inner) {
                return false;
            }
            if (flags & BIT_USCORE) != 0 && !all_underscores_intraword(inner) {
                return false;
            }
            let inner_str = &text[inner_start..inner_end];
            if is_strong {
                out.push_str("<strong>");
            } else {
                out.push_str("<em>");
            }
            if (flags & BIT_HTML) != 0 {
                escape_html_into(out, inner_str);
            } else {
                out.push_str(inner_str);
            }
            if is_strong {
                out.push_str("</strong>");
            } else {
                out.push_str("</em>");
            }
            true
        }
        // Single `~~strike~~` (`STRIKETHROUGH` only).
        b'~' if has_strike
            && len >= 5
            && bytes[1] == b'~'
            && bytes[len - 2] == b'~'
            && bytes[len - 1] == b'~' =>
        {
            if !bytes[2].is_ascii_alphanumeric() || !bytes[len - 3].is_ascii_alphanumeric() {
                return false;
            }
            let inner = &bytes[2..len - 2];
            let mut flags = 0u8;
            for &b in inner {
                flags |= SIMPLE_CLASS[usize::from(b)];
            }
            let bad = if has_autolink {
                BIT_CM_STOP | BIT_GFM_TILDE | BIT_GFM_AT
            } else {
                BIT_CM_STOP | BIT_GFM_TILDE
            };
            if (flags & bad) != 0 {
                return false;
            }
            if has_autolink && (flags & BIT_GFM_BIGRAM) != 0 && has_gfm_bigram_simple(inner) {
                return false;
            }
            if (flags & BIT_USCORE) != 0 && !all_underscores_intraword(inner) {
                return false;
            }
            let inner_str = &text[2..len - 2];
            out.push_str("<del>");
            if (flags & BIT_HTML) != 0 {
                escape_html_into(out, inner_str);
            } else {
                out.push_str(inner_str);
            }
            out.push_str("</del>");
            true
        }
        // Single simple inline link `[label](url)` (GFM autolinks are disabled
        // inside links; only `~` in label matters when `STRIKETHROUGH` is active).
        b'[' if len >= 4 && bytes[len - 1] == b')' => {
            let stop_mask = if has_strike {
                BIT_CM_STOP | BIT_GFM_TILDE
            } else {
                BIT_CM_STOP
            };
            let mut label_flags = 0u8;
            let mut mid = 1usize;
            while mid < len - 1 {
                let b = bytes[mid];
                if b == b']' {
                    break;
                }
                let f = SIMPLE_CLASS[usize::from(b)];
                if (f & stop_mask) != 0 {
                    return false;
                }
                label_flags |= f;
                mid += 1;
            }
            if mid + 1 >= len - 1 || bytes[mid] != b']' || bytes[mid + 1] != b'(' {
                return false;
            }
            if (label_flags & BIT_USCORE) != 0 && !all_underscores_intraword(&bytes[1..mid]) {
                return false;
            }
            let url_bytes = &bytes[mid + 2..len - 1];
            let mut all_href_safe = true;
            for &b in url_bytes {
                if b <= 0x20
                    || b >= 0x7F
                    || matches!(b, b'<' | b'>' | b'(' | b')' | b'\\' | b'&' | b'"')
                {
                    return false;
                }
                if !HREF_DIRECT_SAFE[usize::from(b)] {
                    all_href_safe = false;
                }
            }
            let url_str = &text[mid + 2..len - 1];
            out.push_str("<a href=\"");
            if !url_str.is_empty() {
                // Fast check: schemes starting with `h`/`/`/`#` (e.g., http/https/relative)
                // can never match `javascript:`, `vbscript:`, `file:`, or `data:`.
                let safe_url =
                    matches!(url_bytes[0], b'h' | b'H' | b'/' | b'#') || !is_dangerous_url(url_str);
                if safe_url {
                    if all_href_safe {
                        out.push_str(url_str);
                    } else {
                        escape_href_into(out, url_str);
                    }
                }
            }
            out.push_str("\">");
            let label = &text[1..mid];
            if !label.is_empty() {
                if (label_flags & BIT_HTML) != 0 {
                    escape_html_into(out, label);
                } else {
                    out.push_str(label);
                }
            }
            out.push_str("</a>");
            true
        }
        _ => false,
    }
}

/// Dense HTML escape kernel backed by `zmark_simd::html_special_masks` when
/// `simd` is enabled: classifies up to 1 KiB (`[u64; 16]`) in one SIMD call
/// and drains every set bit via `trailing_zeros()` without restarting SIMD
/// per special byte (targeting dense HTML payloads like `spec.txt`).
#[inline]
fn escape_html_dense_into(out: &mut String, text: &str) {
    #[cfg(feature = "simd")]
    if zmark_simd::VECTORS && text.len() >= 32 {
        let bytes = text.as_bytes();
        out.reserve(text.len());
        let mut masks = [0u64; 16];
        let mut chunk_start = 0usize;
        let mut copied = 0usize;
        while chunk_start < bytes.len() {
            let chunk_end = (chunk_start + 1024).min(bytes.len());
            let blocks = zmark_simd::html_special_masks(&bytes[chunk_start..chunk_end], &mut masks);
            for (b, &raw_mask) in masks.iter().take(blocks).enumerate() {
                let mut m = raw_mask;
                if m == 0 {
                    continue;
                }
                let base = chunk_start + (b << 6);
                while m != 0 {
                    let at = base + m.trailing_zeros() as usize;
                    m &= m - 1;
                    if copied < at {
                        out.push_str(&text[copied..at]);
                    }
                    out.push_str(match bytes[at] {
                        b'&' => "&amp;",
                        b'<' => "&lt;",
                        b'>' => "&gt;",
                        _ => "&quot;",
                    });
                    copied = at + 1;
                }
            }
            chunk_start = chunk_end;
        }
        if copied < bytes.len() {
            out.push_str(&text[copied..]);
        }
        return;
    }
    escape_html_into(out, text);
}

/// Source of link reference definitions for [`emit_ops_core`].
enum EmitLinkDefs<'a, 'd> {
    Map(&'d HashMap<String, LinkDef<'a>>),
    Tape(&'d TapeLinkDefs),
}

/// Emits HTML for `scratch.tape` into `out` (which must be empty).
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_tape<'a>(
    src: &'a str,
    options: &Options,
    gfm_mask: GfmMask,
    scratch: &mut TapeScratch,
    link_defs: &HashMap<String, LinkDef<'a>>,
    inline: &mut InlineSession,
    join: &mut String,
    out: &mut String,
) {
    debug_assert!(out.is_empty());
    #[cfg(feature = "native-gfm")]
    let table_reserve = scratch.tables.rows.len() * 64;
    #[cfg(not(feature = "native-gfm"))]
    let table_reserve = 0usize;
    out.reserve(src.len() + src.len() / 4 + table_reserve + 64);

    inline.begin_parse(src.len());
    inline.reference_memo = false;

    let highlighter: Option<&Arc<dyn CodeHighlighter>> = options.code_highlighter();

    let mut info_buf = std::mem::take(&mut scratch.info_buf);
    let mut tight_overflow = std::mem::take(&mut scratch.tight_overflow);
    emit_ops_core(
        src,
        options,
        gfm_mask,
        scratch,
        0..scratch.tape.len(),
        EmitLinkDefs::Map(link_defs),
        highlighter,
        &mut info_buf,
        &mut tight_overflow,
        inline,
        join,
        None,
        out,
    );
    scratch.info_buf = info_buf;
    scratch.tight_overflow = tight_overflow;
}

/// Emits HTML for a depth-0 `op_range` of an immutable finalized [`TapeScratch`]
/// using worker-local [`EmitScratch`] and `'static` [`TapeLinkDefs`].
///
/// - `exact_budget` sets `inline`'s budget WITHOUT applying the 100,000 B floor
///   so suffix replays enforce the exact remaining document budget.
/// - When `external_budget` is `Some`, each reference reserves its cost
///   pre-expansion via `ReferenceBudget::try_reserve`; if any reservation is
///   denied, emission aborts early and returns `EmitOutcome { capped: true, .. }`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_tape_slice(
    src: &str,
    options: &Options,
    gfm_mask: GfmMask,
    scratch: &TapeScratch,
    op_range: Range<usize>,
    link_defs: &TapeLinkDefs,
    exact_budget: usize,
    external_budget: Option<&dyn ReferenceBudget>,
    reserve_bytes: usize,
    emit_scratch: &mut EmitScratch,
    out: &mut String,
) -> EmitOutcome {
    debug_assert!(out.is_empty());
    out.reserve(reserve_bytes.saturating_add(64));

    emit_scratch
        .inline
        .begin_parse_with_exact_budget(exact_budget);
    emit_scratch.inline.reference_memo = false;

    emit_ops_core(
        src,
        options,
        gfm_mask,
        scratch,
        op_range,
        EmitLinkDefs::Tape(link_defs),
        None,
        &mut emit_scratch.info_buf,
        &mut emit_scratch.tight_overflow,
        &mut emit_scratch.inline,
        &mut emit_scratch.join,
        external_budget,
        out,
    );

    EmitOutcome {
        spent: emit_scratch.inline.reference_spent(),
        capped: emit_scratch.inline.reference_was_capped(),
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_ops_core<'a>(
    src: &'a str,
    options: &Options,
    gfm_mask: GfmMask,
    scratch: &TapeScratch,
    op_range: Range<usize>,
    link_defs: EmitLinkDefs<'a, '_>,
    highlighter: Option<&Arc<dyn CodeHighlighter>>,
    info_buf: &mut String,
    tight_overflow: &mut Vec<bool>,
    inline: &mut InlineSession,
    join: &mut String,
    external_budget: Option<&dyn ReferenceBudget>,
    out: &mut String,
) {
    let raw_html = options.raw_html_policy();
    let highlight_limit = options.highlight_limit();
    let abort_on_cap = external_budget.is_some();

    // List/quote tightness stack: first 64 levels live in `tight_bits`,
    // spilling cleanly into `tight_overflow` past depth 64.
    let mut tight_bits: u64 = 0;
    let mut tight_depth: u32 = 0;
    let mut tight = false;
    tight_overflow.clear();

    let tape = &scratch.tape[op_range];
    let line_slices = &scratch.line_slices;
    let rebuilt_bits = &scratch.rebuilt_bits;
    let rebuilt_buf = &scratch.rebuilt_buf;
    let info_slices = &scratch.info_slices;
    let list_starts_u64 = &scratch.list_starts_u64;
    #[cfg(feature = "native-gfm")]
    let tables = &scratch.tables;

    let mut sink = TapeSink {
        out,
        raw_html,
        #[cfg(feature = "native-gfm")]
        tagfilter: gfm_mask.contains(GfmMask::TAGFILTER),
    };

    for &op in tape {
        if abort_on_cap && inline.reference_was_capped() {
            break;
        }
        match op.tag {
            OpTag::OpenQuote => {
                cr(sink.out);
                sink.out.push_str("<blockquote>\n");
                push_tight(&mut tight_bits, &mut tight_depth, tight_overflow, false);
                tight = false;
            }
            OpTag::CloseQuote => {
                cr(sink.out);
                sink.out.push_str("</blockquote>\n");
                tight = pop_tight(&mut tight_bits, &mut tight_depth, tight_overflow);
            }
            OpTag::OpenList => {
                cr(sink.out);
                let ordered = (op.flags & LIST_ORDERED) != 0;
                if !ordered {
                    sink.out.push_str("<ul>\n");
                } else {
                    let start: u64 = if (op.flags & LIST_START_OVERFLOW) != 0 {
                        list_starts_u64[op.extra as usize]
                    } else {
                        u64::from(op.extra)
                    };
                    if start == 1 {
                        sink.out.push_str("<ol>\n");
                    } else {
                        use std::fmt::Write as _;
                        let _ = writeln!(sink.out, "<ol start=\"{start}\">");
                    }
                }
                let list_tight = (op.flags & LIST_TIGHT) != 0;
                push_tight(
                    &mut tight_bits,
                    &mut tight_depth,
                    tight_overflow,
                    list_tight,
                );
                tight = list_tight;
            }
            OpTag::CloseList => {
                if (op.flags & LIST_ORDERED) != 0 {
                    sink.out.push_str("</ol>\n");
                } else {
                    sink.out.push_str("</ul>\n");
                }
                tight = pop_tight(&mut tight_bits, &mut tight_depth, tight_overflow);
            }
            OpTag::OpenItem => {
                cr(sink.out);
                #[cfg(feature = "native-gfm")]
                let open_tag = match op.flags & ITEM_TASK_MASK {
                    1 => "<li><input type=\"checkbox\" disabled=\"\" /> ",
                    2 => "<li><input type=\"checkbox\" checked=\"\" disabled=\"\" /> ",
                    _ => "<li>",
                };
                #[cfg(not(feature = "native-gfm"))]
                let open_tag = "<li>";
                sink.out.push_str(open_tag);
            }
            OpTag::CloseItem => {
                sink.out.push_str("</li>\n");
            }
            OpTag::Paragraph => {
                if !tight {
                    cr(sink.out);
                    sink.out.push_str("<p>");
                }
                emit_leaf_content(
                    op,
                    src,
                    line_slices,
                    rebuilt_bits,
                    rebuilt_buf,
                    gfm_mask,
                    &link_defs,
                    inline,
                    join,
                    external_budget,
                    &mut sink,
                );
                if !tight {
                    sink.out.push_str("</p>\n");
                }
            }
            OpTag::Heading => {
                cr(sink.out);
                let idx = usize::from(op.aux).saturating_sub(1);
                if let Some(&open_tag) = HEADING_OPEN.get(idx) {
                    sink.out.push_str(open_tag);
                } else {
                    use std::fmt::Write as _;
                    let _ = write!(sink.out, "<h{}>", op.aux);
                }
                emit_leaf_content(
                    op,
                    src,
                    line_slices,
                    rebuilt_bits,
                    rebuilt_buf,
                    gfm_mask,
                    &link_defs,
                    inline,
                    join,
                    external_budget,
                    &mut sink,
                );
                if let Some(&close_tag) = HEADING_CLOSE.get(idx) {
                    sink.out.push_str(close_tag);
                } else {
                    use std::fmt::Write as _;
                    let _ = writeln!(sink.out, "</h{}>", op.aux);
                }
            }
            OpTag::ThematicBreak => {
                cr(sink.out);
                sink.out.push_str("<hr />\n");
            }
            OpTag::CodeBlock => {
                cr(sink.out);
                let fenced = (op.flags & CODE_FENCED) != 0;
                let info_str: Option<&str> = if op.extra != NO_INFO {
                    let sl = info_slices[op.extra as usize];
                    let raw = if sl.in_rebuilt {
                        &rebuilt_buf[sl.start as usize..sl.end as usize]
                    } else {
                        &src[sl.start as usize..sl.end as usize]
                    };
                    decode_info_fast(raw, info_buf)
                } else {
                    None
                };

                sink.out.push_str("<pre><code");
                let mut language: Option<&str> = None;
                if let Some(info) = info_str {
                    if !info.is_empty() {
                        sink.out.push_str(" class=\"");
                        if !info.starts_with("language-") {
                            sink.out.push_str("language-");
                        }
                        let lang = crate::basic_html::language_word(info);
                        escape_html_into(sink.out, lang);
                        sink.out.push('"');
                        if !lang.is_empty() {
                            language = Some(lang);
                        }
                    }
                }
                sink.out.push('>');

                if (op.flags & OP_FRAGMENTED) == 0 {
                    let literal = &src[op.start as usize..op.end as usize];
                    emit_code_literal(
                        sink.out,
                        literal,
                        fenced,
                        language,
                        highlighter,
                        highlight_limit,
                    );
                } else if fenced && highlighter.is_some() && language.is_some() {
                    join.clear();
                    let start = op.start as usize;
                    let count = op.end as usize;
                    for idx in start..start + count {
                        join.push_str(resolve_slice(
                            src,
                            line_slices,
                            rebuilt_bits,
                            rebuilt_buf,
                            idx,
                        ));
                        join.push('\n');
                    }
                    emit_code_literal(sink.out, join, true, language, highlighter, highlight_limit);
                } else {
                    let start = op.start as usize;
                    let count = op.end as usize;
                    for idx in start..start + count {
                        let line_str =
                            resolve_slice(src, line_slices, rebuilt_bits, rebuilt_buf, idx);
                        escape_html_dense_into(sink.out, line_str);
                        sink.out.push('\n');
                    }
                }
                sink.out.push_str("</code></pre>\n");
            }
            OpTag::HtmlBlock => {
                cr(sink.out);
                if (op.flags & OP_FRAGMENTED) == 0 {
                    let literal = &src[op.start as usize..op.end as usize];
                    sink.push_filtered(literal);
                } else {
                    match raw_html {
                        RawHtml::Omit => {
                            sink.out.push_str(RAW_HTML_OMITTED);
                        }
                        RawHtml::Escape => {
                            let start = op.start as usize;
                            let count = op.end as usize;
                            for idx in start..start + count {
                                let line_str =
                                    resolve_slice(src, line_slices, rebuilt_bits, rebuilt_buf, idx);
                                escape_html_dense_into(sink.out, line_str);
                                sink.out.push('\n');
                            }
                        }
                        RawHtml::Allow => {
                            let start = op.start as usize;
                            let count = op.end as usize;
                            for idx in start..start + count {
                                let line_str =
                                    resolve_slice(src, line_slices, rebuilt_bits, rebuilt_buf, idx);
                                #[cfg(feature = "native-gfm")]
                                if gfm_mask.contains(GfmMask::TAGFILTER) {
                                    join.clear();
                                    for j in start..start + count {
                                        join.push_str(resolve_slice(
                                            src,
                                            line_slices,
                                            rebuilt_bits,
                                            rebuilt_buf,
                                            j,
                                        ));
                                        join.push('\n');
                                    }
                                    sink.push_filtered(join);
                                    break;
                                }
                                sink.out.push_str(line_str);
                                sink.out.push('\n');
                            }
                        }
                    }
                }
                cr(sink.out);
            }
            #[cfg(feature = "native-gfm")]
            OpTag::Table => {
                let table = tables.tables[op.start as usize];
                let columns = table.columns as usize;
                let row_start = table.row_start as usize;
                let row_len = table.row_len as usize;

                cr(sink.out);
                sink.out.push_str("<table>\n<thead>\n<tr>\n");
                let head = tables.rows[row_start];
                let head_start = head.cell_start as usize;
                let head_len = (head.cell_len as usize).min(columns);
                for col in 0..columns {
                    if col > 0 {
                        sink.out.push('\n');
                    }
                    sink.out.push_str(TH_OPEN[tables.align_of(&table, col)]);
                    if col < head_len {
                        emit_table_cell(
                            src,
                            tables,
                            tables.cells[head_start + col],
                            gfm_mask,
                            &link_defs,
                            inline,
                            external_budget,
                            &mut sink,
                        );
                        if abort_on_cap && inline.reference_was_capped() {
                            break;
                        }
                    }
                    sink.out.push_str("</th>");
                }
                if abort_on_cap && inline.reference_was_capped() {
                    break;
                }
                sink.out.push_str("\n</tr>\n</thead>");
                if row_len > 1 {
                    sink.out.push_str("\n<tbody>");
                    for r in 1..row_len {
                        let row = tables.rows[row_start + r];
                        let cell_start = row.cell_start as usize;
                        let actual = (row.cell_len as usize).min(columns);
                        sink.out.push_str("\n<tr>\n");
                        for col in 0..actual {
                            if col > 0 {
                                sink.out.push('\n');
                            }
                            sink.out.push_str(TD_OPEN[tables.align_of(&table, col)]);
                            emit_table_cell(
                                src,
                                tables,
                                tables.cells[cell_start + col],
                                gfm_mask,
                                &link_defs,
                                inline,
                                external_budget,
                                &mut sink,
                            );
                            if abort_on_cap && inline.reference_was_capped() {
                                break;
                            }
                            sink.out.push_str("</td>");
                        }
                        if abort_on_cap && inline.reference_was_capped() {
                            break;
                        }
                        for col in actual..columns {
                            if col > 0 {
                                sink.out.push('\n');
                            }
                            sink.out.push_str(TD_EMPTY[tables.align_of(&table, col)]);
                        }
                        sink.out.push_str("\n</tr>");
                    }
                    sink.out.push_str("\n</tbody>\n</table>\n");
                } else {
                    sink.out.push_str("\n</table>\n");
                }
            }
        }
    }
}

#[cfg(feature = "native-gfm")]
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn emit_table_cell<'a>(
    src: &'a str,
    tables: &super::tape::TapeTables,
    cell: super::tape::TapeTableCell,
    gfm_mask: GfmMask,
    link_defs: &EmitLinkDefs<'a, '_>,
    inline: &mut InlineSession,
    external_budget: Option<&dyn ReferenceBudget>,
    sink: &mut TapeSink<'_>,
) {
    let text = tables.cell_str(src, cell);
    let inline_gfm = gfm_mask.intersection(GfmMask::INLINE_ANY);
    if (cell.flags & CELL_CLEAN) != 0 {
        sink.out.push_str(text);
    } else if (cell.flags & CELL_HTML_ESC_ONLY) != 0 {
        escape_html_into(sink.out, text);
    } else if inline_gfm.is_empty() || (cell.flags & CELL_NO_GFM_INLINE) != 0 {
        if !try_emit_simple_leaf(text, GfmMask::NONE, sink.out) {
            match link_defs {
                EmitLinkDefs::Map(map) => crate::inline::render_inlines(
                    inline,
                    text,
                    map,
                    None,
                    &crate::prepared::PLAIN.dispatch,
                    false,
                    sink,
                ),
                EmitLinkDefs::Tape(defs) => crate::inline::render_inlines_with_tape_defs(
                    inline,
                    text,
                    defs,
                    src,
                    &crate::prepared::PLAIN.dispatch,
                    external_budget,
                    sink,
                ),
            }
        }
    } else if !try_emit_simple_leaf(text, inline_gfm, sink.out) {
        match link_defs {
            EmitLinkDefs::Map(map) => {
                crate::inline::render_inlines_native_gfm(inline, text, map, inline_gfm, sink);
            }
            EmitLinkDefs::Tape(defs) => crate::inline::render_inlines_native_gfm_with_tape_defs(
                inline,
                text,
                defs,
                src,
                inline_gfm,
                external_budget,
                sink,
            ),
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn emit_leaf_content<'a>(
    op: BlockOp,
    src: &'a str,
    line_slices: &[super::tape::LineSlice],
    rebuilt_bits: &[u64],
    rebuilt_buf: &str,
    gfm_mask: GfmMask,
    link_defs: &EmitLinkDefs<'a, '_>,
    inline: &mut InlineSession,
    join: &mut String,
    external_budget: Option<&dyn ReferenceBudget>,
    sink: &mut TapeSink<'_>,
) {
    let fragmented = (op.flags & OP_FRAGMENTED) != 0;
    if (op.flags & LEAF_CLEAN) != 0 {
        if !fragmented {
            sink.out.push_str(&src[op.start as usize..op.end as usize]);
        } else {
            let start = op.start as usize;
            let count = op.end as usize;
            for i in 0..count {
                if i > 0 {
                    sink.out.push('\n');
                }
                let sl = line_slices[start + i];
                sink.out.push_str(&src[sl.start as usize..sl.end as usize]);
            }
        }
        return;
    }
    if (op.flags & LEAF_HTML_ESC_ONLY) != 0 {
        if !fragmented {
            escape_html_into(sink.out, &src[op.start as usize..op.end as usize]);
        } else {
            let start = op.start as usize;
            let count = op.end as usize;
            for i in 0..count {
                if i > 0 {
                    sink.out.push('\n');
                }
                let sl = line_slices[start + i];
                escape_html_into(sink.out, &src[sl.start as usize..sl.end as usize]);
            }
        }
        return;
    }

    // Complex leaf: pass contiguous slice directly or join fragmented slices
    // into `join` once.
    let text: &str = if !fragmented {
        &src[op.start as usize..op.end as usize]
    } else {
        let start = op.start as usize;
        let count = op.end as usize;
        if count == 1 {
            resolve_slice(src, line_slices, rebuilt_bits, rebuilt_buf, start)
        } else {
            join.clear();
            for i in 0..count {
                if i > 0 {
                    join.push('\n');
                }
                join.push_str(resolve_slice(
                    src,
                    line_slices,
                    rebuilt_bits,
                    rebuilt_buf,
                    start + i,
                ));
            }
            join.as_str()
        }
    };

    #[cfg(feature = "native-gfm")]
    {
        let inline_gfm = gfm_mask.intersection(GfmMask::INLINE_ANY);
        if !inline_gfm.is_empty() && (op.flags & LEAF_NO_GFM_INLINE) == 0 {
            if !try_emit_simple_leaf(text, inline_gfm, sink.out) {
                match link_defs {
                    EmitLinkDefs::Map(map) => {
                        crate::inline::render_inlines_native_gfm(
                            inline, text, map, inline_gfm, sink,
                        );
                    }
                    EmitLinkDefs::Tape(defs) => {
                        crate::inline::render_inlines_native_gfm_with_tape_defs(
                            inline,
                            text,
                            defs,
                            src,
                            inline_gfm,
                            external_budget,
                            sink,
                        )
                    }
                }
            }
            return;
        }
    }
    let _ = gfm_mask;
    if !try_emit_simple_leaf(text, GfmMask::NONE, sink.out) {
        match link_defs {
            EmitLinkDefs::Map(map) => crate::inline::render_inlines(
                inline,
                text,
                map,
                None,
                &crate::prepared::PLAIN.dispatch,
                false,
                sink,
            ),
            EmitLinkDefs::Tape(defs) => crate::inline::render_inlines_with_tape_defs(
                inline,
                text,
                defs,
                src,
                &crate::prepared::PLAIN.dispatch,
                external_budget,
                sink,
            ),
        }
    }
}

#[inline(always)]
fn resolve_slice<'s>(
    src: &'s str,
    line_slices: &[super::tape::LineSlice],
    rebuilt_bits: &[u64],
    rebuilt_buf: &'s str,
    idx: usize,
) -> &'s str {
    let sl = line_slices[idx];
    let (s, e) = (sl.start as usize, sl.end as usize);
    let in_rebuilt = rebuilt_bits
        .get(idx >> 6)
        .is_some_and(|w| (w & (1u64 << (idx & 63))) != 0);
    if in_rebuilt {
        &rebuilt_buf[s..e]
    } else {
        &src[s..e]
    }
}

#[inline(always)]
fn cr(out: &mut String) {
    if !out.is_empty() && out.as_bytes().last() != Some(&b'\n') {
        out.push('\n');
    }
}

#[inline(always)]
fn push_tight(bits: &mut u64, depth: &mut u32, overflow: &mut Vec<bool>, val: bool) {
    if *depth < 64 {
        let bit = 1u64 << *depth;
        if val {
            *bits |= bit;
        } else {
            *bits &= !bit;
        }
    } else {
        overflow.push(val);
    }
    *depth += 1;
}

#[inline(always)]
fn pop_tight(bits: &mut u64, depth: &mut u32, overflow: &mut Vec<bool>) -> bool {
    *depth = depth.saturating_sub(1);
    if *depth >= 64 {
        overflow.pop();
    }
    if *depth == 0 {
        false
    } else if *depth <= 64 {
        (*bits & (1u64 << (*depth - 1))) != 0
    } else {
        *overflow.last().unwrap_or(&false)
    }
}

/// Fast zero-alloc fenced code info decoder reusing `info_buf` when `\` or
/// `&` requires unescaping, eliminating double-allocation on trim.
#[inline]
fn decode_info_fast<'a>(raw: &'a str, info_buf: &'a mut String) -> Option<&'a str> {
    let is_space = |c: char| matches!(c, ' ' | '\t' | '\x0B' | '\x0C' | '\r' | '\n');
    let bytes = raw.as_bytes();
    if !bytes.contains(&b'\\') && !bytes.contains(&b'&') {
        let trimmed = raw.trim_matches(is_space);
        return (!trimmed.is_empty()).then_some(trimmed);
    }
    info_buf.clear();
    info_buf.push_str(&crate::inline::unescape(raw));
    let trimmed = info_buf.trim_matches(is_space);
    (!trimmed.is_empty()).then_some(trimmed)
}

#[inline]
fn emit_code_literal(
    out: &mut String,
    literal: &str,
    fenced: bool,
    language: Option<&str>,
    highlighter: Option<&Arc<dyn CodeHighlighter>>,
    highlight_limit: Option<usize>,
) {
    let within_budget = highlight_limit.is_none_or(|limit| literal.len() <= limit);
    let highlighted = if fenced && within_budget {
        match (highlighter, language) {
            (Some(hook), Some(lang)) if !lang.is_empty() => hook.highlight(literal, lang),
            _ => None,
        }
    } else {
        None
    };
    match highlighted {
        Some(tokens) => out.push_str(&tokens),
        None => escape_html_dense_into(out, literal),
    }
}

/// Direct HTML [`InlineSink`] for Stage 3, with zero `Renderer` / `Arena`
/// overhead.
struct TapeSink<'o> {
    out: &'o mut String,
    raw_html: RawHtml,
    #[cfg(feature = "native-gfm")]
    tagfilter: bool,
}

impl TapeSink<'_> {
    #[inline]
    fn push_filtered(&mut self, literal: &str) {
        match self.raw_html {
            RawHtml::Allow => {}
            RawHtml::Escape => {
                escape_html_dense_into(self.out, literal);
                return;
            }
            RawHtml::Omit => {
                self.out.push_str(RAW_HTML_OMITTED);
                return;
            }
        }
        #[cfg(feature = "native-gfm")]
        if self.tagfilter {
            let bytes = literal.as_bytes();
            let mut start = 0usize;
            while start < bytes.len() {
                let at = crate::scan::find_any(bytes, start, *b"<");
                if at == bytes.len() {
                    self.out.push_str(&literal[start..]);
                    break;
                }
                self.out.push_str(&literal[start..at]);
                let allowed = crate::native_gfm::tagfilter_allows(&bytes[at..]);
                self.out.push_str(if allowed { "<" } else { "&lt;" });
                start = at + 1;
            }
            return;
        }
        self.out.push_str(literal);
    }
}

impl InlineSink for TapeSink<'_> {
    #[inline]
    fn text(&mut self, text: &str) {
        escape_html_into(self.out, text);
    }

    #[cfg(all(
        any(feature = "native-gfm", feature = "stage1"),
        not(target_family = "wasm")
    ))]
    #[inline]
    fn plain_text(&mut self, text: &str) {
        debug_assert!(
            !text
                .as_bytes()
                .iter()
                .any(|&b| matches!(b, b'&' | b'<' | b'>' | b'"')),
            "plain_text called with HTML-special bytes"
        );
        self.out.push_str(text);
    }

    #[inline]
    fn code(&mut self, text: &str) {
        self.out.push_str("<code>");
        crate::basic_html::write_normalized_code_html(self.out, text);
        self.out.push_str("</code>");
    }

    #[inline]
    fn html(&mut self, raw: &str) {
        self.push_filtered(raw);
    }

    #[inline]
    fn soft_break(&mut self) {
        self.out.push('\n');
    }

    #[inline]
    fn hard_break(&mut self) {
        self.out.push_str("<br />\n");
    }

    #[inline]
    fn emph_open(&mut self) {
        self.out.push_str("<em>");
    }

    #[inline]
    fn emph_close(&mut self) {
        self.out.push_str("</em>");
    }

    #[inline]
    fn strong_open(&mut self) {
        self.out.push_str("<strong>");
    }

    #[inline]
    fn strong_close(&mut self) {
        self.out.push_str("</strong>");
    }

    #[cfg(feature = "native-gfm")]
    #[inline]
    fn strike_open(&mut self) {
        self.out.push_str("<del>");
    }

    #[cfg(feature = "native-gfm")]
    #[inline]
    fn strike_close(&mut self) {
        self.out.push_str("</del>");
    }

    #[cfg(feature = "native-gfm")]
    #[inline]
    fn email_link(&mut self, addr: &str, auto_mailto: bool) {
        self.out.push_str("<a href=\"");
        if auto_mailto {
            self.out.push_str("mailto:");
        }
        escape_href_into(self.out, addr);
        self.out.push_str("\">");
        escape_html_into(self.out, addr);
        self.out.push_str("</a>");
    }

    #[inline]
    fn link_open(&mut self, link: &crate::node::LinkData<'_>) {
        self.out.push_str("<a href=\"");
        if !link.url.is_empty() && !is_dangerous_url(&link.url) {
            escape_href_into(self.out, &link.url);
        }
        if let Some(title) = &link.title {
            self.out.push_str("\" title=\"");
            escape_html_into(self.out, title);
        }
        self.out.push_str("\">");
    }

    #[inline]
    fn link_close(&mut self) {
        self.out.push_str("</a>");
    }

    #[inline]
    fn image_open(&mut self, link: &crate::node::LinkData<'_>) {
        self.out.push_str("<img src=\"");
        if !link.url.is_empty() && !is_dangerous_url(&link.url) {
            escape_href_into(self.out, &link.url);
        }
        self.out.push_str("\" alt=\"");
    }

    #[inline]
    fn alt_code(&mut self, text: &str) {
        escape_html_into(self.out, &crate::inline::normalized_code(text));
    }

    #[inline]
    fn alt_space(&mut self) {
        self.out.push(' ');
    }

    #[inline]
    fn image_close(&mut self, link: &crate::node::LinkData<'_>) {
        if let Some(title) = &link.title {
            self.out.push_str("\" title=\"");
            escape_html_into(self.out, title);
        }
        self.out.push_str("\" />");
    }

    fn ext_open(&mut self, _node: &crate::extension::ExtNode) {
        debug_assert!(false, "extension node in stage1 TapeSink");
    }

    fn ext_close(&mut self, _node: &crate::extension::ExtNode) {
        debug_assert!(false, "extension node in stage1 TapeSink");
    }

    fn linked_text(&mut self, text: &str) {
        debug_assert!(false, "linked_text in stage1 TapeSink");
        self.text(text);
    }
}
