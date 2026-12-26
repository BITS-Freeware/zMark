//! Linear Stage-3 tape-to-HTML emitter (zero `Vec<Step>` work stack).
//!
//! Walks the 16-byte POD [`BlockOp`] tape once in document order, tracking
//! list tightness in a `u64` bit register (spilling to `tight_overflow`
//! past depth 64), emitting `LEAF_CLEAN` / `CELL_CLEAN` leaves via direct
//! copy, `LEAF_HTML_ESC_ONLY` / `CELL_HTML_ESC_ONLY` and dense code blocks
//! via `zmark_simd::escape_html_into` (or scalar fallback when `simd` is
//! off), simple whole-leaf constructs (single code spans, emphasis,
//! strong, GFM strikethrough, simple inline links) directly into `out`,
//! and remaining complex leaves through [`InlineSession`] against one
//! shared document-order reference budget using the static
//! `&crate::prepared::PLAIN.dispatch` (zero 1,624 B stack copy).

use std::ops::Range;
use std::sync::Arc;

use crate::basic_html::{RAW_HTML_OMITTED, escape_href_into, escape_html_into, is_dangerous_url};
use crate::extension::{CodeHighlighter, Options, RawHtml};
use crate::inline::{InlineSession, InlineSink, ReferenceBudget};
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

/// Cold-outlined reservation helper so hot tag/text append sites keep
/// `RawVecInner::do_reserve_and_handle` out of the inline budget.
#[cold]
#[inline(never)]
fn reserve_cold(out: &mut String, extra: usize) {
    out.reserve(extra);
}

/// Safe cold-reserve HTML output wrapper for Stage-3 tag and run emission.
struct HtmlBuf<'o>(&'o mut String);

impl<'o> HtmlBuf<'o> {
    #[inline(always)]
    fn new(out: &'o mut String) -> Self {
        Self(out)
    }

    #[inline(always)]
    fn ensure(&mut self, extra: usize) {
        if self.0.capacity() - self.0.len() < extra {
            reserve_cold(self.0, extra);
        }
    }

    /// Appends a short literal HTML tag.
    #[inline(always)]
    fn push_tag_inline(&mut self, tag: &str) {
        self.0.push_str(tag);
    }

    /// Appends a wrapped inline construct (`<open>inner</close>`) with a
    /// single upfront capacity check and shared codegen across code/em/strong/del.
    #[inline(never)]
    fn push_wrapped(&mut self, open: &str, inner: &str, escape: bool, close: &str) {
        let base_need = open
            .len()
            .saturating_add(inner.len())
            .saturating_add(close.len());
        self.ensure(base_need);
        self.0.push_str(open);
        if escape {
            escape_html_fast(self.0, inner);
        } else {
            self.0.push_str(inner);
        }
        self.0.push_str(close);
    }
}

/// Fast HTML escape path routing to `zmark_simd::escape_html_into` when
/// `simd` is enabled on a vector target, and `basic_html::escape_html_into`
/// otherwise.
#[inline(always)]
fn escape_html_fast(out: &mut String, text: &str) {
    #[cfg(feature = "simd")]
    if zmark_simd::VECTORS {
        zmark_simd::escape_html_into(text, out);
        return;
    }
    escape_html_into(out, text);
}

#[inline(always)]
fn push_tag_inline(out: &mut String, tag: &str) {
    HtmlBuf::new(out).push_tag_inline(tag);
}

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
    let (open, inner, escape, close): (&str, &str, bool, &str) = match bytes[0] {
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
            ("<code>", &text[s..e], has_html, "</code>")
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
            let (open, close) = if is_strong {
                ("<strong>", "</strong>")
            } else {
                ("<em>", "</em>")
            };
            (open, inner_str, (flags & BIT_HTML) != 0, close)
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
            (
                "<del>",
                &text[2..len - 2],
                (flags & BIT_HTML) != 0,
                "</del>",
            )
        }
        // Single simple inline link `[label](url)` (GFM autolinks are disabled
        // inside links; only `~` in label matters when `STRIKETHROUGH` is active).
        b'[' if len >= 4 && bytes[len - 1] == b')' => {
            return try_emit_simple_link(text, bytes, has_strike, out);
        }
        _ => return false,
    };
    HtmlBuf::new(out).push_wrapped(open, inner, escape, close);
    true
}

#[inline(never)]
fn try_emit_simple_link(text: &str, bytes: &[u8], has_strike: bool, out: &mut String) -> bool {
    let len = bytes.len();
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
        if b <= 0x20 || b >= 0x7F || matches!(b, b'<' | b'>' | b'(' | b')' | b'\\' | b'&' | b'"') {
            return false;
        }
        if !HREF_DIRECT_SAFE[usize::from(b)] {
            all_href_safe = false;
        }
    }
    let url_str = &text[mid + 2..len - 1];
    let label = &text[1..mid];
    HtmlBuf::new(out).ensure(15 + url_str.len() + label.len());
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
    if !label.is_empty() {
        if (label_flags & BIT_HTML) != 0 {
            escape_html_fast(out, label);
        } else {
            out.push_str(label);
        }
    }
    out.push_str("</a>");
    true
}

/// Dense HTML escape kernel backed by fused `zmark_simd::escape_html_into`
/// when `simd` is enabled, or scalar SWAR fallback otherwise.
#[inline(always)]
fn escape_html_dense_into(out: &mut String, text: &str) {
    escape_html_fast(out, text);
}

/// Overflow-safe upfront output capacity hint for Stage-3 tape emission.
/// Saturates on 32-bit targets (such as `wasm32`) and caps at `isize::MAX`
/// so hostile row counts can never wrap `usize` multiplication or addition.
#[inline]
pub(crate) fn initial_emit_reserve(src_len: usize, table_rows: usize) -> usize {
    let table_reserve = table_rows.saturating_mul(64);
    src_len
        .saturating_add(src_len / 4)
        .saturating_add(table_reserve)
        .saturating_add(64)
        .min(isize::MAX as usize)
}

/// Emits HTML for `scratch.tape` into `out` (which must be empty).
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_tape(
    src: &str,
    options: &Options,
    gfm_mask: GfmMask,
    scratch: &mut TapeScratch,
    inline: &mut InlineSession,
    join: &mut String,
    out: &mut String,
) {
    debug_assert!(out.is_empty());
    #[cfg(feature = "native-gfm")]
    let table_rows = scratch.tables.rows.len();
    #[cfg(not(feature = "native-gfm"))]
    let table_rows = 0usize;
    out.reserve(initial_emit_reserve(src.len(), table_rows));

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
        None,
        &scratch.link_defs,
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
    initial_tight: Option<bool>,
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
        initial_tight,
        link_defs,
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
#[inline(never)]
fn emit_ops_core(
    src: &str,
    options: &Options,
    gfm_mask: GfmMask,
    scratch: &TapeScratch,
    op_range: Range<usize>,
    initial_tight: Option<bool>,
    link_defs: &TapeLinkDefs,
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
    // spilling cleanly into `tight_overflow` past depth 64. Interior depth-1
    // shards of a root list seed bit 0 at depth 1 with the enclosing list's
    // finalized tightness.
    let (mut tight_bits, mut tight_depth, mut tight) = match initial_tight {
        None => (0u64, 0u32, false),
        Some(list_tight) => (u64::from(list_tight), 1u32, list_tight),
    };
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
                push_tag_inline(sink.out, "<blockquote>\n");
                push_tight(&mut tight_bits, &mut tight_depth, tight_overflow, false);
                tight = false;
            }
            OpTag::CloseQuote => {
                cr(sink.out);
                push_tag_inline(sink.out, "</blockquote>\n");
                tight = pop_tight(&mut tight_bits, &mut tight_depth, tight_overflow);
            }
            OpTag::OpenList => {
                cr(sink.out);
                let ordered = (op.flags & LIST_ORDERED) != 0;
                if !ordered {
                    push_tag_inline(sink.out, "<ul>\n");
                } else if (op.flags & LIST_START_OVERFLOW) == 0 && op.extra == 1 {
                    push_tag_inline(sink.out, "<ol>\n");
                } else {
                    emit_ol_start_cold(sink.out, op, list_starts_u64);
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
                    push_tag_inline(sink.out, "</ol>\n");
                } else {
                    push_tag_inline(sink.out, "</ul>\n");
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
                push_tag_inline(sink.out, open_tag);
            }
            OpTag::CloseItem => {
                push_tag_inline(sink.out, "</li>\n");
            }
            OpTag::Paragraph => {
                if !tight {
                    cr(sink.out);
                    push_tag_inline(sink.out, "<p>");
                }
                emit_leaf_content(
                    op,
                    src,
                    line_slices,
                    rebuilt_bits,
                    rebuilt_buf,
                    gfm_mask,
                    link_defs,
                    inline,
                    join,
                    external_budget,
                    &mut sink,
                );
                if !tight {
                    push_tag_inline(sink.out, "</p>\n");
                }
            }
            OpTag::Heading => {
                cr(sink.out);
                let idx = usize::from(op.aux).saturating_sub(1);
                if let Some(&open_tag) = HEADING_OPEN.get(idx) {
                    push_tag_inline(sink.out, open_tag);
                } else {
                    emit_heading_open_cold(sink.out, op.aux);
                }
                emit_leaf_content(
                    op,
                    src,
                    line_slices,
                    rebuilt_bits,
                    rebuilt_buf,
                    gfm_mask,
                    link_defs,
                    inline,
                    join,
                    external_budget,
                    &mut sink,
                );
                if let Some(&close_tag) = HEADING_CLOSE.get(idx) {
                    push_tag_inline(sink.out, close_tag);
                } else {
                    emit_heading_close_cold(sink.out, op.aux);
                }
            }
            OpTag::ThematicBreak => {
                cr(sink.out);
                push_tag_inline(sink.out, "<hr />\n");
            }
            OpTag::CodeBlock => {
                emit_code_block_op(
                    op,
                    src,
                    line_slices,
                    rebuilt_bits,
                    rebuilt_buf,
                    info_slices,
                    info_buf,
                    highlighter,
                    highlight_limit,
                    join,
                    sink.out,
                );
            }
            OpTag::HtmlBlock => {
                emit_html_block_op(
                    op,
                    src,
                    line_slices,
                    rebuilt_bits,
                    rebuilt_buf,
                    raw_html,
                    gfm_mask,
                    join,
                    &mut sink,
                );
            }
            #[cfg(feature = "native-gfm")]
            OpTag::Table => {
                emit_table_op(
                    op,
                    src,
                    tables,
                    gfm_mask,
                    link_defs,
                    inline,
                    external_budget,
                    abort_on_cap,
                    &mut sink,
                );
            }
        }
    }
}

#[cold]
#[inline(never)]
fn emit_ol_start_cold(out: &mut String, op: BlockOp, list_starts_u64: &[u64]) {
    let start: u64 = if (op.flags & LIST_START_OVERFLOW) != 0 {
        list_starts_u64[op.extra as usize]
    } else {
        u64::from(op.extra)
    };
    if start == 1 {
        out.push_str("<ol>\n");
    } else {
        use std::fmt::Write as _;
        let _ = writeln!(out, "<ol start=\"{start}\">");
    }
}

#[cold]
#[inline(never)]
fn emit_heading_open_cold(out: &mut String, level: u16) {
    use std::fmt::Write as _;
    let _ = write!(out, "<h{level}>");
}

#[cold]
#[inline(never)]
fn emit_heading_close_cold(out: &mut String, level: u16) {
    use std::fmt::Write as _;
    let _ = writeln!(out, "</h{level}>");
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn emit_code_block_op(
    op: BlockOp,
    src: &str,
    line_slices: &[super::tape::LineSlice],
    rebuilt_bits: &[u64],
    rebuilt_buf: &str,
    info_slices: &[super::tape::InfoSlice],
    info_buf: &mut String,
    highlighter: Option<&Arc<dyn CodeHighlighter>>,
    highlight_limit: Option<usize>,
    join: &mut String,
    out: &mut String,
) {
    cr(out);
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

    out.push_str("<pre><code");
    let mut language: Option<&str> = None;
    if let Some(info) = info_str {
        if !info.is_empty() {
            out.push_str(" class=\"");
            if !info.starts_with("language-") {
                out.push_str("language-");
            }
            let lang = crate::basic_html::language_word(info);
            escape_html_into(out, lang);
            out.push('"');
            if !lang.is_empty() {
                language = Some(lang);
            }
        }
    }
    out.push('>');

    if (op.flags & OP_FRAGMENTED) == 0 {
        let literal = &src[op.start as usize..op.end as usize];
        emit_code_literal(out, literal, fenced, language, highlighter, highlight_limit);
    } else {
        emit_code_fragmented_cold(
            op,
            src,
            line_slices,
            rebuilt_bits,
            rebuilt_buf,
            fenced,
            language,
            highlighter,
            highlight_limit,
            join,
            out,
        );
    }
    out.push_str("</code></pre>\n");
}

#[allow(clippy::too_many_arguments)]
#[cold]
#[inline(never)]
fn emit_code_fragmented_cold(
    op: BlockOp,
    src: &str,
    line_slices: &[super::tape::LineSlice],
    rebuilt_bits: &[u64],
    rebuilt_buf: &str,
    fenced: bool,
    language: Option<&str>,
    highlighter: Option<&Arc<dyn CodeHighlighter>>,
    highlight_limit: Option<usize>,
    join: &mut String,
    out: &mut String,
) {
    let start = op.start as usize;
    let count = op.end as usize;
    if fenced && highlighter.is_some() && language.is_some() {
        join.clear();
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
        emit_code_literal(out, join, true, language, highlighter, highlight_limit);
    } else {
        for idx in start..start + count {
            let line_str = resolve_slice(src, line_slices, rebuilt_bits, rebuilt_buf, idx);
            escape_html_dense_into(out, line_str);
            out.push('\n');
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[cold]
#[inline(never)]
fn emit_html_block_op(
    op: BlockOp,
    src: &str,
    line_slices: &[super::tape::LineSlice],
    rebuilt_bits: &[u64],
    rebuilt_buf: &str,
    raw_html: RawHtml,
    gfm_mask: GfmMask,
    join: &mut String,
    sink: &mut TapeSink<'_>,
) {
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
                    let line_str = resolve_slice(src, line_slices, rebuilt_bits, rebuilt_buf, idx);
                    escape_html_dense_into(sink.out, line_str);
                    sink.out.push('\n');
                }
            }
            RawHtml::Allow => {
                let start = op.start as usize;
                let count = op.end as usize;
                for idx in start..start + count {
                    let line_str = resolve_slice(src, line_slices, rebuilt_bits, rebuilt_buf, idx);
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
                    let _ = (gfm_mask, &join);
                    sink.out.push_str(line_str);
                    sink.out.push('\n');
                }
            }
        }
    }
    cr(sink.out);
}

/// Overflow-safe per-row output capacity hint for Stage-3 GFM table emission.
/// Saturates on 32-bit targets (such as `wasm32`) and caps at `isize::MAX`
/// so extreme column or cell counts can never overflow `usize` arithmetic.
#[cfg(any(feature = "native-gfm", test))]
#[inline]
fn table_row_reserve_estimate(base: usize, columns: usize, cells: usize) -> usize {
    columns
        .saturating_mul(28)
        .saturating_add(cells.saturating_mul(16))
        .saturating_add(base)
        .min(isize::MAX as usize)
}

#[cfg(feature = "native-gfm")]
#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn emit_table_op(
    op: BlockOp,
    src: &str,
    tables: &super::tape::TapeTables,
    gfm_mask: GfmMask,
    link_defs: &TapeLinkDefs,
    inline: &mut InlineSession,
    external_budget: Option<&dyn ReferenceBudget>,
    abort_on_cap: bool,
    sink: &mut TapeSink<'_>,
) {
    let table = tables.tables[op.start as usize];
    let columns = table.columns as usize;
    let row_start = table.row_start as usize;
    let row_len = table.row_len as usize;

    cr(sink.out);
    let head = tables.rows[row_start];
    let head_start = head.cell_start as usize;
    let head_len = (head.cell_len as usize).min(columns);
    let head_est = table_row_reserve_estimate(32, columns, head_len);
    HtmlBuf::new(sink.out).ensure(head_est);
    push_tag_inline(sink.out, "<table>\n<thead>\n<tr>\n");
    for col in 0..columns {
        if col > 0 {
            sink.out.push('\n');
        }
        push_tag_inline(sink.out, TH_OPEN[tables.align_of(&table, col)]);
        if col < head_len {
            emit_table_cell(
                src,
                tables,
                tables.cells[head_start + col],
                gfm_mask,
                link_defs,
                inline,
                external_budget,
                sink,
            );
            if abort_on_cap && inline.reference_was_capped() {
                return;
            }
        }
        push_tag_inline(sink.out, "</th>");
    }
    if abort_on_cap && inline.reference_was_capped() {
        return;
    }
    push_tag_inline(sink.out, "\n</tr>\n</thead>");
    if row_len > 1 {
        push_tag_inline(sink.out, "\n<tbody>");
        for r in 1..row_len {
            let row = tables.rows[row_start + r];
            let cell_start = row.cell_start as usize;
            let actual = (row.cell_len as usize).min(columns);
            let row_est = table_row_reserve_estimate(16, columns, actual);
            HtmlBuf::new(sink.out).ensure(row_est);
            push_tag_inline(sink.out, "\n<tr>\n");
            for col in 0..actual {
                if col > 0 {
                    sink.out.push('\n');
                }
                push_tag_inline(sink.out, TD_OPEN[tables.align_of(&table, col)]);
                emit_table_cell(
                    src,
                    tables,
                    tables.cells[cell_start + col],
                    gfm_mask,
                    link_defs,
                    inline,
                    external_budget,
                    sink,
                );
                if abort_on_cap && inline.reference_was_capped() {
                    return;
                }
                push_tag_inline(sink.out, "</td>");
            }
            if abort_on_cap && inline.reference_was_capped() {
                return;
            }
            for col in actual..columns {
                if col > 0 {
                    sink.out.push('\n');
                }
                push_tag_inline(sink.out, TD_EMPTY[tables.align_of(&table, col)]);
            }
            push_tag_inline(sink.out, "\n</tr>");
        }
        push_tag_inline(sink.out, "\n</tbody>\n</table>\n");
    } else {
        push_tag_inline(sink.out, "\n</table>\n");
    }
}

#[cfg(feature = "native-gfm")]
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn emit_table_cell(
    src: &str,
    tables: &super::tape::TapeTables,
    cell: super::tape::TapeTableCell,
    gfm_mask: GfmMask,
    link_defs: &TapeLinkDefs,
    inline: &mut InlineSession,
    external_budget: Option<&dyn ReferenceBudget>,
    sink: &mut TapeSink<'_>,
) {
    let text = tables.cell_str(src, cell);
    let inline_gfm = gfm_mask.intersection(GfmMask::INLINE_ANY);
    if (cell.flags & CELL_CLEAN) != 0 {
        sink.out.push_str(text);
    } else if (cell.flags & CELL_HTML_ESC_ONLY) != 0 {
        escape_html_fast(sink.out, text);
    } else if inline_gfm.is_empty() || (cell.flags & CELL_NO_GFM_INLINE) != 0 {
        if !try_emit_simple_leaf(text, GfmMask::NONE, sink.out) {
            crate::inline::render_inlines_with_tape_defs(
                inline,
                text,
                link_defs,
                src,
                &crate::prepared::PLAIN.dispatch,
                external_budget,
                sink,
            );
        }
    } else if !try_emit_simple_leaf(text, inline_gfm, sink.out) {
        crate::inline::render_inlines_native_gfm_with_tape_defs(
            inline,
            text,
            link_defs,
            src,
            inline_gfm,
            external_budget,
            sink,
        );
    }
}

#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn emit_leaf_content(
    op: BlockOp,
    src: &str,
    line_slices: &[super::tape::LineSlice],
    rebuilt_bits: &[u64],
    rebuilt_buf: &str,
    gfm_mask: GfmMask,
    link_defs: &TapeLinkDefs,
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
            emit_fragmented_clean_cold(op, src, line_slices, sink.out);
        }
        return;
    }
    if (op.flags & LEAF_HTML_ESC_ONLY) != 0 {
        if !fragmented {
            escape_html_fast(sink.out, &src[op.start as usize..op.end as usize]);
        } else {
            emit_fragmented_esc_cold(op, src, line_slices, sink.out);
        }
        return;
    }

    emit_leaf_complex(
        op,
        src,
        line_slices,
        rebuilt_bits,
        rebuilt_buf,
        gfm_mask,
        link_defs,
        inline,
        join,
        external_budget,
        sink,
    );
}

#[cold]
#[inline(never)]
fn emit_fragmented_clean_cold(
    op: BlockOp,
    src: &str,
    line_slices: &[super::tape::LineSlice],
    out: &mut String,
) {
    let start = op.start as usize;
    let count = op.end as usize;
    for i in 0..count {
        if i > 0 {
            out.push('\n');
        }
        let sl = line_slices[start + i];
        out.push_str(&src[sl.start as usize..sl.end as usize]);
    }
}

#[cold]
#[inline(never)]
fn emit_fragmented_esc_cold(
    op: BlockOp,
    src: &str,
    line_slices: &[super::tape::LineSlice],
    out: &mut String,
) {
    let start = op.start as usize;
    let count = op.end as usize;
    for i in 0..count {
        if i > 0 {
            out.push('\n');
        }
        let sl = line_slices[start + i];
        escape_html_fast(out, &src[sl.start as usize..sl.end as usize]);
    }
}

#[cold]
#[inline(never)]
fn join_fragmented_leaf_cold<'s>(
    op: BlockOp,
    src: &'s str,
    line_slices: &[super::tape::LineSlice],
    rebuilt_bits: &[u64],
    rebuilt_buf: &'s str,
    join: &'s mut String,
) -> &'s str {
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
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn emit_leaf_complex(
    op: BlockOp,
    src: &str,
    line_slices: &[super::tape::LineSlice],
    rebuilt_bits: &[u64],
    rebuilt_buf: &str,
    gfm_mask: GfmMask,
    link_defs: &TapeLinkDefs,
    inline: &mut InlineSession,
    join: &mut String,
    external_budget: Option<&dyn ReferenceBudget>,
    sink: &mut TapeSink<'_>,
) {
    let text: &str = if (op.flags & OP_FRAGMENTED) == 0 {
        &src[op.start as usize..op.end as usize]
    } else {
        join_fragmented_leaf_cold(op, src, line_slices, rebuilt_bits, rebuilt_buf, join)
    };

    #[cfg(feature = "native-gfm")]
    {
        let inline_gfm = gfm_mask.intersection(GfmMask::INLINE_ANY);
        if !inline_gfm.is_empty() && (op.flags & LEAF_NO_GFM_INLINE) == 0 {
            if !try_emit_simple_leaf(text, inline_gfm, sink.out) {
                crate::inline::render_inlines_native_gfm_with_tape_defs(
                    inline,
                    text,
                    link_defs,
                    src,
                    inline_gfm,
                    external_budget,
                    sink,
                );
            }
            return;
        }
    }
    let _ = gfm_mask;
    if !try_emit_simple_leaf(text, GfmMask::NONE, sink.out) {
        crate::inline::render_inlines_with_tape_defs(
            inline,
            text,
            link_defs,
            src,
            &crate::prepared::PLAIN.dispatch,
            external_budget,
            sink,
        );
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

#[cold]
#[inline(never)]
fn push_tight_overflow_cold(overflow: &mut Vec<bool>, val: bool) {
    overflow.push(val);
}

#[cold]
#[inline(never)]
fn pop_tight_overflow_cold(overflow: &mut Vec<bool>) -> bool {
    overflow.pop();
    *overflow.last().unwrap_or(&false)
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
        push_tight_overflow_cold(overflow, val);
    }
    *depth += 1;
}

#[inline(always)]
fn pop_tight(bits: &mut u64, depth: &mut u32, overflow: &mut Vec<bool>) -> bool {
    *depth = depth.saturating_sub(1);
    if *depth == 0 {
        false
    } else if *depth < 64 {
        (*bits & (1u64 << (*depth - 1))) != 0
    } else if *depth == 64 {
        let _ = pop_tight_overflow_cold(overflow);
        (*bits & (1u64 << 63)) != 0
    } else {
        pop_tight_overflow_cold(overflow)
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
    #[cold]
    #[inline(never)]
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
        escape_html_fast(self.out, text);
    }

    #[cfg(any(feature = "native-gfm", feature = "stage1"))]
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

    #[cfg(feature = "native-gfm")]
    #[inline]
    fn www_link(&mut self, addr: &str) {
        self.out.push_str("<a href=\"http://");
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

#[cfg(test)]
mod tests {
    #[cfg(feature = "native-gfm")]
    #[test]
    fn www_autolink_escaping_and_duplicate_linkdefs_match_tree() {
        use crate::basic_html::render_with;
        use crate::extension::Options;
        use crate::native_gfm::{autolink, strikethrough};
        use crate::parser::parse_with;
        use crate::session::Session;

        let mut opts = Options::new();
        opts.extension(strikethrough());
        opts.extension(autolink());
        let mut session = Session::new();

        let cases = [
            "Visit www.example.com/path?a=1&b=2 and www.example.org/foo'bar now.",
            "Inside image ![www.example.com](https://example.com/a.png) and link [www.example.com](https://example.com).",
            "Strike ~~www.example.com/test~~ and ~a~~b~ plus ~~x~y~~ edge cases.",
            "[dup]: https://first.example.com \"first title\"\n[DUP]: https://second.example.com \"second &amp; title\"\n\nUse [dup] here.\n",
        ];
        // Run twice on the same Session to exercise warm TapeLinkDefs reuse.
        for _ in 0..2 {
            for src in cases {
                let tree = render_with(&parse_with(src, &opts), &opts);
                let fast = session.to_html(src, &opts).expect("to_html");
                assert_eq!(fast, tree, "stage1 inline parity mismatch for {src:?}");
            }
        }
    }

    #[cfg(feature = "native-gfm")]
    #[test]
    fn register_cached_row_masks_1_2_3_blocks_match_tree() {
        use crate::basic_html::render_with;
        use crate::extension::Options;
        use crate::native_gfm::{autolink, strikethrough, tables};
        use crate::parser::parse_with;
        use crate::session::Session;

        // Build rows spanning 1, 2, and 3 64-byte blocks at every alignment
        // offset, with escaped pipes `\|`, intraword `_`, HTML specials,
        // emphasis, strikes, emails, and > 192 B rows (fallback path).
        let mut doc = String::new();
        for pad in [0usize, 1, 15, 31, 47, 61, 62, 63, 64] {
            doc.push_str(&"p".repeat(pad));
            doc.push_str("\n\n");
            doc.push_str("| A | B | C | D |\n| --- | :--- | :---: | ---: |\n");
            // 1-block row (< 64 B)
            doc.push_str("| a_b | *em* | a\"b | plain |\n");
            // 2-block unaligned row (~80 B)
            doc.push_str(
                "| col_one_val | a\\|b | ~~strike~~ | alice@example.com | trailing_extra |\n",
            );
            // 3-block unaligned <= 128 B row (starts near block end, crosses 2 boundaries)
            doc.push_str(
                "| alpha_1234567890 | beta_\"quoted\"_12345 | gamma_a\\|b_12345 | delta_www.example.com_123 |\n",
            );
            // > 192 B row (exceeds 3-word cache -> TileCursor fallback)
            doc.push_str(&format!(
                "| {} | {} | {} | {} |\n\n",
                "x".repeat(60),
                "y_z".repeat(20),
                "a\\|b".repeat(15),
                "alice@example.com"
            ));
        }

        // Test both tables-only (Cm2Mask) and full inline GFM (Gfm4Mask).
        let mut opts_cm2 = Options::new();
        opts_cm2.extension(tables());

        let mut opts_gfm4 = Options::new();
        opts_gfm4.extension(tables());
        opts_gfm4.extension(strikethrough());
        opts_gfm4.extension(autolink());

        let mut session = Session::new();
        for (label, opts) in [("Cm2Mask tables-only", &opts_cm2), ("Gfm4Mask", &opts_gfm4)] {
            let tree = render_with(&parse_with(&doc, opts), opts);
            let fast = session.to_html(&doc, opts).expect("to_html");
            assert_eq!(
                fast, tree,
                "register-cached table row parity mismatch on {label}"
            );
        }
    }

    #[test]
    fn initial_emit_reserve_saturates_without_overflow_on_32bit_bounds() {
        assert_eq!(super::initial_emit_reserve(0, 0), 64);
        assert_eq!(super::initial_emit_reserve(1024, 10), 1024 + 256 + 640 + 64);
        // Hostile row count that would overflow `rows * 64` on 32-bit wasm32.
        let overflow_rows = (u32::MAX as usize) / 64 + 1;
        let capped = super::initial_emit_reserve(1024, overflow_rows);
        assert!(capped <= isize::MAX as usize);
        assert_eq!(
            super::initial_emit_reserve(usize::MAX, usize::MAX),
            isize::MAX as usize
        );
    }

    #[test]
    fn table_row_reserve_estimate_saturates_without_overflow() {
        assert_eq!(super::table_row_reserve_estimate(32, 0, 0), 32);
        assert_eq!(
            super::table_row_reserve_estimate(32, 4, 4),
            32 + 4 * 28 + 4 * 16
        );
        assert_eq!(
            super::table_row_reserve_estimate(16, 4, 2),
            16 + 4 * 28 + 2 * 16
        );

        // `200_000_000 * 28` exceeds `u32::MAX` on 32-bit targets (wasm32)
        // while staying within `isize::MAX` on 64-bit targets.
        let wide = super::table_row_reserve_estimate(32, 200_000_000, 200_000_000);
        assert!(wide <= isize::MAX as usize);
        let wide_body = super::table_row_reserve_estimate(16, 200_000_000, 0);
        assert!(wide_body <= isize::MAX as usize);

        // Saturates cleanly without overflow panic on both 32-bit and 64-bit `usize`.
        let overflow_cols = (usize::MAX / 28).saturating_add(1);
        assert_eq!(
            super::table_row_reserve_estimate(32, overflow_cols, 0),
            isize::MAX as usize
        );
        assert_eq!(
            super::table_row_reserve_estimate(32, usize::MAX, usize::MAX),
            isize::MAX as usize
        );
        assert_eq!(
            super::table_row_reserve_estimate(usize::MAX, 1, 1),
            isize::MAX as usize
        );
    }
}
