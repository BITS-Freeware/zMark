//! Footnotes: GFM-style `[^label]` references and `[^label]: text`
//! definitions.
//!
//! The behavior follows comrak's implementation of the feature, which
//! is where GitHub's footnote rendering lives; cmark-gfm carries no
//! public footnotes branch. Definitions parse as ordinary containers:
//! their lines continue while indented four columns — exactly four are
//! consumed, so a six-space continuation is a two-indented paragraph
//! inside the definition — or blank. A post-processing pass then
//! numbers the references in document order and gives each reference
//! whose label matches no definition its literal text back.
//!
//! The tree keeps every definition where it was written (decision
//! 0056), so the pass can run again over blocks an earlier run wrote
//! to, which is what lets an incremental update reuse them. The
//! renderer places them as the reference does: a referenced definition
//! renders at the end of the document in first-reference order, and an
//! unreferenced one renders nothing. A definition whose label a later
//! definition of the same normalized label overwrote is an orphan: it
//! renders where it was written, without backrefs, as the reference's
//! renderer shows it.

use std::any::Any;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use zmark_core::arena::{Arena, NodeId};
use zmark_core::basic_html::escape_href;
use zmark_core::extension::{
    AttrValue, BlockContinueCtx, BlockStartCtx, CloseCtx, ContinueOutcome, ExtNode, Extension,
    InlineBracketCtx, KindDecl, Name, RenderedChild, TreeCtx, WindowCtx,
};
use zmark_core::node::Node;

/// Returns the footnotes extension.
#[must_use]
pub fn footnotes() -> Arc<dyn Extension> {
    Arc::new(Footnotes {
        state: Mutex::new(RenderState::default()),
        id_prefix: String::new(),
    })
}

/// The open definition's parse state.
#[cfg(feature = "_incremental-seam")]
struct DefState;

/// The open definition's parse state: the label as written, kept for
/// the close hook to put on the node.
#[cfg(not(feature = "_incremental-seam"))]
struct DefState {
    label: String,
}

/// One mapped definition: the last of its normalized label.
struct DefEntry {
    /// Its position among the collected definitions.
    index: usize,
    /// The label with case preserved, after normalization.
    preserve: String,
    /// The number of the definition's first reference, assigned in
    /// reference order; `None` when nothing referenced it.
    ix: Option<u32>,
    /// How many references point at it, in document order.
    references: u32,
}

/// The start of a broken reference's problem message.
const BROKEN: &str = "no footnote definition for footnote reference ";

/// The registered extension, and the instance of it each render works
/// with: the parse hooks keep no state of their own, the render hooks
/// keep all of theirs in the instance (decision 0093).
struct Footnotes {
    /// What this render has collected, behind a lock because the trait
    /// requires `Sync`; only the render's own thread takes it.
    state: Mutex<RenderState>,
    /// The `id_prefix` option's value for this render, put in front of
    /// every footnote and backref `id` and their hrefs.
    id_prefix: String,
}

/// The name of the option that prefixes footnote ids.
pub const ID_PREFIX: &str = "id_prefix";

/// What one render counts and collects.
#[derive(Default)]
struct RenderState {
    /// How many definitions the render has entered (the reference's
    /// `footnote_ix`).
    ix: u32,
    /// The `ix` the last backrefs were written for (the reference's
    /// `written_footnote_ix`): a definition whose nested definition
    /// already wrote them at the same count writes none.
    written: u32,
    /// The referenced definitions, rendered at the end of the
    /// document, with their first-reference numbers and insertion order.
    deferred: Vec<(i64, usize, Item)>,
    /// The definitions nested in a referenced or unreferenced one,
    /// which render only when the definition holding them does: each
    /// left a [`placeholder`] in its parent's HTML.
    nested: Vec<Option<Item>>,
}

/// One definition's rendering, kept until its place in the output.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
#[derive(Clone)]
pub struct FootnoteItem {
    /// The name its `id` carries.
    pub name: String,
    /// How many references point at it.
    pub total_references: i64,
    /// Its children's HTML, each with its core kind.
    pub children: Vec<(Option<&'static str>, String)>,
}

#[cfg(feature = "_incremental-seam")]
type Item = FootnoteItem;

/// One definition's rendering, kept until its place in the output.
#[cfg(not(feature = "_incremental-seam"))]
struct Item {
    /// The name its `id` carries.
    name: String,
    /// How many references point at it.
    total_references: i64,
    /// Its children's HTML, each with its core kind.
    children: Vec<(Option<&'static str>, String)>,
}

/// What a nested definition leaves in its parent's HTML. Rendered
/// output never holds a NUL: the parser replaces every one in the
/// source. It ends with the line ending the definition's own HTML ends
/// with, so the block after it starts without another.
fn placeholder(index: usize) -> String {
    format!("\u{0}{index}\u{0}\n")
}

/// The first placeholder in `html` at or after byte `from` that names a
/// nested definition still waiting to render: where it starts, where
/// the text after it resumes, and the definition's index.
fn next_nested(state: &RenderState, html: &str, from: usize) -> Option<(usize, usize, usize)> {
    let mut search = from;
    while let Some(offset) = html[search..].find('\u{0}') {
        let at = search + offset;
        let after = &html[at + 1..];
        let close = after.find('\u{0}')?;
        let resume = at + 1 + close + 1;
        let resume = resume + usize::from(html[resume..].starts_with('\n'));
        if let Ok(index) = after[..close].parse::<usize>() {
            if state.nested.get(index).is_some_and(Option::is_some) {
                return Some((at, resume, index));
            }
        }
        search = resume;
    }
    None
}

/// `html` without the placeholders of definitions that are not there
/// to render; an unterminated NUL stays as it is.
fn strip_placeholders(html: &str) -> std::borrow::Cow<'_, str> {
    if !html.contains('\u{0}') {
        return std::borrow::Cow::Borrowed(html);
    }
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find('\u{0}') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let Some(close) = after.find('\u{0}') else {
            out.push_str(&rest[at..]);
            return std::borrow::Cow::Owned(out);
        };
        rest = &after[close + 1..];
        rest = rest.strip_prefix('\n').unwrap_or(rest);
    }
    out.push_str(rest);
    std::borrow::Cow::Owned(out)
}

impl Extension for Footnotes {
    #[cfg(feature = "_incremental-seam")]
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        // A definition starts `[^`.
        Some(b"[")
    }

    fn name(&self) -> &str {
        "footnotes"
    }

    fn incremental(&self) -> zmark_core::extension::Incremental {
        // The numbering reads the whole document, and the pass resets
        // everything it writes before writing it again (decision 0056).
        zmark_core::extension::Incremental::DocumentPass
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![
            KindDecl {
                kind: "footnote_definition".to_string(),
                container: true,
                inline_text: false,
                attrs: vec![
                    "label".to_string(),
                    "name".to_string(),
                    "total_references".to_string(),
                    "ix".to_string(),
                    "nested".to_string(),
                ],
            },
            KindDecl {
                kind: "footnote_reference".to_string(),
                container: false,
                // An unresolved reference holds its literal text, which
                // renders as inline content.
                inline_text: true,
                attrs: vec![
                    "label".to_string(),
                    "name".to_string(),
                    "ix".to_string(),
                    "ref_num".to_string(),
                ],
            },
        ]
    }

    fn contains_blocks(&self) -> bool {
        true
    }

    fn block_start_looks(&self, ctx: &zmark_core::extension::LookCtx<'_, '_>) -> bool {
        scan_definition(ctx.line).is_some()
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        if ctx.indented() {
            return;
        }
        let Some((marker_len, label_len)) = scan_definition(ctx.line()) else {
            return;
        };
        let label = String::from_utf8_lossy(&ctx.line()[2..2 + label_len]).into_owned();
        #[cfg(feature = "_incremental-seam")]
        ctx.open_extension_keep_rest_with_attrs(
            Name::from_static("footnote_definition"),
            vec![(Name::from_static("label"), AttrValue::Str(label))],
            Box::new(DefState),
        );
        #[cfg(not(feature = "_incremental-seam"))]
        {
            let state: Box<dyn Any + Send> = Box::new(DefState { label });
            ctx.open_extension_keep_rest(Name::from_static("footnote_definition"), state);
        }
        ctx.seek_content(marker_len);
    }

    fn try_continue(&self, ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        if ctx.state::<DefState>().is_none() {
            return ContinueOutcome::Close;
        }
        // A pure blank line continues the definition; a line indented
        // four columns continues it with those columns consumed.
        // Anything else closes it and frees the line for other blocks.
        if ctx.pure_blank() {
            return ContinueOutcome::Continue;
        }
        if ctx.indent() >= 4 {
            ctx.consume_cols(4);
            return ContinueOutcome::Continue;
        }
        ContinueOutcome::Close
    }

    fn close(&self, state: &mut dyn Any, ctx: &mut CloseCtx<'_, '_>) {
        #[cfg(not(feature = "_incremental-seam"))]
        {
            let Some(state) = state.downcast_ref::<DefState>() else {
                return;
            };
            payload_set(
                ctx.arena,
                ctx.node,
                "label",
                AttrValue::Str(state.label.clone()),
            );
        }
        #[cfg(feature = "_incremental-seam")]
        {
            let _ = (state, ctx);
        }
    }

    fn inline_bracket(&self, ctx: &mut InlineBracketCtx<'_, '_, '_, '_>) {
        // The label must start with `^` and have at least one byte
        // after it. Checking the prefix first keeps bracket-heavy
        // input linear; building the content happens only for
        // footnote-shaped groups.
        if !ctx.content_starts_with(b"^") {
            return;
        }
        let Some(content) = ctx.content() else {
            return;
        };
        // `InlineBracketCtx::content()` is already entity-decoded once by the
        // inline parser, so validate the decoded bytes directly without
        // decoding a second time (keeping def and ref validation depth equal).
        if content.len() < 2 || !is_valid_decoded_label(&content.as_bytes()[1..]) {
            return;
        }
        let label = content[1..].to_string();
        ctx.claim(
            Name::from_static("footnote_reference"),
            vec![(Name::from_static("label"), AttrValue::Str(label))],
        );
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        let arena = &mut *ctx.arena;
        let root = ctx.root;
        let problems = &mut *ctx.problems;

        // One walk in document order finds the definitions the
        // reference's collection pass sees (it does not descend into a
        // definition: one inside another belongs to the outer one's
        // content), the definitions nested inside those, and every
        // reference (a reference inside a definition counts).
        let Notes {
            defs: all_defs,
            nested,
            refs,
        } = Notes::of(arena, &[root]);

        // Every run starts from what the parse produced: an update
        // runs this pass again over blocks an earlier run wrote to
        // (decision 0056).
        for &id in all_defs.iter().chain(nested.iter().map(|(id, _)| id)) {
            for name in ["name", "total_references", "ix", "nested"] {
                payload_remove(arena, id, name);
            }
        }
        for &(id, _) in &refs {
            for name in ["name", "ix", "ref_num"] {
                payload_remove(arena, id, name);
            }
        }

        // The last definition of a label wins; an overwritten one stays
        // an orphan that renders where it was written, without
        // backrefs.
        let mut defs: HashMap<String, DefEntry> = HashMap::new();
        for (index, &id) in all_defs.iter().enumerate() {
            let label = payload_label(arena, id);
            defs.insert(
                normalize_fold(&label),
                DefEntry {
                    index,
                    preserve: normalize_preserve(&label),
                    ix: None,
                    references: 0,
                },
            );
        }

        let mut next_ix = 0u32;
        for &(id, parent) in &refs {
            let label = payload_label(arena, id);
            if let Some(entry) = defs.get_mut(&normalize_fold(&label)) {
                entry.references += 1;
                let ref_num = entry.references;
                let ix = *entry.ix.get_or_insert_with(|| {
                    next_ix += 1;
                    next_ix
                });
                let name = entry.preserve.clone();
                payload_set(arena, id, "name", AttrValue::Str(name));
                payload_set(arena, id, "ix", AttrValue::Int(i64::from(ix)));
                payload_set(arena, id, "ref_num", AttrValue::Int(i64::from(ref_num)));
                set_literal(arena, id, None);
            } else {
                // A reference whose label matches nothing renders as
                // the literal text it was written as, which the node
                // now holds. It is also a broken reference, recorded
                // with the span of the node holding it.
                set_literal(arena, id, Some(&label));
                problems.push(zmark_core::problems::Problem::new(
                    format!("{BROKEN}'[^{label}]'"),
                    arena.span(parent),
                ));
            }
        }

        // Every definition stays where it was written. A referenced one
        // renders at the end of the document in first-reference order;
        // an unreferenced one renders nothing, and neither do the
        // definitions nested in it until it does.
        let mut mapped = vec![false; all_defs.len()];
        for entry in defs.values() {
            let id = all_defs[entry.index];
            mapped[entry.index] = true;
            payload_set(arena, id, "name", AttrValue::Str(entry.preserve.clone()));
            payload_set(
                arena,
                id,
                "total_references",
                AttrValue::Int(i64::from(entry.references)),
            );
            if let Some(ix) = entry.ix {
                payload_set(arena, id, "ix", AttrValue::Int(i64::from(ix)));
            }
        }
        for &(id, outer) in &nested {
            if mapped[outer] {
                payload_set(arena, id, "nested", AttrValue::Bool(true));
            }
        }
    }

    fn post_process_window(&self, ctx: &mut WindowCtx<'_, '_, '_>) -> bool {
        // Numbering, counts and which definition wins depend only on
        // the labels of the references and definitions in document
        // order. When the replaced blocks and the new ones hold the
        // same labels in the same places, everything the pass wrote
        // outside the window stays right, and each new node takes what
        // its replaced counterpart holds. A broken reference records a
        // problem, so a window that holds one runs the whole pass.
        let old = Notes::of(ctx.previous, ctx.replaced);
        let new = Notes::of(ctx.arena, ctx.window);
        if old.signature(ctx.previous) != new.signature(ctx.arena) {
            return false;
        }
        if old.refs.iter().any(|&(id, _)| {
            !matches!(ctx.previous.kind(id), Node::Extension(ext) if attr_int(ext, "ix").is_some())
        }) {
            return false;
        }
        let pairs = old
            .defs
            .iter()
            .zip(&new.defs)
            .chain(
                old.nested
                    .iter()
                    .map(|(id, _)| id)
                    .zip(new.nested.iter().map(|(id, _)| id)),
            )
            .chain(
                old.refs
                    .iter()
                    .map(|(id, _)| id)
                    .zip(new.refs.iter().map(|(id, _)| id)),
            );
        for (&before, &after) in pairs {
            let Node::Extension(ext) = ctx.previous.kind(before) else {
                continue;
            };
            ctx.arena.set_kind(after, Node::Extension(ext.clone()));
        }
        for &(id, _) in &new.refs {
            let discarded = ctx.arena.take_children(id);
            if !discarded.is_empty() {
                ctx.arena.release_subtrees(&discarded);
            }
        }
        true
    }

    fn owns_problem(&self, problem: &zmark_core::problems::Problem) -> bool {
        problem.message.starts_with(BROKEN)
    }

    fn option_decls(&self) -> Vec<zmark_core::extension::OptionDecl> {
        vec![zmark_core::extension::OptionDecl {
            name: ID_PREFIX.to_owned(),
            default: zmark_core::extension::OptionValue::String(String::new()),
        }]
    }

    fn render_instance(
        &self,
        values: &[(String, zmark_core::extension::OptionValue)],
    ) -> Option<Arc<dyn Extension>> {
        let id_prefix = values
            .iter()
            .find_map(|(name, value)| match value {
                zmark_core::extension::OptionValue::String(text) if name == ID_PREFIX => {
                    Some(text.clone())
                }
                _ => None,
            })
            .unwrap_or_default();
        Some(Arc::new(Footnotes {
            state: Mutex::new(RenderState::default()),
            id_prefix,
        }))
    }

    fn render(
        &self,
        node: &zmark_core::extension::ExtNode,
        children: &[RenderedChild<'_>],
        out: &mut String,
    ) {
        match node.kind.as_str() {
            "footnote_definition" => {
                // A mapped definition carries its normalized label in
                // `name`; an orphan, whose label a later definition
                // overwrote, keeps the raw label it was written with.
                let name = match attr_str(node, "name") {
                    Some(name) => name,
                    None => attr_str(node, "label").unwrap_or(""),
                };
                let item = Item {
                    name: name.to_owned(),
                    total_references: attr_int(node, "total_references").unwrap_or(0),
                    children: children
                        .iter()
                        .map(|child| (child.core_kind, child.html.clone()))
                        .collect(),
                };
                let mut state = self.state.lock().unwrap();
                if attr_bool(node, "nested") {
                    state.nested.push(Some(item));
                    out.push_str(&placeholder(state.nested.len() - 1));
                    return;
                }
                match attr_int(node, "total_references") {
                    // Unreferenced: nothing, as if it were not there.
                    Some(0) => {}
                    // Referenced: at the end, in first-reference order.
                    Some(_) => {
                        let ix = attr_int(node, "ix").unwrap_or(0);
                        let seq = state.deferred.len();
                        state.deferred.push((ix, seq, item));
                    }
                    // An orphan, or a definition nested in one: here.
                    None => self.write_item(&mut state, item, out),
                }
            }
            "footnote_reference" => {
                // An unresolved reference holds its literal text.
                let Some(name) = attr_str(node, "name") else {
                    for child in children {
                        out.push_str(&child.html);
                    }
                    return;
                };
                let Some(AttrValue::Int(ix)) = node
                    .attrs
                    .iter()
                    .find(|(key, _)| key == "ix")
                    .map(|(_, v)| v)
                else {
                    return;
                };
                let ref_num = match node
                    .attrs
                    .iter()
                    .find(|(key, _)| key == "ref_num")
                    .map(|(_, v)| v)
                {
                    Some(AttrValue::Int(n)) => *n,
                    _ => 1,
                };
                let prefix = &self.id_prefix;
                let mut ref_id = format!("{prefix}fnref-{name}");
                if ref_num > 1 {
                    ref_id = format!("{ref_id}-{ref_num}");
                }
                out.push_str("<sup class=\"footnote-ref\"><a href=\"#");
                out.push_str(&escape_href(prefix));
                out.push_str("fn-");
                out.push_str(&escape_href(name));
                out.push_str("\" id=\"");
                out.push_str(&escape_href(&ref_id));
                out.push_str("\" data-footnote-ref>");
                out.push_str(&ix.to_string());
                out.push_str("</a></sup>");
            }
            _ => {}
        }
    }

    fn document_suffix(&self, out: &mut String) {
        let mut state = self.state.lock().unwrap();
        let mut deferred = std::mem::take(&mut state.deferred);
        sort_deferred(&mut deferred);
        for (_, _, item) in deferred {
            self.write_item(&mut state, item, out);
        }
        if state.ix > 0 {
            out.push_str("</ol>\n</section>\n");
        }
    }
}

/// Stable O(n log n) heapsort over `(ix, seq, item)` so WebAssembly builds do
/// not pull `slice::sort`'s driftsort/quicksort machinery into the HTML bundle.
fn sort_deferred(items: &mut [(i64, usize, Item)]) {
    fn sift_down(a: &mut [(i64, usize, Item)], mut root: usize, end: usize) {
        loop {
            let left = root * 2 + 1;
            if left >= end {
                break;
            }
            let right = left + 1;
            let mut max = root;
            if (a[left].0, a[left].1) > (a[max].0, a[max].1) {
                max = left;
            }
            if right < end && (a[right].0, a[right].1) > (a[max].0, a[max].1) {
                max = right;
            }
            if max == root {
                break;
            }
            a.swap(root, max);
            root = max;
        }
    }
    let n = items.len();
    for start in (0..n / 2).rev() {
        sift_down(items, start, n);
    }
    for end in (1..n).rev() {
        items.swap(0, end);
        sift_down(items, 0, end);
    }
}

impl Footnotes {
    /// Writes one definition's list item the way the reference's
    /// renderer walks it: entering a definition opens the section
    /// before the first one and numbers it, its blocks follow (each on
    /// its own line, a nested definition right where it was written),
    /// and leaving it writes its backrefs, inside its last paragraph
    /// when it ends with one. A definition whose nested definition
    /// wrote backrefs at the same number writes none.
    ///
    /// Nested definitions can go arbitrarily deep, so the walk keeps
    /// its own stack and writes straight into `out`: depth costs heap,
    /// and no definition's HTML is copied into its parent's.
    fn write_item(&self, state: &mut RenderState, item: Item, out: &mut String) {
        /// What is left to write.
        enum Work {
            /// A definition's list item, from its start.
            Start(Item),
            /// Content HTML from byte `from` on, with the placeholders
            /// of nested definitions still in it.
            Html { html: String, from: usize },
            /// A definition's backrefs and closing tags, after its
            /// content; `in_paragraph` puts the backrefs inside the
            /// definition's last paragraph.
            End {
                name: String,
                total_references: i64,
                in_paragraph: bool,
            },
        }
        let mut stack = vec![Work::Start(item)];
        while let Some(work) = stack.pop() {
            match work {
                Work::Start(item) => {
                    if state.ix == 0 {
                        out.push_str("<section class=\"footnotes\" data-footnotes>\n<ol>\n");
                    }
                    state.ix += 1;
                    out.push_str("<li id=\"");
                    out.push_str(&escape_href(&self.id_prefix));
                    out.push_str("fn-");
                    out.push_str(&escape_href(&item.name));
                    out.push_str("\">");
                    // A first block starts on its own line, as any block
                    // after a mid-line tag does; a nested definition
                    // follows the tag directly, and with no children
                    // the backrefs do.
                    let mut children = item.children;
                    if children
                        .first()
                        .is_some_and(|(_, html)| !html.starts_with('\u{0}'))
                    {
                        out.push('\n');
                    }
                    // A definition whose last child is a paragraph
                    // carries the backrefs inside that paragraph; after
                    // any other tail they go bare on their own line. A
                    // paragraph holds no nested definition, so its HTML
                    // ends as written.
                    let in_paragraph = children.last().is_some_and(|(kind, html)| {
                        *kind == Some("paragraph") && html.ends_with("</p>\n")
                    });
                    if in_paragraph {
                        if let Some((_, html)) = children.last_mut() {
                            html.truncate(html.len() - "</p>\n".len());
                        }
                    }
                    stack.push(Work::End {
                        name: item.name,
                        total_references: item.total_references,
                        in_paragraph,
                    });
                    stack.extend(
                        children
                            .into_iter()
                            .rev()
                            .map(|(_, html)| Work::Html { html, from: 0 }),
                    );
                }
                Work::Html { html, from } => match next_nested(state, &html, from) {
                    Some((at, resume, index)) => {
                        out.push_str(&html[from..at]);
                        let nested = state.nested[index].take();
                        stack.push(Work::Html { html, from: resume });
                        if let Some(nested) = nested {
                            stack.push(Work::Start(nested));
                        }
                    }
                    None => out.push_str(&strip_placeholders(&html[from..])),
                },
                Work::End {
                    name,
                    total_references,
                    in_paragraph,
                } => {
                    if in_paragraph {
                        out.push(' ');
                        self.write_backrefs(state, out, &name, total_references);
                        out.push_str("</p>\n");
                    } else if self.write_backrefs(state, out, &name, total_references) {
                        out.push('\n');
                    }
                    out.push_str("</li>\n");
                }
            }
        }
    }

    /// Writes the definition's backrefs, numbered with the current
    /// `ix`, unless backrefs were already written at that number;
    /// returns whether it wrote, mirroring the reference's
    /// `put_footnote_backref`. A nested definition with no references
    /// writes none and still counts as having written.
    fn write_backrefs(
        &self,
        state: &mut RenderState,
        out: &mut String,
        name: &str,
        total_references: i64,
    ) -> bool {
        if state.written >= state.ix {
            return false;
        }
        state.written = state.ix;
        let fnix = state.ix;
        for ref_num in 1..=total_references {
            // The first backref is bare; each later one separates with
            // a space and carries its number as a suffix and a mark.
            let extra = if ref_num > 1 {
                out.push(' ');
                format!("-{ref_num}")
            } else {
                String::new()
            };
            out.push_str("<a href=\"#");
            out.push_str(&escape_href(&self.id_prefix));
            out.push_str("fnref-");
            out.push_str(&escape_href(name));
            out.push_str(&extra);
            out.push_str(
                "\" class=\"footnote-backref\" data-footnote-backref data-footnote-backref-idx=\"",
            );
            out.push_str(&fnix.to_string());
            out.push_str(&extra);
            out.push_str("\" aria-label=\"Back to reference ");
            out.push_str(&fnix.to_string());
            out.push_str(&extra);
            out.push_str("\">↩");
            if ref_num > 1 {
                out.push_str(&format!("<sup class=\"footnote-ref\">{ref_num}</sup>"));
            }
            out.push_str("</a>");
        }
        true
    }
}

/// The footnote nodes under some roots, in document order.
struct Notes {
    /// The definitions not inside another definition.
    defs: Vec<NodeId>,
    /// The definitions inside one of `defs`, with its index there.
    nested: Vec<(NodeId, usize)>,
    /// Every reference, with the node holding it.
    refs: Vec<(NodeId, NodeId)>,
}

impl Notes {
    /// One walk in document order finds the definitions the
    /// reference's collection pass sees (it does not descend into a
    /// definition: one inside another belongs to the outer one's
    /// content), the definitions nested inside those, and every
    /// reference (a reference inside a definition counts). A root
    /// holds no definition of its own outside the walk.
    fn of(arena: &Arena<'_>, roots: &[NodeId]) -> Notes {
        let mut notes = Notes {
            defs: Vec::new(),
            nested: Vec::new(),
            refs: Vec::new(),
        };
        // (node, parent, the index in `defs` of the definition
        // holding it)
        let mut stack: Vec<(NodeId, NodeId, Option<usize>)> = roots
            .iter()
            .rev()
            .map(|&root| (root, arena.parent(root).unwrap_or(root), None))
            .collect();
        while let Some((id, parent, outer)) = stack.pop() {
            let mut inside = outer;
            if is_definition(arena, id) {
                match outer {
                    None => {
                        notes.defs.push(id);
                        inside = Some(notes.defs.len() - 1);
                    }
                    Some(index) => notes.nested.push((id, index)),
                }
            } else if is_reference(arena, id) {
                notes.refs.push((id, parent));
            }
            for &child in arena.children(id).iter().rev() {
                stack.push((child, id, inside));
            }
        }
        notes
    }

    /// What the pass's results depend on: each definition's and each
    /// reference's label as written, and which definition holds each
    /// nested one, in document order.
    fn signature(&self, arena: &Arena<'_>) -> (Vec<String>, Vec<(String, usize)>, Vec<String>) {
        (
            self.defs
                .iter()
                .map(|&id| payload_label(arena, id))
                .collect(),
            self.nested
                .iter()
                .map(|&(id, outer)| (payload_label(arena, id), outer))
                .collect(),
            self.refs
                .iter()
                .map(|&(id, _)| payload_label(arena, id))
                .collect(),
        )
    }
}

fn is_definition(arena: &zmark_core::arena::Arena<'_>, id: NodeId) -> bool {
    matches!(arena.kind(id), Node::Extension(ext) if ext.kind == "footnote_definition")
}

fn is_reference(arena: &zmark_core::arena::Arena<'_>, id: NodeId) -> bool {
    matches!(arena.kind(id), Node::Extension(ext) if ext.kind == "footnote_reference")
}

/// The string value of one of an extension node's attributes.
/// The payload attribute `name` on an extension node, or an empty string.
fn payload_label(arena: &Arena<'_>, id: NodeId) -> String {
    if let Node::Extension(ext) = arena.kind(id) {
        if let Some((_, AttrValue::Str(label))) = ext.attrs.iter().find(|(key, _)| key == "label") {
            return label.clone();
        }
    }
    String::new()
}

/// Sets a payload attribute on an extension node, replacing a same-named one.
fn payload_set(arena: &mut Arena<'_>, id: NodeId, name: &'static str, value: AttrValue) {
    // A rerun over an unchanged document sets the values already there;
    // leaving them untouched keeps an update's change record exact.
    if let Node::Extension(ext) = arena.kind(id) {
        if ext
            .attrs
            .iter()
            .any(|(key, now)| key == name && *now == value)
        {
            return;
        }
    }
    if let Node::Extension(ext) = arena.kind_mut(id) {
        if let Some(slot) = ext.attrs.iter_mut().find(|(key, _)| key == name) {
            slot.1 = value;
        } else {
            ext.attrs.push((Name::from_static(name), value));
        }
    }
}

fn attr_int(node: &ExtNode, name: &str) -> Option<i64> {
    match node.attrs.iter().find(|(key, _)| key == name) {
        Some((_, AttrValue::Int(value))) => Some(*value),
        _ => None,
    }
}

fn attr_bool(node: &ExtNode, name: &str) -> bool {
    matches!(
        node.attrs.iter().find(|(key, _)| key == name),
        Some((_, AttrValue::Bool(true)))
    )
}

/// Removes a payload attribute from an extension node, if it is there.
fn payload_remove(arena: &mut Arena<'_>, id: NodeId, name: &str) {
    if !matches!(arena.kind(id), Node::Extension(ext) if ext.attrs.iter().any(|(key, _)| key == name))
    {
        return;
    }
    if let Node::Extension(ext) = arena.kind_mut(id) {
        ext.attrs.retain(|(key, _)| key != name);
    }
}

/// Gives reference `id` the children it renders with: none for a
/// reference that resolves, the literal text it was written as for one
/// whose `label` matches nothing. A reference that already holds them
/// keeps its nodes, so a pass that runs again over the same blocks
/// writes nothing to them (decision 0068).
fn set_literal(arena: &mut Arena<'_>, id: NodeId, label: Option<&str>) {
    let span = arena.span(id);
    let kids = arena.children(id);
    let settled = match label {
        None => kids.is_empty(),
        Some(label) => match kids {
            &[kid] => {
                arena.span(kid) == span
                    && arena.children(kid).is_empty()
                    && matches!(arena.kind(kid), Node::Text(text)
                        if text.len() == label.len() + 3
                            && text.starts_with("[^")
                            && text.ends_with(']')
                            && &text[2..text.len() - 1] == label)
            }
            _ => false,
        },
    };
    if settled {
        return;
    }
    let discarded = arena.take_children(id);
    if !discarded.is_empty() {
        arena.release_subtrees(&discarded);
    }
    if let Some(label) = label {
        let text = arena.alloc(Node::Text(format!("[^{label}]").into()), span);
        arena.push_child(id, text);
    }
}

fn attr_str<'a>(node: &'a zmark_core::extension::ExtNode, name: &str) -> Option<&'a str> {
    node.attrs
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| match value {
            AttrValue::Str(s) => s.as_str(),
            _ => "",
        })
}

/// Bytes forbidden in a footnote label, matching `scan_definition`.
fn is_forbidden_label_byte(b: u8) -> bool {
    matches!(b, b']' | b' ' | b'\t' | b'\r' | b'\n' | 0xFF)
}

/// Whether already-decoded label bytes are non-empty and free of forbidden
/// footnote label bytes (`]`, space, tab, CR, LF, 0xFF).
fn is_valid_decoded_label(bytes: &[u8]) -> bool {
    !bytes.is_empty() && !bytes.iter().copied().any(is_forbidden_label_byte)
}

/// Scans a definition marker at the start of `line`, which begins at
/// the line's first non-space byte. Returns the marker's full length
/// — `[^label]:` plus trailing spaces and tabs — and the raw label's
/// length. The label excludes `]`, space, tab, CR, LF and 0xFF (both raw
/// and decoded once from character references), and must have at least one
/// byte, matching `inline_bracket`.
fn scan_definition(line: &[u8]) -> Option<(usize, usize)> {
    if line.first() != Some(&b'[') || line.get(1) != Some(&b'^') {
        return None;
    }
    let mut i = 2;
    while let Some(&b) = line.get(i) {
        if is_forbidden_label_byte(b) {
            break;
        }
        i += 1;
    }
    let label_len = i - 2;
    if label_len == 0 || line.get(i) != Some(&b']') || line.get(i + 1) != Some(&b':') {
        return None;
    }
    if let Ok(text) = std::str::from_utf8(&line[2..i]) {
        if let std::borrow::Cow::Owned(decoded) = zmark_core::decode_html_entities(text) {
            if !is_valid_decoded_label(decoded.as_bytes()) {
                return None;
            }
        }
    }
    let mut end = i + 2;
    while matches!(line.get(end), Some(b' ') | Some(b'\t')) {
        end += 1;
    }
    Some((end, label_len))
}

/// Normalizes a label the way the reference does: ASCII whitespace
/// trimmed at both ends, then runs of Unicode whitespace collapsed to
/// one space, then — for the folded form used to match labels — full
/// case folding.
fn normalize_preserve(label: &str) -> String {
    let trimmed =
        label.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\u{b}' | '\u{c}' | '\r'));
    let mut out = String::with_capacity(trimmed.len());
    let mut last_was_whitespace = false;
    for c in trimmed.chars() {
        if c.is_whitespace() {
            if !last_was_whitespace {
                last_was_whitespace = true;
                out.push(' ');
            }
        } else {
            last_was_whitespace = false;
            out.push(c);
        }
    }
    out
}

fn normalize_fold(label: &str) -> String {
    crate::fold_u16::case_fold_str(&normalize_preserve(label))
}

#[cfg(feature = "_incremental-seam")]
pub(crate) fn is_canonical_footnotes(any: &dyn Any) -> bool {
    any.downcast_ref::<Footnotes>().is_some()
}

/// The broken-reference problem message prefix. Not part of the stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
pub const BROKEN_REF_PREFIX: &str = BROKEN;

/// Single-source-of-truth decoded footnote label validator (`S2.1.6`).
/// Not part of the stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
#[must_use]
pub fn is_valid_decoded_label_bytes(bytes: &[u8]) -> bool {
    is_valid_decoded_label(bytes)
}

/// Single-source-of-truth case-folded footnote label normalization.
/// Not part of the stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
#[must_use]
pub fn normalize_label_fold(label: &str) -> String {
    normalize_fold(label)
}

/// Single-source-of-truth case-preserved footnote label normalization.
/// Not part of the stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
#[must_use]
pub fn normalize_label_preserve(label: &str) -> String {
    normalize_preserve(label)
}

/// Renders one referenced footnote definition `<li>` item (including any
/// nested definitions it references via placeholders) starting from
/// `(start_ix, start_written)` and returning `(end_ix, end_written)`.
/// If `start_ix == 0`, opens `<section class="footnotes" data-footnotes>\n<ol>\n`.
/// Not part of the stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
pub fn render_footnote_item_with_ix(
    id_prefix: &str,
    start_ix: u32,
    start_written: u32,
    item: &FootnoteItem,
    nested: &[Option<FootnoteItem>],
    out: &mut String,
) -> (u32, u32) {
    let ext = Footnotes {
        state: Mutex::new(RenderState::default()),
        id_prefix: id_prefix.to_owned(),
    };
    let mut state = RenderState {
        ix: start_ix,
        written: start_written,
        deferred: Vec::new(),
        nested: nested.to_vec(),
    };
    ext.write_item(&mut state, item.clone(), out);
    (state.ix, state.written)
}

#[cfg(feature = "_incremental-seam")]
type CapturedFootnote = (Option<FootnoteItem>, Vec<Option<FootnoteItem>>);

/// Internal capture extension reusing [`Footnotes`] rendering to extract a
/// single footnote definition's [`FootnoteItem`] and any nested items from
/// `basic_html::render_with` without emitting the final footer wrapper.
#[cfg(feature = "_incremental-seam")]
struct CaptureFootnotes {
    inner: Footnotes,
    captured: Arc<Mutex<CapturedFootnote>>,
}

#[cfg(feature = "_incremental-seam")]
impl Extension for CaptureFootnotes {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn kinds(&self) -> Vec<KindDecl> {
        self.inner.kinds()
    }

    fn render_instance(
        &self,
        _values: &[(String, zmark_core::extension::OptionValue)],
    ) -> Option<Arc<dyn Extension>> {
        Some(Arc::new(CaptureFootnotes {
            inner: Footnotes {
                state: Mutex::new(RenderState::default()),
                id_prefix: self.inner.id_prefix.clone(),
            },
            captured: Arc::clone(&self.captured),
        }))
    }

    fn render(
        &self,
        node: &zmark_core::extension::ExtNode,
        children: &[RenderedChild<'_>],
        out: &mut String,
    ) {
        self.inner.render(node, children, out);
    }

    fn document_suffix(&self, _out: &mut String) {
        let mut state = self.inner.state.lock().unwrap();
        let item = state.deferred.pop().map(|(_, _, item)| item);
        let nested = std::mem::take(&mut state.nested);
        let mut cap = self.captured.lock().unwrap();
        *cap = (item, nested);
    }
}

/// Builds a temporary `Options` replacing the footnotes extension with a
/// capture wrapper, renders `document`, and returns the captured top-level
/// [`FootnoteItem`] and its nested items. Not part of the stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
pub fn capture_footnote_def_item(
    base_options: &zmark_core::extension::Options,
    id_prefix: &str,
    document: &zmark_core::parser::Document<'_>,
) -> (Option<FootnoteItem>, Vec<Option<FootnoteItem>>) {
    let captured = Arc::new(Mutex::new((None, Vec::new())));
    let mut render_opts = zmark_core::extension::Options::new();
    render_opts.raw_html(base_options.raw_html_policy());
    for ext in base_options.extensions() {
        if ext.name() == "footnotes" {
            render_opts.extension(Arc::new(CaptureFootnotes {
                inner: Footnotes {
                    state: Mutex::new(RenderState::default()),
                    id_prefix: id_prefix.to_owned(),
                },
                captured: Arc::clone(&captured),
            }));
        } else {
            render_opts.extension(Arc::clone(ext));
            for decl in ext.option_decls() {
                if let Some(val) = base_options.extension_option(ext.name(), &decl.name) {
                    let _ = render_opts.set_extension_option(ext.name(), &decl.name, val);
                }
            }
        }
    }
    let _ = zmark_core::basic_html::render_with(document, &render_opts);
    let mut guard = captured.lock().unwrap();
    std::mem::take(&mut *guard)
}

#[cfg(test)]
mod tests {
    use super::{payload_set, set_literal};
    use zmark_core::arena::{Arena, NodeId};
    use zmark_core::extension::{AttrValue, ExtNode, Name};
    use zmark_core::node::Node;
    use zmark_core::span::Span;

    fn reference(arena: &mut Arena<'static>) -> NodeId {
        let kind = Name::from_static("footnote_reference");
        let attrs = Vec::new();
        let node = Node::Extension(Box::new(ExtNode { kind, attrs }));
        arena.alloc(node, Span::new(0, 4))
    }

    #[test]
    fn a_payload_value_replaces_a_different_one() {
        let mut arena = Arena::new();
        let id = reference(&mut arena);
        for value in [1, 2, 2] {
            payload_set(&mut arena, id, "index", AttrValue::Int(value));
            let Node::Extension(node) = arena.kind(id) else {
                panic!("the reference is an extension node");
            };
            let expected = [(Name::from_static("index"), AttrValue::Int(value))];
            assert_eq!(node.attrs, expected);
        }
    }

    /// Whatever a pass between two runs made of a broken reference's
    /// text, the next run writes the text back; the text it wrote
    /// itself stays the same node.
    #[test]
    fn a_broken_reference_gets_its_own_text_back() {
        let mut arena = Arena::new();
        let id = reference(&mut arena);
        set_literal(&mut arena, id, Some("a"));
        let own = arena.children(id).to_vec();
        for other in ["[^b]", "[^ab", "x^a]", "[^]", "[^aa]", ""] {
            arena.set_kind(arena.children(id)[0], Node::Text(other.into()));
            set_literal(&mut arena, id, Some("a"));
            let &[kid] = arena.children(id) else {
                panic!("the reference holds its text alone");
            };
            assert!(matches!(arena.kind(kid), Node::Text(text) if text == "[^a]"));
            assert_ne!(own, [kid], "{other:?}");
        }
        let kid = arena.children(id).to_vec();
        set_literal(&mut arena, id, Some("a"));
        assert_eq!(arena.children(id), kid);
        set_literal(&mut arena, id, None);
        assert!(arena.children(id).is_empty());
    }
}
