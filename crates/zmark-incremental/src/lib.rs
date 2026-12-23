//! Incremental reparsing for editor use.
//!
//! An editor re-renders on every keystroke, but almost every keystroke
//! changes one block of a document whose other blocks are identical.
//! This crate turns a previous parse and the new source into a new
//! parse that reuses the unchanged blocks, per decision 0045: the
//! blocks before and after the edit are mounted structurally from the
//! previous arena (the tail once a hard block boundary follows the
//! edit), the edit window between them is reparsed through the core's
//! fragment parser, and what genuinely depends on the whole document —
//! link reference definitions, broken-reference problems — is
//! re-derived from the parts.
//!
//! The full parse is the oracle: [`Editor::update`] falls back to it
//! whenever the region choice cannot be proven safe, and the
//! differential corpus in `tests/` compares every incremental result
//! against `parse_with` node for node.
//!
//! ## Extensions
//!
//! Each registered extension declares how an update may treat it
//! ([`Incremental`], decision 0050). The fast path runs only when
//! every extension declares a block-local class, and no
//! [`Incremental::BlockLocalPass`] extension is registered after an
//! [`Incremental::WholeTreePass`] one. The update then signals
//! `begin_parse` before each fragment parse, runs the block-local
//! post-processing passes over the reparsed window, and runs the
//! whole-tree passes again over the assembled document, in
//! registration order. A whole-tree pass that records a problem makes
//! the update take the full parse.
//!
//! A registered front matter delimiter adds one rule: an update whose
//! window would start at the document's first byte, or whose previous
//! document claimed no prologue although the new source starts with a
//! delimiter, takes the full parse. A prologue's closer is searched
//! for across the whole document, so no window can decide it.
//!
//! ## When the fast path runs
//!
//! Every guard must hold, or the update is a full parse (which is
//! value-identical by construction):
//!
//! * the extensions allow it (above);
//! * the line diff finds at most one region — a multi-site edit is
//!   not split into regions yet;
//! * the byte-identical prefix check passes — everything before the
//!   first changed block is the same in both sources;
//! * every link reference definition of the previous document lies
//!   inside the prefix, so no prefix reference can have resolved
//!   against a definition inside the reparsed region, and the copied
//!   tail cannot carry definitions either;
//! * the bytes before the first reparsed block, when the reparse
//!   starts at the document's first block, are whole blank lines —
//!   anything else there is outside every block and takes the full
//!   parse;
//! * the boundary is hard: the window starts at the beginning of the
//!   document, or after a blank line that follows a block which cannot
//!   continue across one. A
//!   list, an indented code block or an extension block before the
//!   window is not such a block, so the window starts at that block
//!   instead, as many blocks back as it takes;
//! * the reparse window defines no link reference definitions, and it
//!   holds no `[` at all unless the previous document defines none:
//!   either way no reference anywhere can resolve differently than in
//!   the copy it replaces.
//!
//! ## The reparse window and the copied tail
//!
//! The window starts at the first changed top-level block. Its end is
//! chosen among the block boundaries after the region: the first one
//! where both sources end the boundary with a blank line, the block
//! before it in the previous document tolerates a following blank
//! line, and the window, parsed together with the first line of the
//! block after the boundary, has that line start a new top-level
//! block after a window block that nothing can join across a blank
//! line (no list, no unfenced code, no extension block). That check
//! is what proves every block in the window closed: a block still
//! open at the window's end — an unclosed fence, an HTML comment —
//! absorbs the line instead. A window that ends at such a boundary lets everything from
//! the boundary on mount from the previous arena with every span
//! shifted by one delta — the common suffix of the line diff is
//! byte-identical, so the mounted values are the ones a full parse
//! would produce. When no boundary qualifies, the window runs to
//! end-of-document and the tail is empty.

#![forbid(unsafe_code)]

use std::borrow::Cow;
use zmark_core::arena::{Arena, NodeId};
use zmark_core::extension::{Incremental, Options, TreeCtx, WindowCtx};

use zmark_core::node::{
    CodeBlockData, HtmlBlockData, LinkData, LinkDef, LinkRef, Node, SpannedDef,
};
use zmark_core::parser::{Document, parse_with};
use zmark_core::problems::Problem;
use zmark_core::span::Span;

/// Metadata for one top-level block, kept between updates.
#[derive(Debug, Clone, Copy)]
struct BlockMeta {
    /// The block's span in the source its document was parsed from.
    span: Span,
    /// The block's root node in that document's arena. Valid as long
    /// as the caller keeps the document alive — the update API takes
    /// the previous document by reference, so the borrow is checked.
    root: NodeId,
    /// Whether the block may continue across a blank line (a list, an
    /// extension block) or holds blank lines (an unfenced code block):
    /// a reparse must not start right after such a block.
    tail_continues: bool,
    /// Whether the block is a front matter prologue.
    prologue: bool,
    /// Whether the block is a paragraph.
    paragraph: bool,
}

/// The checkpoint: per-top-level-block metadata for the next update.
/// Cheap to build (one walk of the root's children) and cheap to
/// carry (plain data, no node copies).
#[derive(Debug, Clone)]
struct Checkpoint {
    /// The top-level blocks in document order.
    blocks: Vec<BlockMeta>,
}

/// How the registered extensions take part in an update.
struct Plan {
    /// The extensions whose post-processing pass runs over the window,
    /// by registration index.
    window_passes: Vec<usize>,
    /// The extensions whose post-processing pass runs again over the
    /// assembled document, by registration index.
    whole_passes: Vec<usize>,
    /// The [`Incremental::DocumentPass`] extensions among them, whose
    /// problems the update re-derives.
    document_passes: Vec<usize>,
    /// The front matter delimiters the extensions claim.
    delimiters: Vec<String>,
    /// Whether an extension's block may take the closed paragraph
    /// before it into itself.
    reaches_back: bool,
}

impl Plan {
    /// The plan for `options`, or `None` when an extension requires
    /// the full parse.
    fn of(options: &Options) -> Option<Plan> {
        let mut plan = Plan {
            window_passes: Vec::new(),
            whole_passes: Vec::new(),
            document_passes: Vec::new(),
            delimiters: Vec::new(),
            reaches_back: false,
        };
        for (index, extension) in options.extensions().iter().enumerate() {
            match extension.incremental() {
                Incremental::FullParse => return None,
                Incremental::BlockLocal => {}
                Incremental::BlockLocalPass => {
                    // A window pass after a whole-tree pass would see
                    // the whole-tree pass's output in a full parse but
                    // not in the window.
                    if !plan.whole_passes.is_empty() {
                        return None;
                    }
                    plan.window_passes.push(index);
                }
                Incremental::WholeTreePass => plan.whole_passes.push(index),
                Incremental::DocumentPass => {
                    // A whole-tree pass before it would read what the
                    // previous run of this one wrote to the copied
                    // blocks.
                    if plan.whole_passes.len() != plan.document_passes.len() {
                        return None;
                    }
                    plan.whole_passes.push(index);
                    plan.document_passes.push(index);
                }
                // A class this engine does not know promises nothing
                // it can rely on.
                _ => return None,
            }
            if let Some(delimiter) = extension.front_matter_delimiter() {
                plan.delimiters.push(delimiter.to_owned());
            }
            plan.reaches_back |= extension.takes_preceding_paragraph();
        }
        Some(plan)
    }

    /// Whether `source` starts with one of the front matter delimiters,
    /// after an optional byte order mark: a prologue could begin there.
    fn could_open_prologue(&self, source: &str) -> bool {
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        self.delimiters
            .iter()
            .any(|delimiter| source.starts_with(delimiter.as_str()))
    }
}

/// The editor state: the options every update runs with.
pub struct Editor {
    options: Options,
}

impl Editor {
    /// Creates an editor that parses with `options`. The options value
    /// is captured: every update parses with the same extensions, the
    /// same highlighter setting, everything.
    #[must_use]
    pub fn new(options: Options) -> Self {
        Editor { options }
    }

    /// Produces the document for `new_source` given the previous
    /// document `previous` and the source it was parsed from,
    /// reusing the unchanged blocks where the guards in the
    /// [module documentation](self) prove that safe, and falling back
    /// to a full parse whenever they do not.
    ///
    /// `old_source` must be the exact source `previous` was parsed
    /// from, with the same options; the crate cannot recover it from
    /// the document, because the arena stores nodes, not text. The
    /// returned document borrows only `new_source`: the old source and
    /// the previous document may go as soon as this returns.
    ///
    /// The returned span list reports, in new-source coordinates, the
    /// byte ranges that were reparsed, whose spans moved, or whose
    /// attributes a whole-tree pass changed, so a renderer can patch
    /// exactly those regions of its output. A full-parse fallback
    /// reports the whole source; an update on an unchanged source
    /// reports nothing.
    #[must_use]
    pub fn update<'old, 'new>(
        &self,
        previous: &Document<'old>,
        old_source: &'old str,
        new_source: &'new str,
    ) -> (Document<'new>, Vec<Span>) {
        self.update_from(Previous::Shared(previous), old_source, new_source)
    }

    /// [`update`](Self::update) for a caller that is done with the
    /// previous document: the result is the same, but the unchanged
    /// blocks move into the new document instead of being copied, so
    /// an edit costs time in proportion to the reparsed window plus
    /// one light pass over the nodes, not a copy of the whole tree
    /// and a drop of the old one (decision 0068).
    ///
    /// The previous document's storage is reused, so ids of unchanged
    /// nodes stay as they were, released ids of replaced blocks stay
    /// empty, and the window's nodes take new ids at the end; once the
    /// released ids outnumber the live ones the arena is compacted.
    /// Node ids are therefore not in document order after an owned
    /// update; nothing in zMark relies on that order.
    #[must_use]
    pub fn update_owned<'old, 'new>(
        &self,
        previous: Document<'old>,
        old_source: &'old str,
        new_source: &'new str,
    ) -> (Document<'new>, Vec<Span>) {
        self.update_from(Previous::Owned(previous), old_source, new_source)
    }

    /// Both updates: plan against the previous document, then copy
    /// what it keeps into a new document, or move the document itself
    /// when the caller hands it over.
    fn update_from<'old, 'new>(
        &self,
        previous: Previous<'_, 'old>,
        old_source: &'old str,
        new_source: &'new str,
    ) -> (Document<'new>, Vec<Span>) {
        let full = || {
            (
                parse_with(new_source, &self.options),
                vec![whole(new_source)],
            )
        };
        let Some(plan) = Plan::of(&self.options) else {
            return full();
        };
        // Guard: a document's reference links share a budget of
        // expanded bytes, its size or the floor when it is smaller, and
        // a reference past it stays text. The blocks an update keeps
        // were resolved under the previous budget; they read the same
        // under the new one only when nothing was passed over before
        // and all that the kept links took still fits.
        let fits = previous.get().reference_expansion.is_some_and(|taken| {
            taken
                <= new_source
                    .len()
                    .max(zmark_core::parser::REFERENCE_EXPANSION_FLOOR)
        });
        if !fits {
            return full();
        }
        let checkpoint = checkpoint_from(previous.get());
        let window = match diff_regions(old_source, new_source).as_slice() {
            // Identical sources: every block is kept at shift zero. The
            // result is value-identical to a full parse and costs no
            // parse.
            [] => Window {
                first: checkpoint.blocks.len(),
                prefix_end: old_source.len(),
                fragment: empty_document(&self.options),
                run: Cow::Borrowed(&self.options),
                window_blocks: 0,
                tail: None,
            },
            [region] => match self.plan_window(
                previous.get(),
                &checkpoint,
                &plan,
                old_source,
                new_source,
                region,
            ) {
                Some(window) => window,
                None => return full(),
            },
            // A multi-site edit is not split into regions yet.
            _ => return full(),
        };
        let identical = old_source == new_source;
        let replaced = replaced_blocks(&checkpoint, &window);
        match previous {
            Previous::Shared(shared) => {
                let document = assemble(shared, &checkpoint, old_source, new_source, &window);
                if identical {
                    return (document, Vec::new());
                }
                self.conclude(
                    document,
                    new_source,
                    &plan,
                    &window,
                    &shared.arena,
                    &replaced,
                )
            }
            // The window passes compare the new window with the blocks
            // it replaced, which the move releases: a copy of those
            // alone stays behind for them.
            Previous::Owned(owned) => {
                let mut side = Arena::new();
                let side_root = side.alloc(Node::Document, Span::default());
                if !identical && !plan.whole_passes.is_empty() {
                    side.copy_subtrees(&owned.arena, &replaced, side_root, |kind, span| {
                        (kind.clone(), span)
                    });
                }
                let document = assemble_owned(owned, old_source, new_source, &window);
                if identical {
                    return (document, Vec::new());
                }
                let replaced = side.children(side_root).to_vec();
                self.conclude(document, new_source, &plan, &window, &side, &replaced)
            }
        }
    }

    /// Runs [`finish`](Self::finish) over an assembled document and
    /// returns it with its changed spans, or a full parse when a pass
    /// made the update take one.
    fn conclude<'new>(
        &self,
        mut document: Document<'new>,
        new_source: &'new str,
        plan: &Plan,
        window: &Window<'_, 'new>,
        previous: &Arena<'_>,
        replaced: &[NodeId],
    ) -> (Document<'new>, Vec<Span>) {
        match self.finish(&mut document, new_source, plan, window, previous, replaced) {
            Some(changed) => (document, changed),
            None => (
                parse_with(new_source, &self.options),
                vec![whole(new_source)],
            ),
        }
    }

    /// Parses one fragment with the update's extensions, signalling
    /// the start of a parse first, as a full parse does. Returns the
    /// options that parse ran with, whose instances of the extensions
    /// run its post-processing passes too (decision 0093).
    fn fragment<'doc>(&self, source: &'doc str) -> (Document<'doc>, Cow<'_, Options>) {
        let run = self.options.begin_parse();
        let document = zmark_core::parser::parse_fragment(source, &run);
        (document, run)
    }

    /// Runs the post-processing passes of `run`'s extensions at
    /// `passes` over `document`, whose spans index into `source`, in
    /// registration order.
    fn run_passes<'doc>(
        run: &Options,
        document: &mut Document<'doc>,
        source: &'doc str,
        passes: &[usize],
    ) {
        let extensions = run.extensions();
        for &index in passes {
            extensions[index].post_process(&mut TreeCtx::new(
                &mut document.arena,
                document.root,
                source,
                run,
                &mut document.problems,
            ));
        }
    }

    /// The one-region incremental path's planning: choose the blocks
    /// to reparse, reparse them, and check every guard. The caller
    /// then assembles the new document from the previous one's
    /// unchanged blocks and the reparsed window, by copy or by move,
    /// and finishes it with [`finish`](Self::finish). `None` means a
    /// guard failed and the caller takes the full parse.
    fn plan_window<'new>(
        &self,
        previous: &Document<'_>,
        checkpoint: &Checkpoint,
        plan: &Plan,
        old_source: &str,
        new_source: &'new str,
        region: &EditRegion,
    ) -> Option<Window<'_, 'new>> {
        let mut first = region_blocks(checkpoint, region.old_start, region.old_end)?;
        // A block that may continue across a blank line cannot end the
        // prefix: the edited text after it could continue it. Start
        // the window at that block instead, as far back as it takes.
        // When an extension's block may take the paragraph before it
        // (a description term), that paragraph joins the window too.
        while first > 0 {
            let before = &checkpoint.blocks[first - 1];
            if before.tail_continues || (plan.reaches_back && before.paragraph) {
                first -= 1;
            } else {
                break;
            }
        }
        // The prefix through the first reparsed block's start is
        // byte-identical in both sources: the diff trimmed the common
        // prefix, and any block starting before the region ends at or
        // before it. The comment is a claim, not a mechanism: verify
        // it before slicing, and take the full parse otherwise.
        let block_start = checkpoint.blocks[first].span.start;
        if old_source.len() < block_start {
            return None;
        }
        // A block's span starts at its first non-space byte; the
        // window starts at that line's start, so the fragment sees the
        // line's indentation as a full parse does. Anything other than
        // spaces and tabs before the block on its line takes the full
        // parse.
        // An extension's span is not trusted to fall on a character
        // boundary: one that does not takes the full parse.
        let line_begin = old_source
            .get(..block_start)?
            .rfind(['\n', '\r'])
            .map_or(0, |at| at + 1);
        if !old_source[line_begin..block_start]
            .bytes()
            .all(|byte| byte == b' ' || byte == b'\t')
        {
            return None;
        }
        // Compared as bytes: `prefix_end` follows a line ending in the
        // old source, but in the new one it may fall inside a
        // character, and only once the bytes before it match is it a
        // boundary there too.
        let prefix_end = line_begin;
        if old_source.len() < prefix_end
            || new_source.len() < prefix_end
            || old_source.as_bytes()[..prefix_end] != new_source.as_bytes()[..prefix_end]
        {
            return None;
        }
        // Guard: a front matter prologue is decided by the whole
        // document (its closer is searched for everywhere), so a
        // window from the first byte, or a document that claimed no
        // prologue but may open one, takes the full parse.
        if !plan.delimiters.is_empty() {
            let claimed = checkpoint
                .blocks
                .first()
                .is_some_and(|block| block.prologue);
            if prefix_end == 0 || (!claimed && plan.could_open_prologue(new_source)) {
                return None;
            }
        }
        // Guard: a full parse skips a leading byte order mark, and a
        // fragment parse does not, so a window from the first byte of a
        // source that starts with one takes the full parse.
        if prefix_end == 0
            && (old_source.starts_with('\u{feff}') || new_source.starts_with('\u{feff}'))
        {
            return None;
        }
        // Guard: bytes before the first reparsed block belong to no
        // block. They are droppable only as whole blank lines — a full
        // parse gives blank lines no nodes, definitions or problems —
        // and only then does the fragment start at a line start. Any
        // other leading bytes (a block span starting inside its first
        // line, say) take the full parse.
        if first == 0 && prefix_end > 0 && !blank_prefix(&old_source[..prefix_end]) {
            return None;
        }
        // Guard: every previous definition lies in the prefix, so no
        // prefix reference resolved against a definition the reparse
        // discards, and the copied tail cannot carry definitions
        // either (they would have been found here).
        if !previous.defs.iter().all(|def| def.span.end <= prefix_end) {
            return None;
        }
        // With no definitions anywhere, brackets in the window are
        // harmless: no reference can resolve, before or after.
        let brackets_allowed = previous.defs.is_empty();
        // Guard: the prefix boundary is hard (see the module
        // documentation).
        if !hard_boundary(checkpoint, first, prefix_end, old_source) {
            return None;
        }
        let delta = new_source.len() as isize - old_source.len() as isize;

        // Choose the window's end: the first block boundary at or
        // after the changed region where both sources end the boundary
        // with a blank line, the old block before it tolerates a
        // following blank line, and the window parsed with the next
        // block's first line has that line start a new top-level
        // block. A candidate whose window contains a forbidden `[`
        // ends the search — the bracket guard is monotone in the
        // window size — and the end-of-document window decides it
        // then.
        let start = checkpoint
            .blocks
            .partition_point(|block| block.span.start < region.old_end);
        let new_bytes = new_source.as_bytes();
        let mut chosen: Option<(Document<'new>, Cow<'_, Options>, &'new str, usize, usize)> = None;
        let mut attempts = 0usize;
        for index in start..checkpoint.blocks.len() {
            let candidate_old = checkpoint.blocks[index].span.start;
            let candidate_new = (candidate_old as isize + delta) as usize;
            if candidate_new > new_source.len() || candidate_new <= prefix_end {
                break;
            }
            // Index 0 has no block before it, and its boundary (the
            // document start) has no blank line before it either, so
            // the checks below would reject it — skip it explicitly to
            // avoid the underflow.
            if index == 0 || checkpoint.blocks[index - 1].tail_continues {
                continue;
            }
            // A boundary inside a character (an extension's span can
            // name one) is no boundary.
            let (Some(old_head), Some(new_head)) = (
                old_source.get(..candidate_old),
                new_source.get(..candidate_new),
            ) else {
                continue;
            };
            if !ends_with_blank_line(old_head) || !ends_with_blank_line(new_head) {
                continue;
            }
            if !brackets_allowed && new_source[prefix_end..candidate_new].contains('[') {
                break;
            }
            // A cap on window parses: a document of many paragraphs
            // offers a candidate boundary after every block, and
            // parsing each would be quadratic. Eight attempts cover
            // every realistic doc; beyond that the end-of-document
            // window below is correct, just larger.
            attempts += 1;
            if attempts > 8 {
                break;
            }
            let overlap_end = line_end(new_bytes, candidate_new);
            let overlap = &new_source[prefix_end..overlap_end];
            let (parsed, run) = self.fragment(overlap);
            let boundary = candidate_new - prefix_end;
            if !closes_at(&parsed, boundary) {
                continue;
            }
            chosen = Some((parsed, run, overlap, boundary, index));
            break;
        }
        let (mut fragment, run, fragment_source, window_len, tail) = match chosen {
            Some((parsed, run, overlap, boundary, index)) => {
                (parsed, run, overlap, boundary, Some(index))
            }
            None => {
                // No qualifying window: the end-of-document window is
                // always correct about the tail (there is none),
                // subject only to the bracket guard.
                let rest = &new_source[prefix_end..];
                if !brackets_allowed && rest.contains('[') {
                    return None;
                }
                let (parsed, run) = self.fragment(rest);
                (parsed, run, rest, rest.len(), None)
            }
        };
        // Guard: the window defines nothing. A new definition could
        // resolve references outside it.
        if !fragment.defs.is_empty() {
            return None;
        }
        Self::run_passes(&run, &mut fragment, fragment_source, &plan.window_passes);
        // The window's blocks: every top-level child before the
        // overlap line's block. Problems follow them; one straddling
        // the boundary would be neither kept nor dropped whole.
        let window_blocks = fragment
            .arena
            .children(fragment.root)
            .iter()
            .take_while(|&&id| fragment.arena.span(id).start < window_len)
            .count();
        if fragment
            .problems
            .iter()
            .any(|problem| problem.span.start < window_len && problem.span.end > window_len)
        {
            return None;
        }
        let window_end_old = match tail {
            Some(index) => checkpoint.blocks[index].span.start,
            None => old_source.len(),
        };
        // Guard: no previous problem straddles a partition boundary —
        // the prefix boundary or the tail boundary. A problem spanning
        // one would be neither carried nor regenerated whole.
        let partition = [prefix_end, window_end_old];
        if previous.problems.iter().any(|problem| {
            partition
                .iter()
                .any(|&at| problem.span.start < at && at < problem.span.end)
        }) {
            return None;
        }
        let window_end_new = prefix_end + window_len;
        let tail_delta = window_end_new as isize - window_end_old as isize;
        Some(Window {
            first,
            prefix_end,
            fragment,
            run,
            window_blocks,
            tail: tail.map(|index| (index, window_end_old, tail_delta)),
        })
    }

    /// Finishes an assembled document: runs the whole-tree passes, each
    /// first over the window alone when it can settle it there, and
    /// returns the changed spans. `replaced` are the blocks the window
    /// replaced, in `previous`. `None` means a pass made the update
    /// take the full parse.
    fn finish<'new>(
        &self,
        document: &mut Document<'new>,
        new_source: &'new str,
        plan: &Plan,
        window: &Window<'_, '_>,
        previous: &Arena<'_>,
        replaced: &[NodeId],
    ) -> Option<Vec<Span>> {
        let first = window.first;
        let mut changed_from = window.prefix_end;
        // Window passes may have recorded problems after the window's
        // parse sorted its own; the parts are disjoint, so one sort
        // restores document order.
        zmark_core::parser::sort_problems(&mut document.problems);
        if !plan.whole_passes.is_empty() {
            let extensions = window.run.extensions();
            // Each whole-tree pass first gets the chance to bring the
            // window alone up to date, in registration order. Once one
            // cannot, it and every pass after it run over the whole
            // document: a full run may rewrite the prefix or the tail,
            // which the later passes' window updates take as settled.
            let window_ids: Vec<NodeId> = document.arena.children(document.root)
                [first..first + window.window_blocks]
                .to_vec();
            let mut settled = 0;
            for &index in &plan.whole_passes {
                let mut ctx = WindowCtx::new(
                    &mut document.arena,
                    document.root,
                    new_source,
                    &window.run,
                    &window_ids,
                    previous,
                    replaced,
                );
                if !extensions[index].post_process_window(&mut ctx) {
                    break;
                }
                settled += 1;
            }
            let rest = &plan.whole_passes[settled..];
            if !rest.is_empty() {
                // A document pass records its problems afresh: the
                // copied ones it recorded last time go first.
                document.problems.retain(|problem| {
                    !rest.iter().any(|&index| {
                        plan.document_passes.contains(&index)
                            && extensions[index].owns_problem(problem)
                    })
                });
                // A whole-tree pass may rewrite prefix blocks too: the
                // arena records what the passes change, and the report
                // starts at the first prefix block they changed.
                document.arena.track_changes();
                for &index in rest {
                    let problems = document.problems.len();
                    Self::run_passes(&window.run, document, new_source, &[index]);
                    if document.problems.len() != problems && !plan.document_passes.contains(&index)
                    {
                        return None;
                    }
                }
                zmark_core::parser::sort_problems(&mut document.problems);
                let changes = document.arena.take_changes();
                if let Some(at) = first_changed_block(document, &changes, first) {
                    changed_from = changed_from.min(at);
                }
            }
        }
        Some(vec![Span::new(changed_from, new_source.len())])
    }
}

/// The document an update starts from: one the caller keeps, whose
/// unchanged blocks the update copies, or one it hands over, which the
/// update consumes. It lives for one call, passed down by value once,
/// so the owned document's size costs nothing a box would save.
#[allow(clippy::large_enum_variant)]
enum Previous<'p, 'old> {
    Shared(&'p Document<'old>),
    Owned(Document<'old>),
}

impl<'old> Previous<'_, 'old> {
    fn get(&self) -> &Document<'old> {
        match self {
            Previous::Shared(document) => document,
            Previous::Owned(document) => document,
        }
    }
}

/// The outcome of [`Editor::plan_window`]: what an update reparsed and
/// where it goes.
struct Window<'e, 'new> {
    /// The index of the first replaced top-level block; the blocks
    /// before it are the prefix.
    first: usize,
    /// Where the prefix ends, the same offset in both sources.
    prefix_end: usize,
    /// The reparsed window, parsed from the new source at `prefix_end`
    /// (its spans count from there).
    fragment: Document<'new>,
    /// The options the window parsed with, whose instances of the
    /// extensions run the passes over the assembled document.
    run: Cow<'e, Options>,
    /// How many of the fragment's top-level blocks are the window's;
    /// any after them belong to the line it was parsed with.
    window_blocks: usize,
    /// The copied tail: the index of its first block in the previous
    /// document, where the window ended in the old source, and the
    /// tail's shift; `None` when the window runs to the end.
    tail: Option<(usize, usize, isize)>,
}

/// Whether a window parsed together with the first line of the block
/// after it (at `boundary`, in fragment coordinates) closed every
/// window block: that line must start the fragment's last top-level
/// block, every block before it must end at or before the boundary,
/// and the window's own last block must be one that nothing after a
/// blank line can join. A block left open at the window's end absorbs
/// the line instead; a list or an extension block at the window's end
/// could take in a later line of the block after it (a description
/// item joins the description list before it), which one line cannot
/// show.
fn closes_at(fragment: &Document<'_>, boundary: usize) -> bool {
    let children = fragment.arena.children(fragment.root);
    let Some((&last, before)) = children.split_last() else {
        return false;
    };
    fragment.arena.span(last).start == boundary
        && before
            .iter()
            .all(|&id| fragment.arena.span(id).end <= boundary)
        && before
            .last()
            .is_none_or(|&id| !tail_continues_kind(fragment.arena.kind(id)))
}

/// The start of the first top-level block before `first` that holds a
/// node in `changes`, in the document's coordinates.
fn first_changed_block(document: &Document<'_>, changes: &[NodeId], first: usize) -> Option<usize> {
    let arena = &document.arena;
    let blocks = &arena.children(document.root)[..first.min(arena.children(document.root).len())];
    let mut earliest: Option<usize> = None;
    for &node in changes {
        // The top-level block holding the node: its ancestor whose
        // parent is the root. The root itself, changed, changes its
        // child list, which an update reports from the window anyway.
        let mut block = node;
        while let Some(parent) = arena.parent(block) {
            if parent == document.root {
                break;
            }
            block = parent;
        }
        if arena.parent(block) != Some(document.root) {
            continue;
        }
        // Prefix blocks sit in document order; find this one by its
        // span, then confirm it by id, since an extension may have set
        // any span.
        let start = arena.span(block).start;
        let at = blocks.partition_point(|&id| arena.span(id).start < start);
        let index = blocks[at..]
            .iter()
            .take_while(|&&id| arena.span(id).start == start)
            .position(|&id| id == block)
            .map(|offset| at + offset)
            .or_else(|| blocks.iter().position(|&id| id == block));
        if let Some(index) = index {
            earliest = Some(earliest.map_or(index, |seen: usize| seen.min(index)));
        }
    }
    earliest.map(|index| arena.span(blocks[index]).start)
}

/// A span covering all of `source`.
fn whole(source: &str) -> Span {
    Span::new(0, source.len())
}

/// Whether a top-level block may continue across a blank line (a list,
/// or an extension block other than a front matter prologue — an
/// extension's continuation rules are its own) or holds blank lines
/// (an unfenced code block).
fn tail_continues_kind(kind: &Node<'_>) -> bool {
    match kind {
        Node::List(_) => true,
        Node::CodeBlock(data) => !data.fenced,
        Node::Extension(node) => node.kind != "front_matter",
        _ => false,
    }
}

/// Whether the update can start a reparse at `prefix_end`: either the
/// document begins there, or the old source ends the prefix with a
/// blank line after a block that neither continues across blank lines
/// nor contains them.
fn hard_boundary(
    checkpoint: &Checkpoint,
    first: usize,
    prefix_end: usize,
    old_source: &str,
) -> bool {
    if first == 0 {
        // No copied blocks precede the reparse, so nothing can
        // continue into it; whether the reparse may start at the first
        // block's start is decided by the blank-prefix gate at the
        // call site.
        return true;
    }
    // A front matter prologue takes one blank line after its closer
    // into itself, so it too must end with one: otherwise an edit that
    // makes the next line blank would grow it.
    if checkpoint.blocks[first - 1].tail_continues {
        return false;
    }
    ends_with_blank_line(&old_source[..prefix_end])
}

/// Whether `src` is a run of whole blank lines: every line blank
/// after trimming spaces and tabs, and the text ending with a line
/// ending, so the byte after `src` starts a line. Such a prefix
/// produces no blocks, no definitions and no problems in a full
/// parse, so dropping it from a reparse changes nothing.
fn blank_prefix(src: &str) -> bool {
    (src.ends_with('\n') || src.ends_with('\r'))
        && src.lines().all(|line| {
            line.trim_matches(|c: char| c == ' ' || c == '\t')
                .is_empty()
        })
}

/// Whether `src`'s last line is empty after trimming spaces and tabs.
fn ends_with_blank_line(src: &str) -> bool {
    match src.lines().last() {
        Some(last) => last
            .trim_matches(|c: char| c == ' ' || c == '\t')
            .is_empty(),
        None => false,
    }
}

/// An empty fragment, for paths where the reparse contributes nothing:
/// the assembly needs a `Document` value with an empty arena, and a
/// fragment parse of the empty string provides one.
fn empty_document(options: &Options) -> Document<'static> {
    zmark_core::parser::parse_fragment("", options)
}

/// Which top-level block the byte range `[start, end)` first
/// intersects; the reparse runs from there.
///
/// A region that intersects no block sits in the gap between two
/// blocks (blank lines): the reparse starts at the last block before
/// the gap, because an inserted line there may belong to that block's
/// parse. With no block before the gap either, the update falls back.
fn region_blocks(checkpoint: &Checkpoint, start: usize, end: usize) -> Option<usize> {
    for (index, block) in checkpoint.blocks.iter().enumerate() {
        if block.span.start < end && block.span.end > start {
            return Some(index);
        }
    }
    checkpoint
        .blocks
        .iter()
        .rposition(|block| block.span.end <= start)
}

/// Builds the new document: the mounted prefix blocks, the first
/// `window_blocks` top-level blocks of the fragment's tree with spans
/// shifted into document coordinates, and — when a tail qualifies —
/// the mounted tail blocks with spans shifted by the tail's delta.
/// The document-wide collections are re-derived from the parts.
///
/// With `first` equal to the block count, `prefix_end` equal to the
/// old source's length and no tail this mounts the whole checkpoint —
/// the identical-sources path.
fn assemble<'old, 'new>(
    previous: &Document<'old>,
    checkpoint: &Checkpoint,
    old_source: &'old str,
    new_source: &'new str,
    window: &Window<'_, 'new>,
) -> Document<'new> {
    let Window {
        first,
        prefix_end,
        ref fragment,
        run: _,
        window_blocks,
        tail,
    } = *window;
    let delta = prefix_end as isize;
    let mut arena = Arena::new();
    arena.reserve(previous.arena.len() + fragment.arena.len() + 1);
    let root = arena.alloc(Node::Document, Span::new(0, new_source.len()));
    let tail_blocks = tail.map_or(0, |(from, _, _)| checkpoint.blocks.len() - from);
    arena.reserve_children(root, first + window_blocks + tail_blocks);
    // The prefix is byte-identical at the same offsets; the tail at
    // offsets moved by its delta.
    let prefix = Moved {
        old: old_source,
        new: new_source,
        same: 0..prefix_end,
        delta: 0,
        text_delta: 0,
    };
    let previous_blocks = previous.arena.children(previous.root);
    mount(
        &mut arena,
        &previous.arena,
        &previous_blocks[..first],
        root,
        &prefix,
    );
    let window = Moved {
        old: new_source,
        new: new_source,
        same: 0..new_source.len(),
        delta,
        text_delta: 0,
    };
    mount(
        &mut arena,
        &fragment.arena,
        &fragment.arena.children(fragment.root)[..window_blocks],
        root,
        &window,
    );
    if let Some((from, window_end_old, tail_delta)) = tail {
        let moved = Moved {
            old: old_source,
            new: new_source,
            same: window_end_old..old_source.len(),
            delta: tail_delta,
            text_delta: tail_delta,
        };
        mount(
            &mut arena,
            &previous.arena,
            &previous_blocks[from..],
            root,
            &moved,
        );
    }

    // Definitions: the prefix's carry verbatim (its bytes are
    // identical and its spans already sit at the same offsets in both
    // sources). The window guard proves the window defines none, and
    // the definitions guard proves the discards held none — so the
    // map is the prefix's map. With `first` covering everything, this
    // is every definition of the previous document.
    let defs: Vec<SpannedDef<'new>> = previous
        .defs
        .iter()
        .filter(|def| def.span.end <= prefix_end)
        .map(|def| SpannedDef {
            def: prefix.def(&def.def),
            span: def.span,
            titled: def.titled,
        })
        .collect();
    let link_defs = previous
        .link_defs
        .iter()
        .map(|(key, def)| (key.clone(), prefix.def(def)))
        .collect();
    // Problems follow the same partition: the prefix's carry
    // verbatim, the window's shift into document coordinates (the
    // overlap line's are dropped with its block), the tail's shift by
    // the tail's delta. The straddle guards prove every problem lands
    // in exactly one part.
    let window_len = match tail {
        Some((_, window_end_old, tail_delta)) => {
            (window_end_old as isize + tail_delta) as usize - prefix_end
        }
        None => 0,
    };
    let mut problems: Vec<Problem> = previous
        .problems
        .iter()
        .filter(|problem| problem.span.end <= prefix_end)
        .map(|problem| Problem::new(problem.message.clone(), problem.span))
        .collect();
    for problem in &fragment.problems {
        if tail.is_none() || problem.span.start < window_len {
            problems.push(Problem::new(
                problem.message.clone(),
                shift_span(problem.span, delta),
            ));
        }
    }
    if let Some((_, window_end_old, tail_delta)) = tail {
        for problem in &previous.problems {
            if problem.span.start >= window_end_old {
                problems.push(Problem::new(
                    problem.message.clone(),
                    shift_span(problem.span, tail_delta),
                ));
            }
        }
    }

    // The kept links took what they took before; the bytes of the
    // links in the blocks the window replaced stay counted, which only
    // sends a later update to the full parse sooner.
    Document::from_parts(arena, root, link_defs, defs, problems, new_source)
        .with_reference_expansion(previous.reference_expansion)
}

/// The roots of the blocks a window replaces, in the previous document.
fn replaced_blocks(checkpoint: &Checkpoint, window: &Window<'_, '_>) -> Vec<NodeId> {
    let end = window
        .tail
        .map_or(checkpoint.blocks.len(), |(from, _, _)| from);
    checkpoint.blocks[window.first..end]
        .iter()
        .map(|block| block.root)
        .collect()
}

/// [`assemble`] by move: the previous document's nodes become the new
/// document's, the replaced blocks are released, and the window's
/// blocks are copied in between the prefix and the tail. Spans and
/// borrowed text move as [`Moved`] says; owned text moves as it is.
fn assemble_owned<'old, 'new>(
    previous: Document<'old>,
    old_source: &'old str,
    new_source: &'new str,
    window: &Window<'_, 'new>,
) -> Document<'new> {
    let Document {
        mut arena,
        root,
        link_defs,
        defs,
        problems,
        reference_expansion,
        ..
    } = previous;
    let blocks = arena.children(root).to_vec();
    let tail_from = window.tail.map_or(blocks.len(), |(from, _, _)| from);
    arena.release_subtrees(&blocks[window.first..tail_from]);
    // Which nodes belong to the tail: found by structure, not by span,
    // since an extension may set any span.
    let mut in_tail = vec![false; arena.len()];
    let mut stack: Vec<NodeId> = blocks[tail_from..].to_vec();
    while let Some(id) = stack.pop() {
        in_tail[id.index()] = true;
        stack.extend_from_slice(arena.children(id));
    }
    let prefix_end = window.prefix_end;
    let prefix = Moved {
        old: old_source,
        new: new_source,
        same: 0..prefix_end,
        delta: 0,
        text_delta: 0,
    };
    let tail = window.tail.map(|(_, window_end_old, tail_delta)| Moved {
        old: old_source,
        new: new_source,
        same: window_end_old..old_source.len(),
        delta: tail_delta,
        text_delta: tail_delta,
    });
    let mut arena = arena.into_rebased(|id, kind, span| match &tail {
        Some(moved) if in_tail[id.index()] => {
            (moved.node_owned(kind), shift_span(span, moved.delta))
        }
        _ => (prefix.node_owned(kind), span),
    });
    arena.set_span(root, Span::new(0, new_source.len()));
    // The root's children: the prefix blocks, the window's, the tail.
    arena.set_children_from(root, &blocks[..window.first]);
    let window_moved = Moved {
        old: new_source,
        new: new_source,
        same: 0..new_source.len(),
        delta: prefix_end as isize,
        text_delta: 0,
    };
    let fragment = &window.fragment;
    mount(
        &mut arena,
        &fragment.arena,
        &fragment.arena.children(fragment.root)[..window.window_blocks],
        root,
        &window_moved,
    );
    arena.reserve_children(root, blocks.len() - tail_from);
    for &block in &blocks[tail_from..] {
        arena.push_child(root, block);
    }
    let root = if arena.released() * 2 > arena.len() {
        arena.compact(root)
    } else {
        root
    };
    // Definitions and problems follow the same partition as in
    // `assemble`: the guards proved every definition sits in the
    // prefix and every problem in exactly one part.
    let defs: Vec<SpannedDef<'new>> = defs
        .into_iter()
        .filter(|def| def.span.end <= prefix_end)
        .map(|def| SpannedDef {
            def: prefix.def_owned(def.def),
            span: def.span,
            titled: def.titled,
        })
        .collect();
    let link_defs = link_defs
        .into_iter()
        .map(|(key, def)| (key, prefix.def_owned(def)))
        .collect();
    let window_len = match window.tail {
        Some((_, window_end_old, tail_delta)) => {
            (window_end_old as isize + tail_delta) as usize - prefix_end
        }
        None => 0,
    };
    let mut kept: Vec<Problem> = Vec::with_capacity(problems.len() + fragment.problems.len());
    let mut tail_problems = Vec::new();
    for problem in problems {
        if problem.span.end <= prefix_end {
            kept.push(problem);
        } else if let Some((_, window_end_old, tail_delta)) = window.tail {
            if problem.span.start >= window_end_old {
                tail_problems.push(Problem::new(
                    problem.message,
                    shift_span(problem.span, tail_delta),
                ));
            }
        }
    }
    for problem in &fragment.problems {
        if window.tail.is_none() || problem.span.start < window_len {
            kept.push(Problem::new(
                problem.message.clone(),
                shift_span(problem.span, prefix_end as isize),
            ));
        }
    }
    kept.extend(tail_problems);
    Document::from_parts(arena, root, link_defs, defs, kept, new_source)
        .with_reference_expansion(reference_expansion)
}

/// How a mounted node's spans and borrowed text move from the source
/// its arena was parsed from (`old`) to the new source: every span by
/// `delta`, and text borrowed from `old` to the same bytes of `new`,
/// `text_delta` further on. The bytes of `old` in `same` are known to
/// sit unchanged there; text borrowed from elsewhere in `old` moves
/// only when the bytes match, and is copied otherwise, as is text
/// borrowed from anywhere but `old`. A fragment's spans count from the
/// window's start while its text borrows the new source itself, so
/// the two deltas differ there.
struct Moved<'old, 'new> {
    old: &'old str,
    new: &'new str,
    same: std::ops::Range<usize>,
    delta: isize,
    text_delta: isize,
}

impl<'new> Moved<'_, 'new> {
    /// `text` as the new document holds it. Text inside `old` was
    /// borrowed from it (an owned string never lies inside another
    /// allocation), so only that text can move.
    fn text(&self, text: &str) -> Cow<'new, str> {
        let base = self.old.as_ptr() as usize;
        let at = (text.as_ptr() as usize).wrapping_sub(base);
        let end = at.wrapping_add(text.len());
        if at <= end && end <= self.old.len() {
            let moved = at as isize + self.text_delta;
            if moved >= 0 {
                let moved = moved as usize;
                if let Some(there) = self.new.get(moved..moved + text.len()) {
                    let known = self.same.start <= at && end <= self.same.end;
                    if known || there == text {
                        return Cow::Borrowed(there);
                    }
                }
            }
        }
        Cow::Owned(text.to_owned())
    }

    fn maybe(&self, text: Option<&Cow<'_, str>>) -> Option<Cow<'new, str>> {
        text.map(|text| self.text(text))
    }

    /// A link reference definition as the new document holds it.
    fn def(&self, def: &LinkDef<'_>) -> LinkDef<'new> {
        LinkDef {
            label: self.text(&def.label),
            destination: self.text(&def.destination),
            title: self.maybe(def.title.as_ref()),
        }
    }

    /// `text` moved into the new document: owned text moves as it is.
    fn text_owned(&self, text: Cow<'_, str>) -> Cow<'new, str> {
        match text {
            Cow::Owned(owned) => Cow::Owned(owned),
            Cow::Borrowed(borrowed) => self.text(borrowed),
        }
    }

    fn maybe_owned(&self, text: Option<Cow<'_, str>>) -> Option<Cow<'new, str>> {
        text.map(|text| self.text_owned(text))
    }

    /// A link reference definition moved into the new document.
    fn def_owned(&self, def: LinkDef<'_>) -> LinkDef<'new> {
        LinkDef {
            label: self.text_owned(def.label),
            destination: self.text_owned(def.destination),
            title: self.maybe_owned(def.title),
        }
    }

    /// `node` moved into the new document: [`node`](Self::node) without
    /// copying what it owns.
    fn node_owned(&self, node: Node<'_>) -> Node<'new> {
        match node {
            Node::Document => Node::Document,
            Node::BlockQuote => Node::BlockQuote,
            Node::List(data) => Node::List(data),
            Node::Item(data) => Node::Item(data),
            Node::Heading(data) => Node::Heading(data),
            Node::ThematicBreak => Node::ThematicBreak,
            Node::Paragraph => Node::Paragraph,
            Node::CodeBlock(data) => Node::CodeBlock(Box::new(CodeBlockData {
                fenced: data.fenced,
                fence_char: data.fence_char,
                info: self.maybe_owned(data.info),
                literal: self.text_owned(data.literal),
            })),
            Node::HtmlBlock(data) => Node::HtmlBlock(Box::new(HtmlBlockData {
                kind: data.kind,
                literal: self.text_owned(data.literal),
            })),
            Node::Text(text) => Node::Text(self.text_owned(text)),
            Node::CodeSpan(text) => Node::CodeSpan(self.text_owned(text)),
            Node::InlineHtml(text) => Node::InlineHtml(self.text_owned(text)),
            Node::SoftBreak => Node::SoftBreak,
            Node::HardBreak => Node::HardBreak,
            Node::Emphasis => Node::Emphasis,
            Node::Strong => Node::Strong,
            Node::Link(data) => Node::Link(Box::new(LinkData {
                url: self.text_owned(data.url),
                title: self.maybe_owned(data.title),
                image: data.image,
                reference: data.reference.map(|reference| LinkRef {
                    label: self.text_owned(reference.label),
                    kind: reference.kind,
                }),
            })),
            Node::Extension(data) => Node::Extension(data),
        }
    }

    /// `node` as the new document holds it.
    fn node(&self, node: &Node<'_>) -> Node<'new> {
        match node {
            Node::Document => Node::Document,
            Node::BlockQuote => Node::BlockQuote,
            Node::List(data) => Node::List(data.clone()),
            Node::Item(data) => Node::Item(data.clone()),
            Node::Heading(data) => Node::Heading(data.clone()),
            Node::ThematicBreak => Node::ThematicBreak,
            Node::Paragraph => Node::Paragraph,
            Node::CodeBlock(data) => Node::CodeBlock(Box::new(CodeBlockData {
                fenced: data.fenced,
                fence_char: data.fence_char,
                info: self.maybe(data.info.as_ref()),
                literal: self.text(&data.literal),
            })),
            Node::HtmlBlock(data) => Node::HtmlBlock(Box::new(HtmlBlockData {
                kind: data.kind,
                literal: self.text(&data.literal),
            })),
            Node::Text(text) => Node::Text(self.text(text)),
            Node::CodeSpan(text) => Node::CodeSpan(self.text(text)),
            Node::InlineHtml(text) => Node::InlineHtml(self.text(text)),
            Node::SoftBreak => Node::SoftBreak,
            Node::HardBreak => Node::HardBreak,
            Node::Emphasis => Node::Emphasis,
            Node::Strong => Node::Strong,
            Node::Link(data) => Node::Link(Box::new(LinkData {
                url: self.text(&data.url),
                title: self.maybe(data.title.as_ref()),
                image: data.image,
                reference: data.reference.as_ref().map(|reference| LinkRef {
                    label: self.text(&reference.label),
                    kind: reference.kind,
                }),
            })),
            Node::Extension(data) => Node::Extension(data.clone()),
        }
    }
}

/// Mounts the subtrees under `blocks` in `src` into `arena` as
/// `parent`'s next children, moving every span and borrowed text as
/// `moved` says (decision 0068).
fn mount<'new>(
    arena: &mut Arena<'new>,
    src: &Arena<'_>,
    blocks: &[NodeId],
    parent: NodeId,
    moved: &Moved<'_, 'new>,
) {
    arena.copy_subtrees(src, blocks, parent, |kind, span| {
        (moved.node(kind), shift_span(span, moved.delta))
    });
}

/// Extracts a checkpoint from a finished document: per-top-level-block
/// metadata only, one walk of the root's children.
fn checkpoint_from(document: &Document<'_>) -> Checkpoint {
    let blocks = document
        .arena
        .children(document.root)
        .iter()
        .map(|&child| {
            let kind = document.arena.kind(child);
            BlockMeta {
                span: document.arena.span(child),
                root: child,
                tail_continues: tail_continues_kind(kind),
                prologue: matches!(kind, Node::Extension(node) if node.kind == "front_matter"),
                paragraph: matches!(kind, Node::Paragraph),
            }
        })
        .collect();
    Checkpoint { blocks }
}

/// The end offset of the line starting at `start`: one past its
/// ending — `\n`, `\r\n`, or a lone `\r` — or the source length for a
/// final line without an ending. Matches [`line_starts`]' splitting.
fn line_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => return i + 1,
            b'\r' => {
                if bytes.get(i + 1) == Some(&b'\n') {
                    return i + 2;
                }
                return i + 1;
            }
            _ => i += 1,
        }
    }
    bytes.len()
}

/// The start offset of the line ending at `end` (one past its ending,
/// or the source length for a final line without one): the previous
/// line's end. Matches [`line_starts`]' splitting.
fn line_start(bytes: &[u8], end: usize) -> usize {
    if end == 0 {
        return 0;
    }
    let mut j = end - 1;
    // Skip this line's own ending, if it has one: a final line may
    // lack an ending, in which case j stays on its last content byte.
    if bytes[j] == b'\n' {
        if j == 0 {
            return 0;
        }
        j -= 1;
        if bytes[j] == b'\r' {
            if j == 0 {
                return 0;
            }
            j -= 1;
        }
    } else if bytes[j] == b'\r' {
        if j == 0 {
            return 0;
        }
        j -= 1;
    }
    // Scan for the previous line's ending: the largest position at or
    // before j whose byte ends a line. A line's content never holds a
    // line ending (the splitter would have split there), so the first
    // ending byte found belongs to the previous line.
    loop {
        if bytes[j] == b'\n' {
            return j + 1;
        }
        if bytes[j] == b'\r' && bytes.get(j + 1) != Some(&b'\n') {
            return j + 1;
        }
        if j == 0 {
            return 0;
        }
        j -= 1;
    }
}

/// Splits `src` into line-start offsets; each line includes its line
/// ending, and the last line may lack one.
#[must_use]
#[doc(hidden)]
pub fn line_starts(src: &str) -> Vec<usize> {
    let bytes = src.as_bytes();
    let mut starts = vec![0usize];
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                i += 1;
                starts.push(i);
            }
            b'\r' => {
                i += 1;
                if bytes.get(i) == Some(&b'\n') {
                    i += 1;
                }
                starts.push(i);
            }
            _ => i += 1,
        }
    }
    starts
}

/// One edit region the line diff produced: `[old_start, old_end)` and
/// `[new_start, new_end)` are byte ranges in the old and new source,
/// each covering whole lines (the last line of a source may end
/// without a line ending). A side with no changed lines is empty, its
/// two offsets equal.
#[derive(Debug, Clone, PartialEq, Eq)]
#[doc(hidden)]
pub struct EditRegion {
    /// The region's first byte in the old source (a line start).
    pub old_start: usize,
    /// One past the region's last byte in the old source.
    pub old_end: usize,
    /// The corresponding first byte in the new source (a line start).
    pub new_start: usize,
    /// One past the corresponding last byte in the new source.
    pub new_end: usize,
}

/// Diffs the two sources at line granularity, producing the changed
/// regions in order. Common lines are confirmed by direct byte
/// comparison — no hashing, so equality is exact by construction; the
/// common prefix and suffix of lines are trimmed, so a keystroke
/// yields exactly one region.
#[must_use]
#[doc(hidden)]
pub fn diff_regions(old: &str, new: &str) -> Vec<EditRegion> {
    let ob = old.as_bytes();
    let nb = new.as_bytes();
    // Forward: walk the common prefix line by line; the first unequal
    // line bounds it. Equal lines have equal endings, so the walk
    // stays aligned.
    // The lines before the first differing byte are common to both;
    // start the walk at the last line start that both sources agree
    // is one, which the walk would have reached line by line.
    let mut o = agreed_line_start(ob, common_prefix(ob, nb));
    let mut n = o;
    let p_old;
    let p_new;
    loop {
        let oe = line_end(ob, o);
        let ne = line_end(nb, n);
        if ob[o..oe] != nb[n..ne] {
            p_old = o;
            p_new = n;
            break;
        }
        o = oe;
        n = ne;
        if o >= ob.len() || n >= nb.len() {
            p_old = o;
            p_new = n;
            break;
        }
    }
    if p_old >= ob.len() && p_new >= nb.len() {
        // Every line matched: the sources are identical.
        return Vec::new();
    }
    // Backward: walk the common suffix line by line, from the ends up,
    // never crossing the forward boundary.
    let mut o_stop = ob.len();
    let mut n_stop = nb.len();
    let mut o_edge = ob.len();
    let mut n_edge = nb.len();
    // Likewise from the ends: the lines inside the common suffix of
    // bytes are common, so the walk starts at the first line start
    // the suffix decides for both sources.
    let suffix = common_suffix(ob, nb)
        .min(ob.len() - p_old)
        .min(nb.len() - p_new);
    if let Some(start) = suffix_line_start(ob, ob.len() - suffix) {
        let back = ob.len() - start;
        if start > p_old && nb.len() - back > p_new {
            o_stop = start;
            n_stop = nb.len() - back;
            o_edge = o_stop;
            n_edge = n_stop;
        }
    }
    while o_stop > p_old && n_stop > p_new {
        let os = line_start(ob, o_edge);
        let ns = line_start(nb, n_edge);
        if ob[os..o_edge] != nb[ns..n_edge] {
            break;
        }
        o_stop = os;
        n_stop = ns;
        if os == 0 || ns == 0 {
            break;
        }
        o_edge = os;
        n_edge = ns;
    }
    vec![EditRegion {
        old_start: p_old,
        old_end: o_stop,
        new_start: p_new,
        new_end: n_stop,
    }]
}

/// How many leading bytes `a` and `b` share, compared a chunk at a
/// time.
fn common_prefix(a: &[u8], b: &[u8]) -> usize {
    const CHUNK: usize = 64;
    let len = a.len().min(b.len());
    let mut at = 0;
    while at + CHUNK <= len && a[at..at + CHUNK] == b[at..at + CHUNK] {
        at += CHUNK;
    }
    while at < len && a[at] == b[at] {
        at += 1;
    }
    at
}

/// How many trailing bytes `a` and `b` share, compared a chunk at a
/// time.
fn common_suffix(a: &[u8], b: &[u8]) -> usize {
    const CHUNK: usize = 64;
    let len = a.len().min(b.len());
    let (a, b) = (&a[a.len() - len..], &b[b.len() - len..]);
    let mut back = 0;
    while back + CHUNK <= len
        && a[len - back - CHUNK..len - back] == b[len - back - CHUNK..len - back]
    {
        back += CHUNK;
    }
    while back < len && a[len - back - 1] == b[len - back - 1] {
        back += 1;
    }
    back
}

/// The last line start at or before `at` that the bytes before `at`
/// decide, for any source that shares `bytes[..at]`: the document
/// start, or a position after `\n`, or after a `\r` not followed by
/// `\n` where that next byte is still before `at`.
fn agreed_line_start(bytes: &[u8], at: usize) -> usize {
    let mut q = at;
    while q > 0 {
        let ending =
            bytes[q - 1] == b'\n' || (bytes[q - 1] == b'\r' && q < at && bytes[q] != b'\n');
        if ending {
            return q;
        }
        q -= 1;
    }
    0
}

/// The first line start after `from` that the bytes from `from` on
/// decide, for any source that shares `bytes[from..]` at its end: a
/// position after a `\n` or after a lone `\r`, where that line
/// ending lies at or after `from`. `None` when there is none.
fn suffix_line_start(bytes: &[u8], from: usize) -> Option<usize> {
    let mut q = from + 1;
    while q <= bytes.len() {
        let ending =
            bytes[q - 1] == b'\n' || (bytes[q - 1] == b'\r' && bytes.get(q) != Some(&b'\n'));
        if ending && q < bytes.len() {
            return Some(q);
        }
        q += 1;
    }
    None
}

/// Shifts a span by `delta` bytes, clamped at zero.
#[must_use]
pub(crate) fn shift_span(span: Span, delta: isize) -> Span {
    Span::new(span.start.ishift_add(delta), span.end.ishift_add(delta))
}

trait IShift {
    fn ishift_add(self, delta: isize) -> usize;
}

impl IShift for usize {
    fn ishift_add(self, delta: isize) -> usize {
        let moved = self as isize + delta;
        if moved < 0 { 0 } else { moved as usize }
    }
}

/// The crate's internals, published for the test suite and for the
/// benchmark; not part of the semantic version's surface. Everything
/// here is sound to call with any input — the diff and the line
/// splitter are total functions — but the region semantics are
/// internal.
#[doc(hidden)]
pub mod test_support {
    pub use super::diff_regions;
    pub use super::line_starts;
}
