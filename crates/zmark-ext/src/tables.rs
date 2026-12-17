//! GFM tables.
//!
//! The semantics follow the reference implementation: a header row and
//! a delimiter row turn the open paragraph into a table; the header is
//! the paragraph's last row-shaped line, any earlier lines stay a
//! paragraph in front of it; every later line that no built-in block
//! start claims joins the table as a body row. Cells split on
//! unescaped pipes, are trimmed, and are padded to or cut at the
//! delimiter row's column count. The renderer wraps the header in
//! `thead` and the body in `tbody`, marks header cells `th`, and
//! carries each column's alignment as an `align` attribute, which is
//! what the GFM specification examples and the reference implementation
//! in their default configuration emit.
//!
//! Padding is bounded: once a table has padded more cells than
//! [`padding_limit`] allows for the bytes it has read, it takes no more
//! rows, and the next line starts whatever block it would outside a
//! table, as the reference does at its own limit (decision 0070). A
//! wide header over many one-cell rows would otherwise render
//! rows x columns cells from rows + columns bytes.

use std::borrow::Cow;
use std::sync::Arc;
use zmark_core::extension::{
    AttrValue, BlockContinueCtx, BlockStartCtx, CloseCtx, ContinueOutcome, ExtNode, Extension,
    KindDecl, Name, StartContainer, StreamNode,
};
use zmark_core::node::Node;
use zmark_core::span::Span;

/// GFM tables: pipe tables with an optional per-column alignment.
#[derive(Debug)]
pub struct Tables;

impl Tables {
    /// The table kind's name.
    pub const KIND: &'static str = "table";
    const KIND_ROW: &'static str = "table_row";
    const KIND_CELL: &'static str = "table_cell";

    /// Tables as a shared extension value.
    #[must_use]
    pub fn extension() -> Arc<dyn Extension> {
        Arc::new(Tables)
    }
}

/// A column's alignment from its delimiter cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Center,
    Right,
}

impl Align {
    fn as_str(self) -> &'static str {
        match self {
            Align::Left => "left",
            Align::Center => "center",
            Align::Right => "right",
        }
    }

    /// The alignment a delimiter cell describes: colons at the cell's
    /// edges, as the reference reads them.
    fn from_cell(cell: &str) -> Option<Align> {
        let bytes = cell.as_bytes();
        let left = bytes.first() == Some(&b':');
        let right = bytes.last() == Some(&b':');
        match (left, right) {
            (true, true) => Some(Align::Center),
            (true, false) => Some(Align::Left),
            (false, true) => Some(Align::Right),
            (false, false) => None,
        }
    }
}

/// The most empty cells one table ever pads: cmark-gfm's
/// `MAX_AUTOCOMPLETED_CELLS`, so a table the reference cuts short is cut
/// at the same row.
pub const MAX_PADDED_CELLS: usize = 0x8_0000;

/// Padding any table may use, however few bytes it has: enough for every
/// table a person writes (a 100-column header over 160 one-cell rows).
pub const PADDING_FLOOR: usize = 0x4000;

/// Empty cells a table may pad per byte of its own rows beyond the floor.
pub const PADDING_PER_BYTE: usize = 32;

/// How many empty cells a table that has read `bytes` of rows (header
/// and delimiter rows included) may have padded and still take another
/// row (decision 0070).
///
/// The limit depends on the table alone, so tables stay block-local and
/// an incremental update stays exact, and it keeps all padding linear in
/// the input. Every column costs a byte in the header row and two in the
/// delimiter row, and every row at least two bytes with its line ending,
/// so a table of `b` bytes pads at most `b² / 6` cells. Where the floor
/// is the larger term, that caps its padding at `√(PADDING_FLOOR / 6)`,
/// under 53 cells per byte; elsewhere `PADDING_PER_BYTE` does. A
/// document of n bytes therefore pads fewer than 53n cells however its
/// tables are arranged, where unbounded tables pad up to n² / 6.
#[must_use]
pub fn padding_limit(bytes: usize) -> usize {
    PADDING_FLOOR
        .max(PADDING_PER_BYTE.saturating_mul(bytes))
        .min(MAX_PADDED_CELLS)
}

/// The open table's parsing state: its column count, each column's
/// alignment, one entry per column, the empty cells added so far, and
/// the bytes of its rows.
#[derive(Debug, Default)]
struct TableState {
    columns: usize,
    aligns: Vec<Option<Align>>,
    padded: usize,
    bytes: usize,
    /// The row `try_continue` scanned to decide that the table goes on,
    /// with the line's address and length, so `try_row` on the same
    /// line takes it instead of scanning the line again.
    scanned: Option<(usize, usize, Vec<Cell>)>,
}

impl Extension for Tables {
    fn incremental(&self) -> zmark_core::extension::Incremental {
        // Each block parses from its own lines: nothing carries between
        // blocks, and there is no post-processing pass.
        zmark_core::extension::Incremental::BlockLocal
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        // What a delimiter row can begin with: a pipe, a colon, a
        // hyphen, or one of the two scanner spaces the line's own
        // indentation does not take. A row of an open table can begin
        // with anything; the table is then the innermost block, where
        // every line reaches the hook.
        Some(b"|:-\x0b\x0c")
    }

    fn name(&self) -> &str {
        "tables"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![
            KindDecl {
                kind: Self::KIND.to_owned(),
                container: true,
                inline_text: false,
                attrs: vec!["aligns".to_owned()],
            },
            KindDecl {
                kind: Self::KIND_ROW.to_owned(),
                container: true,
                inline_text: false,
                attrs: vec!["head".to_owned()],
            },
            KindDecl {
                kind: Self::KIND_CELL.to_owned(),
                container: true,
                inline_text: true,
                attrs: vec!["head".to_owned(), "align".to_owned()],
            },
        ]
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        if ctx.indented() {
            return;
        }
        match ctx.container() {
            StartContainer::Paragraph => self.try_header(ctx),
            StartContainer::Extension(index) if index == ctx.extension() => self.try_row(ctx),
            _ => {}
        }
    }

    fn try_continue(&self, ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        // The table continues on any line that parses as a row with at
        // least one cell; a blank line or anything else closes it, and
        // so does padding past the limit, checked before the row as the
        // reference checks it.
        let line = ctx.line();
        let key = (line.as_ptr() as usize, line.len());
        let Some(state) = ctx.state::<TableState>() else {
            return ContinueOutcome::Close;
        };
        if state.padded > padding_limit(state.bytes) {
            return ContinueOutcome::Close;
        }
        let line = ctx.line();
        match scan_row(line) {
            Some((cells, _)) => {
                if let Some(state) = ctx.state::<TableState>() {
                    state.scanned = Some((key.0, key.1, cells));
                }
                ContinueOutcome::Continue
            }
            None => ContinueOutcome::Close,
        }
    }

    fn close(&self, state: &mut dyn std::any::Any, ctx: &mut CloseCtx<'_, '_>) {
        // The columns' alignments travel on the table node for
        // renderers beyond this one.
        let state = match state.downcast_ref::<TableState>() {
            Some(state) => state,
            None => return,
        };
        if state.columns == 0 {
            return;
        }
        let joined: Vec<&str> = (0..state.columns)
            .map(
                |index| match state.aligns.get(index).and_then(|align| *align) {
                    Some(align) => align.as_str(),
                    None => "",
                },
            )
            .collect();
        if let Node::Extension(ext) = ctx.arena.kind(ctx.node) {
            let mut attrs = ext.attrs.clone();
            attrs.push((
                Name::from_static("aligns"),
                AttrValue::Str(joined.join(",")),
            ));
            ctx.arena.set_kind(
                ctx.node,
                Node::Extension(Box::new(ExtNode {
                    kind: ext.kind.clone(),
                    attrs,
                })),
            );
        }
    }

    // Tables stream: every cell writes straight into the output, where
    // collecting each cell's and each row's HTML first copied every
    // byte twice more (decision 0076).
    fn stream_kinds(&self) -> Vec<String> {
        vec![
            Self::KIND.to_owned(),
            Self::KIND_ROW.to_owned(),
            Self::KIND_CELL.to_owned(),
        ]
    }

    fn render_open(&self, node: StreamNode<'_>, out: &mut String) {
        match node.node().kind.as_str() {
            Self::KIND => out.push_str("<table>\n"),
            Self::KIND_ROW => {
                if is_head(node.node()) {
                    out.push_str("<thead>\n");
                } else if node.previous().is_none_or(|row| is_head_row(&node, row)) {
                    // The first body row opens the body.
                    out.push_str("\n<tbody>\n");
                } else {
                    out.push('\n');
                }
                out.push_str("<tr>\n");
            }
            Self::KIND_CELL => {
                if node.previous().is_some() {
                    out.push('\n');
                }
                out.push('<');
                out.push_str(cell_tag(node.node()));
                if let Some((_, AttrValue::Str(align))) =
                    node.node().attrs.iter().find(|(name, _)| name == "align")
                {
                    out.push_str(" align=\"");
                    out.push_str(align);
                    out.push('"');
                }
                out.push('>');
            }
            _ => {}
        }
    }

    fn render_close(&self, node: StreamNode<'_>, out: &mut String) {
        match node.node().kind.as_str() {
            Self::KIND => {
                // The body is open when the last row is a body row.
                if node
                    .last_child()
                    .is_some_and(|row| !is_head_row(&node, row))
                {
                    out.push_str("\n</tbody>\n");
                } else {
                    out.push('\n');
                }
                out.push_str("</table>\n");
            }
            Self::KIND_ROW => {
                out.push_str("\n</tr>");
                if is_head(node.node()) {
                    out.push_str("\n</thead>");
                }
            }
            Self::KIND_CELL => {
                out.push_str("</");
                out.push_str(cell_tag(node.node()));
                out.push('>');
            }
            _ => {}
        }
    }
}

impl Tables {
    /// The paragraph-to-table conversion: the current line is the
    /// delimiter row, the paragraph's last row-shaped line the header.
    fn try_header(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        let line = ctx.line();
        // The line must be a complete delimiter row; a non-matching
        // line does not spend the paragraph's one chance.
        if !scan_delimiter_row(line) {
            return;
        }
        let Some((delim_cells, _)) = scan_row(line) else {
            return;
        };
        let Some(text) = ctx.paragraph_text() else {
            return;
        };
        let text = text.to_owned();
        // The header row is the paragraph's last row-shaped line;
        // scanning the whole accumulated text rewinds to it and
        // reports where it begins.
        let Some((header_cells, pre_len)) = scan_row(text.as_bytes()) else {
            ctx.visit_paragraph();
            return;
        };
        if header_cells.len() != delim_cells.len() {
            ctx.visit_paragraph();
            return;
        }
        let aligns: Vec<Option<Align>> = delim_cells
            .iter()
            .map(|cell| Align::from_cell(&cell.text))
            .collect();
        // The header's spans come from the paragraph's line anchors,
        // which the conversion below consumes.
        let header_end = text.len();
        let row_span = ctx
            .paragraph_span(pre_len, header_end)
            .unwrap_or_else(|| Span::empty(0));
        let cell_spans: Vec<Span> = header_cells
            .iter()
            .map(|cell| {
                ctx.paragraph_span(cell.start, cell.end.min(header_end))
                    .unwrap_or(row_span)
            })
            .collect();
        // Each header text byte's source offset, through the paragraph's
        // line anchors, before the
        // conversion consumes them.
        let header_offsets: Vec<Vec<usize>> = header_cells
            .iter()
            .map(|cell| {
                cell.offsets()
                    .into_iter()
                    .filter_map(|at| ctx.paragraph_span(at, at + 1).map(|span| span.start))
                    .collect()
            })
            .collect();
        let table = ctx.convert_paragraph(
            Name::from_static(Self::KIND),
            pre_len,
            Box::new(TableState {
                columns: delim_cells.len(),
                aligns: aligns.clone(),
                padded: 0,
                // Both rows, each with its line ending.
                bytes: text[pre_len..].trim_end_matches(['\n', '\r']).len() + line.len() + 2,
                scanned: None,
            }),
        );
        // The header row and its cells join the table node.
        let mut cell_ids = Vec::with_capacity(header_cells.len());
        let arena = ctx.arena();
        let row = arena.alloc(
            Node::Extension(Box::new(ExtNode {
                kind: Name::from_static(Self::KIND_ROW),
                attrs: vec![(Name::from_static("head"), AttrValue::Str("true".to_owned()))],
            })),
            row_span,
        );
        arena.push_child(table, row);
        for (index, cell) in header_cells.iter().enumerate() {
            let span = cell_spans[index];
            let mut attrs = vec![(Name::from_static("head"), AttrValue::Str("true".to_owned()))];
            if let Some(align) = aligns.get(index).and_then(|align| *align) {
                attrs.push((
                    Name::from_static("align"),
                    AttrValue::Str(align.as_str().to_owned()),
                ));
            }
            let cell_id = arena.alloc(
                Node::Extension(Box::new(ExtNode {
                    kind: Name::from_static(Self::KIND_CELL),
                    attrs,
                })),
                span,
            );
            arena.push_child(row, cell_id);
            let text_id = arena.alloc(Node::Text(Cow::Owned(cell.text.clone())), span);
            arena.push_child(cell_id, text_id);
            cell_ids.push(cell_id);
        }
        for ((cell_id, offsets), cell) in
            cell_ids.into_iter().zip(header_offsets).zip(&header_cells)
        {
            // Every byte maps while the paragraph is open; a partial map
            // would misplace the rest, so it falls back to the linear one.
            if offsets.len() == cell.text.len() {
                ctx.set_text_offsets(cell_id, offsets);
            }
        }
    }

    /// A body row: the open table's continuation.
    fn try_row(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        let line = ctx.line();
        let key = (line.as_ptr() as usize, line.len());
        let line_len = line.len();
        let Some(table) = ctx.open_node() else {
            return;
        };
        // The row `try_continue` scanned on this line, or a fresh scan.
        let scanned = ctx
            .state::<TableState>()
            .and_then(|state| state.scanned.take())
            .filter(|&(at, len, _)| (at, len) == key)
            .map(|(_, _, cells)| cells);
        let Some(cells) = scanned.or_else(|| scan_row(ctx.line()).map(|(cells, _)| cells)) else {
            return;
        };
        let Some(state) = ctx.state::<TableState>() else {
            return;
        };
        let aligns = std::mem::take(&mut state.aligns);
        let columns = aligns.len();
        state.padded += columns.saturating_sub(cells.len());
        state.bytes += line_len + 1;
        // Positions in the line map to the source through the parser's
        // map: a NUL in the line was replaced with three bytes.
        let source = ctx.line_source_offsets();
        let row_span = Span::new(source[0], source[source.len() - 1]);
        // Offsets rise by at most one per byte and stay put across a
        // replaced NUL, so a line as long as its span is the source as
        // it stands: a cell without escapes then maps linearly from its
        // span's start and needs no offsets of its own.
        let verbatim = row_span.len() == source.len() - 1;
        let arena = ctx.arena();
        let row = arena.alloc(
            Node::Extension(Box::new(ExtNode {
                kind: Name::from_static(Self::KIND_ROW),
                attrs: Vec::new(),
            })),
            row_span,
        );
        arena.push_child(table, row);
        // The row's cells interleave with their text in the arena's child
        // lists; room for all of them up front keeps the row's list from
        // moving as the cells' lists open after it.
        arena.reserve_children(row, columns);
        // Extra cells are dropped, missing cells padded empty.
        let mut cell_offsets = Vec::with_capacity(columns);
        let mut cells = cells.into_iter();
        for index in 0..columns {
            // A padded cell sits, empty, at the row's end.
            let cell = cells.next();
            let span = match &cell {
                Some(cell) => Span::new(source[cell.start], source[cell.end]),
                None => Span::empty(row_span.end),
            };
            let mut attrs = Vec::new();
            if let Some(align) = aligns.get(index).and_then(|align| *align) {
                attrs.push((
                    Name::from_static("align"),
                    AttrValue::Str(align.as_str().to_owned()),
                ));
            }
            let cell_id = arena.alloc(
                Node::Extension(Box::new(ExtNode {
                    kind: Name::from_static(Self::KIND_CELL),
                    attrs,
                })),
                span,
            );
            arena.push_child(row, cell_id);
            let (content, offsets) = match cell {
                Some(cell) if verbatim && cell.offsets.is_none() => (cell.text, None),
                Some(cell) => {
                    let offsets = cell.offsets();
                    (cell.text, Some(offsets))
                }
                None => (String::new(), None),
            };
            let text_id = arena.alloc(Node::Text(Cow::Owned(content)), span);
            arena.push_child(cell_id, text_id);
            if let Some(mut offsets) = offsets {
                for at in &mut offsets {
                    *at = source[*at];
                }
                cell_offsets.push((cell_id, offsets));
            }
        }
        for (cell_id, offsets) in cell_offsets {
            ctx.set_text_offsets(cell_id, offsets);
        }
        if let Some(state) = ctx.state::<TableState>() {
            state.aligns = aligns;
        }
        ctx.absorb_line();
    }
}

/// The scanner space set: the reference `ext_scanners`' `spacechar`,
/// which is space, tab, vertical tab and form feed.
fn is_scanner_space(byte: Option<&u8>) -> bool {
    matches!(
        byte,
        Some(b' ') | Some(b'\t') | Some(b'\x0b') | Some(b'\x0c')
    )
}

/// The cell-trim set: the reference's `cmark_isspace`, which for cells
/// comes down to spaces and tabs.
fn is_trim_space(byte: u8) -> bool {
    byte == b' ' || byte == b'\t'
}

/// Builds a cell's text from its raw bytes less the `lead` and `trail`
/// spaces and tabs around it, with `\|` unescaped to `|`. Returns
/// the text and, when an escape was unescaped, for each of its bytes
/// the byte's index in `raw` plus `base`; without one, the text is the
/// trimmed bytes as they stand and the offsets run on from its start.
/// Trimming first gives the same text as unescaping first: the
/// trimmed spaces and tabs are never half of an escape.
fn cell_text(raw: &[u8], base: usize, lead: usize, trail: usize) -> (String, Option<Vec<usize>>) {
    let start = lead;
    let end = (raw.len() - trail).max(start);
    let trimmed = &raw[start..end];
    if !trimmed.windows(2).any(|pair| pair == b"\\|") {
        return (utf8(trimmed.to_vec()), None);
    }
    let mut bytes = Vec::with_capacity(trimmed.len());
    let mut offsets = Vec::with_capacity(trimmed.len());
    let mut index = 0;
    while index < trimmed.len() {
        if trimmed[index] == b'\\' && trimmed.get(index + 1) == Some(&b'|') {
            index += 1;
        }
        bytes.push(trimmed[index]);
        offsets.push(base + start + index);
        index += 1;
    }
    (utf8(bytes), Some(offsets))
}

/// A cell's bytes as text. The row is a slice of a `str` cut at ASCII
/// bytes, so they are UTF-8; a lossy conversion only guards the
/// impossible case.
fn utf8(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes)
        .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
}

/// The delimiter row's shape: an optional leading pipe, one or more
/// `:?-+:?` markers separated by single pipes, an optional trailing
/// pipe, then spaces to the line's end.
fn scan_delimiter_row(input: &[u8]) -> bool {
    let mut index = usize::from(input.first() == Some(&b'|'));
    if !marker_at(input, &mut index) {
        return false;
    }
    while input.get(index) == Some(&b'|') {
        let mut after = index + 1;
        if !marker_at(input, &mut after) {
            // The pipe may be the optional trailing pipe.
            after = index + 1;
            while is_scanner_space(input.get(after)) {
                after += 1;
            }
            return after == input.len();
        }
        index = after;
    }
    // A marker takes the spaces after it, so the row ends right here.
    index == input.len()
}

/// One `spacechar* [:]? [-]+ [:]? spacechar*` marker at `index`.
fn marker_at(input: &[u8], index: &mut usize) -> bool {
    let len = input.len();
    while is_scanner_space(input.get(*index)) {
        *index += 1;
    }
    if input.get(*index) == Some(&b':') {
        *index += 1;
    }
    let dash_start = *index;
    while input.get(*index) == Some(&b'-') {
        *index += 1;
    }
    if *index == dash_start {
        return false;
    }
    if input.get(*index) == Some(&b':') {
        *index += 1;
    }
    while is_scanner_space(input.get(*index)) {
        *index += 1;
    }
    *index <= len
}

/// A pipe followed by spaces: the reference's `scan_table_cell_end`.
fn scan_cell_end(input: &[u8], offset: usize) -> usize {
    if input.get(offset) != Some(&b'|') {
        return 0;
    }
    let mut end = offset + 1;
    while is_scanner_space(input.get(end)) {
        end += 1;
    }
    end - offset
}

/// A run of cell characters: everything but pipes and line ends, with
/// backslash escapes as single units. The reference's
/// `scan_table_cell`.
fn scan_cell(input: &[u8], offset: usize) -> usize {
    let mut end = offset;
    while let Some(&byte) = input.get(end) {
        if byte == b'|' || byte == b'\n' || byte == b'\r' {
            break;
        }
        if byte == b'\\' && matches!(input.get(end + 1), Some(b'|')) {
            end += 2;
        } else {
            end += 1;
        }
    }
    end - offset
}

/// A line end: the reference's `scan_table_row_end`, whose match
/// includes the newline byte itself. The spaces and the carriage
/// return its pattern allows before the newline never reach it here: a
/// cell's content runs to the line end, a pipe takes the spaces after
/// it, and the parser joins a paragraph's lines with line feeds alone.
/// At the input's true end, which stands in for a missing terminator,
/// nothing matches.
fn scan_row_end(input: &[u8], offset: usize) -> usize {
    usize::from(input.get(offset) == Some(&b'\n'))
}

/// One scanned cell: its text, trimmed and with `\|` unescaped, and
/// the trimmed content's byte range in the scanned input.
#[derive(Debug)]
struct Cell {
    text: String,
    /// The input index of each byte of `text`, when an unescaped pipe
    /// broke the run; `None` when the text is the input from `start`
    /// to `end` as it stands.
    offsets: Option<Vec<usize>>,
    start: usize,
    end: usize,
}

impl Cell {
    /// The input index of each byte of the cell's text.
    fn offsets(&self) -> Vec<usize> {
        match &self.offsets {
            Some(offsets) => offsets.clone(),
            None => (self.start..self.end).collect(),
        }
    }
}

/// Scans a row out of `input`, the reference's `row_from_string`.
///
/// A row ends at a pipe-less cell's end or at the input's end. A row
/// end in the middle of the input belongs to an earlier line of the
/// paragraph; the scan then restarts after it, so the returned cells
/// are the input's last row-shaped line and the offset just before it.
/// Returns the cells, trimmed, and that offset.
fn scan_row(input: &[u8]) -> Option<(Vec<Cell>, usize)> {
    let len = input.len();
    let mut offset = scan_cell_end(input, 0);
    let mut cells: Vec<Cell> = Vec::new();
    let mut paragraph_offset = 0;
    let mut expect_more = true;
    while offset < len && expect_more {
        let cell_matched = scan_cell(input, offset);
        let pipe_matched = scan_cell_end(input, offset + cell_matched);
        if cell_matched > 0 || pipe_matched > 0 {
            // Either cell content or an empty cell with its pipe.
            let raw = &input[offset..offset + cell_matched];
            let lead = raw.iter().take_while(|&&byte| is_trim_space(byte)).count();
            let trail = raw[lead..]
                .iter()
                .rev()
                .take_while(|&&byte| is_trim_space(byte))
                .count();
            let (text, offsets) = cell_text(raw, offset, lead, trail);
            cells.push(Cell {
                text,
                offsets,
                start: offset + lead,
                end: offset + cell_matched - trail,
            });
        }
        offset += cell_matched + pipe_matched;
        if pipe_matched > 0 {
            expect_more = true;
        } else {
            let row_end = scan_row_end(input, offset);
            offset += row_end;
            if row_end > 0 && offset != len {
                // An earlier line's end: restart after it.
                paragraph_offset = offset;
                cells.clear();
                offset += scan_cell_end(input, offset);
            } else {
                expect_more = false;
            }
        }
    }
    if offset != len || cells.is_empty() {
        return None;
    }
    Some((cells, paragraph_offset))
}

/// Whether a row or cell node is in the header row.
fn is_head(node: &ExtNode) -> bool {
    node.attrs.iter().any(|(name, value)| {
        name == "head" && matches!(value, AttrValue::Str(text) if text == "true")
    })
}

/// Whether `row`, a child of the streamed node's table or a sibling of
/// the streamed row, is the header row.
fn is_head_row(node: &StreamNode<'_>, row: zmark_core::arena::NodeId) -> bool {
    match node.arena().kind(row) {
        Node::Extension(ext) => ext.kind == Tables::KIND_ROW && is_head(ext),
        _ => false,
    }
}

/// A cell's tag: `th` in the header row, `td` in the body.
fn cell_tag(node: &ExtNode) -> &'static str {
    if is_head(node) { "th" } else { "td" }
}
