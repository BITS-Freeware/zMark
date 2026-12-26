//! The declarative block tier of the extension format (version 1):
//! the `[[block_container]]`, `[[replace]]` and `[[attribute_list]]`
//! entries, compiled onto the core extension API.
//!
//! The tier is two objects. [`BlockTier`] carries the block hooks —
//! one compiled entry per `[[block_container]]`, matched in
//! declaration order — and renders container nodes through the
//! entries' `html` templates. [`PostTier`] carries the post-process
//! pass: `[[replace]]` entries rewrite text nodes in declaration
//! order, and `[[attribute_list]]` entries attach parsed attribute
//! lists to the preceding block or to the preceding inline span.
//! The host composes both, plus the inline tier of `crate::decl_inline`,
//! into one [`zmark_core::extension::Extension`].
//!
//! The semantics follow `docs/extensions/format.md` exactly; the two
//! places where the format leaves the engine's shape open (the
//! attribute list's paragraph-final form, and the info string's
//! rendering) are documented on the implementing functions.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use zmark_core::arena::{Arena, NodeId};
use zmark_core::extension::{
    AttrValue, BlockContinueCtx, BlockStartCtx, CloseCtx, ContinueOutcome, ExtNode, Extension,
    LookCtx, Name, Options, RawHtml, RenderedChild, TreeCtx,
};
use zmark_core::node::{HtmlBlockData, Node};
use zmark_core::parser::parse_with;

use crate::types::{AttributeList, Behavior, Manifest, Replace};

/// The maximum cumulative length factor `apply_replaces` allows per text
/// node across all chained rules (matches `MAX_REPLACE_TO = 128`).
const MAX_REPLACE_EXPANSION: usize = 128;

/// One compiled `[[block_container]]` entry.
#[derive(Debug, Clone)]
struct ContainerRule {
    /// The kind of the container node.
    kind: Name,
    /// The marker run, one character class repeated.
    marker: String,
    /// The word after the marker that opens the container.
    name: String,
    /// The render template, with `{children}` and `{info}`.
    html: String,
    /// The template for the info line's content; empty ignores the info.
    info_html: String,
    /// Whether EOF closes an unclosed container.
    unclosed_ok: bool,
}

/// The state of one open container, kept in its parse frame.
#[derive(Debug)]
struct ContainerState {
    /// The index of the entry this frame belongs to.
    rule: usize,
    /// The info string, trimmed; empty when the fence line had none.
    info: String,
    /// Whether the close hook runs because a close fence matched, as
    /// opposed to the document ending.
    closed_by_fence: bool,
}

/// The declarative block tier: every `[[block_container]]` entry of a
/// manifest, compiled into one set of block hooks.
///
/// Create it with [`BlockTier::from_manifest`]; the host's compiler
/// forwards the hook methods of its [`zmark_core::extension::Extension`]
/// implementation to the tier. The methods carry the same signatures
/// as the trait's hooks.
#[derive(Debug, Clone)]
pub struct BlockTier {
    /// The compiled container entries, in declaration order.
    containers: Vec<ContainerRule>,
}

/// Active render policy captured for container `info_html` rendering:
/// raw HTML policy, nesting limit, and any active HTML filters, without
/// recursively invoking full extensions or adding a wrapper `Extension`
/// vtable.
pub(crate) struct InfoRenderPolicy {
    raw_html: RawHtml,
    max_nesting: Option<usize>,
    filters: Vec<Arc<dyn Extension>>,
}

impl InfoRenderPolicy {
    pub(crate) fn from_options(options: &Options) -> Self {
        let filters = if options.raw_html_policy() == RawHtml::Allow {
            options
                .extensions()
                .iter()
                .filter(|ext| ext.filters_html())
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        Self {
            raw_html: options.raw_html_policy(),
            max_nesting: options.nesting_limit(),
            filters,
        }
    }
}

impl BlockTier {
    /// Compiles the manifest's `[[block_container]]` entries into one
    /// tier.
    ///
    /// A line is offered to the entries in declaration order, and the
    /// first entry whose marker run and name word fit opens the
    /// container. The `kind` each entry names is taken from the
    /// manifest as given; the manifest validator requires it to be a
    /// declared container kind.
    #[must_use]
    pub fn from_manifest(manifest: &Manifest) -> Self {
        let containers: Vec<ContainerRule> = manifest
            .behavior
            .iter()
            .filter_map(|behavior| match behavior {
                Behavior::BlockContainer(entry) => Some(ContainerRule {
                    kind: entry.kind.as_str().into(),
                    marker: entry.marker.clone(),
                    name: entry.name.clone(),
                    html: entry.html.clone(),
                    info_html: entry.info_html.clone(),
                    unclosed_ok: entry.unclosed_ok,
                }),
                _ => None,
            })
            .collect();
        Self { containers }
    }

    /// Whether any container rule renders an `info_html` template.
    #[must_use]
    pub fn has_info_html(&self) -> bool {
        self.containers
            .iter()
            .any(|rule| !rule.info_html.is_empty())
    }

    /// Whether the tier's containers hold blocks: while one is open,
    /// ordinary block parsing continues inside it.
    #[must_use]
    pub fn contains_blocks(&self) -> bool {
        !self.containers.is_empty()
    }

    /// The block-start look: whether a line would open one of the
    /// tier's containers.
    ///
    /// Only an opening fence looks: a close fence must not answer yes,
    /// because a lazy paragraph continuation is joined by exactly the
    /// lines no block start would claim — a close fence under a failed
    /// container prefix joins the paragraph instead of closing, the
    /// way a fenced code fence does inside a block quote.
    #[must_use]
    pub fn block_start_looks(&self, ctx: &LookCtx<'_, '_>) -> bool {
        if ctx.indented {
            return false;
        }
        self.containers
            .iter()
            .any(|rule| scan_open(rule, ctx.line).is_some())
    }

    /// The block-start hook: opens a container on an opening fence
    /// line.
    ///
    /// The fence line is consumed whole; the text after the name word
    /// is the container's info string, kept in the frame's state for
    /// the close hook to render.
    pub fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        if ctx.indented() {
            return;
        }
        let line = ctx.line();
        for (index, rule) in self.containers.iter().enumerate() {
            if let Some(info_at) = scan_open(rule, line) {
                let info = String::from_utf8_lossy(&line[info_at..])
                    .trim_matches(|c: char| c == ' ' || c == '\t')
                    .to_owned();
                let _ = ctx.open_extension(
                    rule.kind.clone(),
                    Box::new(ContainerState {
                        rule: index,
                        info,
                        closed_by_fence: false,
                    }),
                );
                return;
            }
        }
    }

    /// The block-continuation hook: decides whether the line stays
    /// inside the open container.
    ///
    /// A close fence — the exact marker run and nothing after it but
    /// spaces, indented at most three columns — ends the container: the
    /// line is consumed and the hook returns false. A shorter or longer
    /// run does not close. A line that opens a nested container is
    /// counted so the matching close fence passes through to it. Every
    /// other line, including blank lines, continues the container and
    /// is left for the parser to open blocks with inside it.
    pub fn try_continue(&self, ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        let index = match ctx.state::<ContainerState>() {
            Some(state) => state.rule,
            None => return ContinueOutcome::Close,
        };
        let rule = &self.containers[index];
        // A blank line continues the container; the parser's blank-line
        // handling takes the line from here.
        if ctx.line().is_empty() {
            return ContinueOutcome::Continue;
        }
        // Four or more columns of indent is content, never a fence.
        if ctx.indent() > 3 {
            return ContinueOutcome::Continue;
        }
        let line = ctx.line();
        if is_close_fence(rule.marker.as_bytes(), line) {
            // Defer closing until the parser finishes walking open
            // descendants on this line: if a continuing literal leaf
            // (fenced code / HTML block) or an inner container's closing
            // fence consumes the line, this outer container stays open;
            // otherwise the parser fires this callback and closes it.
            ctx.defer_close_if_unused(|state| {
                if let Some(s) = state.downcast_mut::<ContainerState>() {
                    s.closed_by_fence = true;
                }
            });
            return ContinueOutcome::Continue;
        }
        ContinueOutcome::Continue
    }

    /// The block-close hook: stores the raw info string for render-time
    /// rendering under the active render policy, and records an unclosed
    /// container the format calls an error.
    ///
    /// With `unclosed_ok = false`, a container the document end closed
    /// carries a `parse_problem` attribute; the node's span already
    /// starts at the open fence line, which is the span the format
    /// asks the error to carry.
    pub fn close(&self, state: &mut dyn std::any::Any, ctx: &mut CloseCtx<'_, '_>) {
        let Some(state) = state.downcast_mut::<ContainerState>() else {
            return;
        };
        let rule = &self.containers[state.rule];
        if !state.info.is_empty() && !rule.info_html.is_empty() {
            set_ext_attr(ctx.arena, ctx.node, "info", state.info.clone());
        }
        if !state.closed_by_fence && !rule.unclosed_ok {
            set_ext_attr(
                ctx.arena,
                ctx.node,
                "parse_problem",
                "unclosed block container".to_owned(),
            );
        }
    }

    /// Renders one of the tier's container nodes: the entry's `html`
    /// template with `{children}` replaced by the children's block HTML
    /// and `{info}` by the info string rendered under the active render
    /// policy — empty when the entry ignores the info or the container
    /// had none.
    pub fn render(&self, node: &ExtNode, children: &[RenderedChild<'_>], out: &mut String) {
        self.render_with_policy(node, children, out, None);
    }

    pub(crate) fn render_with_policy(
        &self,
        node: &ExtNode,
        children: &[RenderedChild<'_>],
        out: &mut String,
        policy: Option<&InfoRenderPolicy>,
    ) {
        let Some(rule) = self.containers.iter().find(|rule| rule.kind == node.kind) else {
            return;
        };
        let info = if rule.info_html.is_empty() {
            String::new()
        } else {
            ext_attr_str(node, "info")
                .filter(|raw| !raw.is_empty())
                .map(|raw| render_info(&raw, &rule.info_html, policy))
                .unwrap_or_default()
        };
        crate::template::substitute(
            &rule.html,
            &mut |name, ctx, dst| match name {
                "children" => {
                    if ctx == crate::template::SubstContext::Text {
                        for child in children {
                            dst.push_str(&child.html);
                        }
                    }
                    true
                }
                "info" => {
                    if ctx == crate::template::SubstContext::Text {
                        dst.push_str(&info);
                    }
                    true
                }
                _ => false,
            },
            out,
        );
    }
}

/// Scans `line` — the bytes from the line's first non-space byte — for
/// an opening fence of `rule`: the exact marker run, optional spaces
/// and tabs, the name word, and a word boundary after it.
///
/// Returns the byte offset where the info string starts, just past the
/// name and any following spaces. A longer marker run does not open;
/// a byte other than a space right after the name means the word is a
/// prefix of something else and the line stays ordinary text.
fn scan_open(rule: &ContainerRule, line: &[u8]) -> Option<usize> {
    let marker = rule.marker.as_bytes();
    if !line.starts_with(marker) || line.get(marker.len()) == Some(&marker[0]) {
        return None;
    }
    let mut at = marker.len();
    while matches!(line.get(at), Some(b' ' | b'\t')) {
        at += 1;
    }
    let name = rule.name.as_bytes();
    if !line[at..].starts_with(name) {
        return None;
    }
    at += name.len();
    if let Some(byte) = line.get(at) {
        if !matches!(byte, b' ' | b'\t') {
            return None;
        }
    }
    while matches!(line.get(at), Some(b' ' | b'\t')) {
        at += 1;
    }
    Some(at)
}

/// Whether `line` — from the line's first non-space byte — is a close
/// fence for `marker`: the exact marker run with nothing after it but
/// spaces and tabs. A shorter or longer run does not close.
fn is_close_fence(marker: &[u8], line: &[u8]) -> bool {
    if !line.starts_with(marker) || line.get(marker.len()) == Some(&marker[0]) {
        return false;
    }
    line[marker.len()..]
        .iter()
        .all(|byte| matches!(byte, b' ' | b'\t'))
}

/// Applies active raw-HTML filters to one HTML literal, escaping `<` to
/// `&lt;` whenever any filter denies the tag starting there.
fn filter_html_literal(literal: &str, filters: &[Arc<dyn Extension>]) -> Option<String> {
    let bytes = literal.as_bytes();
    let mut out = String::new();
    let mut emitted = 0usize;
    let mut scan = 0usize;
    let mut changed = false;
    while let Some(rel) = literal[scan..].find('<') {
        let at = scan + rel;
        if !filters.iter().all(|ext| ext.html_filter(&bytes[at..])) {
            if !changed {
                out.reserve(literal.len() + 3);
                changed = true;
            }
            out.push_str(&literal[emitted..at]);
            out.push_str("&lt;");
            emitted = at + 1;
        }
        scan = at + 1;
    }
    if changed {
        out.push_str(&literal[emitted..]);
        Some(out)
    } else {
        None
    }
}

/// Renders the info string through `template` under `policy` (or
/// `Options::safe()` when no render policy was attached): the info is
/// parsed as a one-off document — one line, so its content is inline —
/// and the rendered paragraph HTML is unwrapped to the inline form the
/// info line carries. An info shaped like a block start keeps its block
/// rendering; the format leaves that one shape open.
fn render_info(info: &str, template: &str, policy: Option<&InfoRenderPolicy>) -> String {
    let opts = match policy {
        Some(policy) => {
            let mut sub = Options::new();
            sub.raw_html(policy.raw_html);
            if let Some(depth) = policy.max_nesting {
                sub.max_nesting(depth);
            }
            sub
        }
        None => Options::safe(),
    };
    let mut doc = parse_with(info, &opts);
    if let Some(policy) = policy.filter(|p| p.raw_html == RawHtml::Allow && !p.filters.is_empty()) {
        let mut stack = vec![doc.root];
        while let Some(id) = stack.pop() {
            stack.extend(doc.arena.children(id).iter().copied());
            match doc.arena.kind(id) {
                Node::HtmlBlock(data) => {
                    if let Some(filtered) = filter_html_literal(&data.literal, &policy.filters) {
                        let kind = data.kind;
                        doc.arena.set_kind(
                            id,
                            Node::HtmlBlock(Box::new(HtmlBlockData {
                                kind,
                                literal: Cow::Owned(filtered),
                            })),
                        );
                    }
                }
                Node::InlineHtml(literal) => {
                    if let Some(filtered) = filter_html_literal(literal, &policy.filters) {
                        doc.arena
                            .set_kind(id, Node::InlineHtml(Cow::Owned(filtered)));
                    }
                }
                _ => {}
            }
        }
    }
    let rendered = zmark_core::basic_html::render_with(&doc, &opts);
    let trimmed = rendered.trim_end_matches('\n');
    let inline = match trimmed
        .strip_prefix("<p>")
        .and_then(|rest| rest.strip_suffix("</p>"))
    {
        Some(inner) => inner.to_owned(),
        None => trimmed.to_owned(),
    };
    let mut out = String::with_capacity(template.len());
    crate::template::substitute(
        template,
        &mut |name, ctx, dst| {
            if name == "info" {
                if ctx == crate::template::SubstContext::Text {
                    dst.push_str(&inline);
                }
                true
            } else {
                false
            }
        },
        &mut out,
    );
    out
}

/// The declarative post-process tier: the `[[replace]]` and
/// `[[attribute_list]]` entries of a manifest, compiled into one
/// post-process pass.
///
/// Create it with [`PostTier::from_manifest`]; the host's compiler
/// forwards [`zmark_core::extension::Extension::post_process`] to
/// [`PostTier::post_process`].
#[derive(Debug, Clone)]
pub struct PostTier {
    /// The compiled replacement entries, in declaration order.
    replaces: Vec<Replace>,
    /// The compiled attribute-list entries, in declaration order.
    attr_lists: Vec<AttributeList>,
    /// The inline span kinds an inline attribute list may attach to,
    /// from the manifest's `[[inline_span]]` entries.
    span_kinds: Vec<String>,
}

impl PostTier {
    /// Compiles the manifest's `[[replace]]` and `[[attribute_list]]`
    /// entries into one post-process tier.
    ///
    /// Replacement entries keep their declaration order; attribute-list
    /// entries are tried in declaration order, the first whose prefix
    /// and suffix fit the text claiming the list. The inline span kinds
    /// come from the manifest's `[[inline_span]]` entries, whose spans
    /// an inline list attaches to.
    #[must_use]
    pub fn from_manifest(manifest: &Manifest) -> Self {
        let mut replaces = Vec::new();
        let mut attr_lists = Vec::new();
        let mut span_kinds = Vec::new();
        for behavior in &manifest.behavior {
            match behavior {
                Behavior::Replace(entry) => replaces.push(entry.clone()),
                Behavior::AttributeList(entry) => attr_lists.push(entry.clone()),
                Behavior::InlineSpan(entry) => span_kinds.push(entry.kind.clone()),
                _ => {}
            }
        }
        Self {
            replaces,
            attr_lists,
            span_kinds,
        }
    }

    /// The post-process pass.
    ///
    /// The passes run in the format's section order: replacements
    /// first, then attribute lists. Replacement never reaches code or
    /// raw HTML because those live in node kinds of their own — the
    /// pass touches `Node::Text` nodes only, and no such node exists
    /// inside a code span, a code block or raw HTML. Attribute lists
    /// attach block by block and then span by span.
    pub fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        if !self.replaces.is_empty() {
            apply_replaces(ctx.arena, ctx.root, ctx.source, &self.replaces);
        }
        if !self.attr_lists.is_empty() {
            for parent in walk_all(ctx.arena, ctx.root) {
                attach_block_attr_lists(ctx.arena, ctx.source, parent, &self.attr_lists);
            }
            for parent in walk_all(ctx.arena, ctx.root) {
                attach_inline_attr_lists(
                    ctx.arena,
                    ctx.source,
                    parent,
                    &self.span_kinds,
                    &self.attr_lists,
                );
            }
        }
    }
}

/// One parsed item of an attribute list.
#[derive(Debug, Clone, PartialEq)]
enum AttrItem {
    /// `#name` sets the `id`.
    Id(String),
    /// `.name` appends to the `class`.
    Class(String),
    /// `key=value` sets `key` to the value.
    Pair(String, String),
    /// A bare `key` sets `key` to the empty string.
    Flag(String),
}

/// Applies the replacement entries to every text node under `root`,
/// in order, each on the result of the previous. Growth is bounded
/// before allocation against each top-level block's original source
/// span: each text node is capped at `MAX_REPLACE_EXPANSION` times its
/// original source span length and total text across all `Node::Text`
/// nodes in each top-level block is capped at `MAX_REPLACE_EXPANSION`
/// times that block's source span length. Keeping the cap strictly
/// block-local prevents exponential expansion within one package or
/// across composed packages (even after an intermediate pass splits
/// text nodes) while preserving `Incremental::BlockLocalPass` parity.
fn apply_replaces(arena: &mut Arena<'_>, root: NodeId, source: &str, rules: &[Replace]) {
    let top_blocks: Vec<NodeId> = arena.children(root).to_vec();
    for block_id in top_blocks {
        let block_span = arena.span(block_id);
        let block_span_len = block_span
            .end
            .min(source.len())
            .saturating_sub(block_span.start.min(source.len()));
        let block_cap = block_span_len.saturating_mul(MAX_REPLACE_EXPANSION);
        let nodes = walk_all(arena, block_id);
        let mut block_text_bytes: usize = nodes
            .iter()
            .filter_map(|&id| match arena.kind(id) {
                Node::Text(cow) => Some(cow.len()),
                _ => None,
            })
            .fold(0usize, usize::saturating_add);
        for id in nodes {
            let Node::Text(cow) = arena.kind(id) else {
                continue;
            };
            let mut text = cow.to_string();
            let original = text.clone();
            let span = arena.span(id);
            let span_len = span
                .end
                .min(source.len())
                .saturating_sub(span.start.min(source.len()))
                .min(block_span_len);
            let node_cap = if span_len > 0 {
                span_len.saturating_mul(MAX_REPLACE_EXPANSION)
            } else {
                block_cap
            };
            for rule in rules {
                if rule.from.is_empty() {
                    continue;
                }
                let growth = rule.to.len().saturating_sub(rule.from.len());
                if growth > 0 {
                    let count = if rule.once {
                        usize::from(text.contains(&rule.from))
                    } else {
                        text.matches(&rule.from).count()
                    };
                    let added = count.saturating_mul(growth);
                    let new_len = text.len().saturating_add(added);
                    let new_block_total = block_text_bytes.saturating_add(added);
                    if new_len > node_cap || new_block_total > block_cap {
                        break;
                    }
                }
                let prev_len = text.len();
                if rule.once {
                    if let Some(at) = text.find(&rule.from) {
                        text.replace_range(at..at + rule.from.len(), &rule.to);
                    }
                } else {
                    text = text.replace(&rule.from, &rule.to);
                }
                block_text_bytes = block_text_bytes
                    .saturating_sub(prev_len)
                    .saturating_add(text.len());
            }
            if text != original {
                arena.set_kind(id, Node::Text(Cow::Owned(text)));
            }
        }
    }
}

/// The ids of every node under `root`, in pre-order.
fn walk_all(arena: &Arena<'_>, root: NodeId) -> Vec<NodeId> {
    let mut order = Vec::new();
    let mut work = vec![root];
    while let Some(id) = work.pop() {
        order.push(id);
        let children: Vec<NodeId> = arena.children(id).to_vec();
        work.extend(children.into_iter().rev());
    }
    order
}

/// What a paragraph's final line holds, as an attribute list goes.
enum FinalLine {
    /// No list: the paragraph stays as it is.
    Plain,
    /// The paragraph is exactly one list line.
    Whole(Vec<AttrItem>),
    /// Content, a soft break and then one list line, which is as many
    /// trailing text nodes as counted here.
    Tail(Vec<AttrItem>, usize),
}

/// Reads the final line of `paragraph` as an attribute list.
///
/// The line's content is read off the paragraph's trailing text nodes
/// — the inline parser splits a line's text into several nodes (at an
/// entity's `&`, for one), so one node is not one line — walking back
/// until the last soft break. A paragraph whose trailing inline
/// content is not plain text cannot carry a list this way.
fn final_line(
    arena: &Arena<'_>,
    source: &str,
    paragraph: NodeId,
    rules: &[AttributeList],
) -> FinalLine {
    let children = arena.children(paragraph);
    let mut trailing = 0usize;
    let mut softbreak = false;
    for child in children.iter().rev() {
        match arena.kind(*child) {
            Node::Text(_) => trailing += 1,
            Node::SoftBreak => {
                softbreak = true;
                break;
            }
            _ => return FinalLine::Plain,
        }
    }
    let line = joined_text(arena, source, &children[children.len() - trailing..]);
    match parse_whole_list(rules, &line) {
        None => FinalLine::Plain,
        Some(items) if softbreak => FinalLine::Tail(items, trailing),
        Some(items) => FinalLine::Whole(items),
    }
}

/// Stands for a quotation mark that a character reference gave, which is
/// part of a value and does not end it. No text holds a NUL: the parser
/// replaces each with U+FFFD.
const QUOTE_BY_REFERENCE: char = '\0';

/// The text of the text nodes `nodes`, joined, with
/// [`QUOTE_BY_REFERENCE`] for a quotation mark written as a reference.
/// The inline parse has decoded the references, and gives each a node of
/// its own.
fn joined_text(arena: &Arena<'_>, source: &str, nodes: &[NodeId]) -> String {
    let mut joined = String::new();
    for &node in nodes {
        let Node::Text(text) = arena.kind(node) else {
            continue;
        };
        let span = arena.span(node);
        let written = source.get(span.start..span.end);
        if text == "\"" && written.is_some_and(|written| written.starts_with('&')) {
            joined.push(QUOTE_BY_REFERENCE);
        } else {
            joined.push_str(text);
        }
    }
    joined
}

/// Attaches the attribute lists of `parent`'s paragraphs whose final
/// line is exactly one list, following the format's paragraph-final
/// rule.
///
/// A list that parses is consumed and merged: when the paragraph holds
/// nothing but the list line, the attributes go to the paragraph's
/// preceding sibling block and the spent paragraph is removed; when the
/// paragraph has content before the list line, the attributes go to
/// the paragraph itself and the list line is dropped — the list
/// terminates the block it sits inside, which is the paragraph here.
/// A list with no preceding sibling to attach to stays literal text.
///
/// One pass over the children: the items a block collects are merged
/// once, and the child list is set once, so many lists in one container
/// cost their own length and no more (decision 0094).
fn attach_block_attr_lists(
    arena: &mut Arena<'_>,
    source: &str,
    parent: NodeId,
    rules: &[AttributeList],
) {
    let children = arena.children(parent).to_vec();
    if !children
        .iter()
        .any(|child| matches!(arena.kind(*child), Node::Paragraph))
    {
        return;
    }
    let mut kept: Vec<NodeId> = Vec::with_capacity(children.len());
    // The items the last block kept has collected so far.
    let mut items: Vec<AttrItem> = Vec::new();
    for child in children {
        let line = match arena.kind(child) {
            Node::Paragraph => final_line(arena, source, child, rules),
            _ => FinalLine::Plain,
        };
        let own = match line {
            FinalLine::Whole(list) if !kept.is_empty() => {
                items.extend(list);
                continue;
            }
            FinalLine::Tail(list, trailing) => {
                // The list line goes, and the soft break before it.
                for _ in 0..=trailing {
                    arena.pop_child(child);
                }
                list
            }
            FinalLine::Plain | FinalLine::Whole(_) => Vec::new(),
        };
        if let Some(&target) = kept.last() {
            merge_attributes(arena, target, &items);
        }
        items = own;
        kept.push(child);
    }
    if let Some(&target) = kept.last() {
        merge_attributes(arena, target, &items);
    }
    arena.set_children_from(parent, &kept);
}

/// Attaches an attribute list to each inline span among `parent`'s
/// children when text follows it with the list at its start:
/// `span{.class}` with the list immediately after the span's closing
/// delimiter.
///
/// The following siblings are joined for the parse — the inline pass
/// may split one text run into several nodes (`{color=red}` splits at
/// `=`) — and the consumed prefix is written back over the nodes it
/// covered. A space or the line's end must follow the list, so
/// `{.class}` only attaches where the list ends the token. The
/// attributes merge into the span node's own attribute list, the
/// channel the declared kind names for extension targets.
fn attach_inline_attr_lists(
    arena: &mut Arena<'_>,
    source: &str,
    parent: NodeId,
    span_kinds: &[String],
    rules: &[AttributeList],
) {
    let is_span = |arena: &Arena<'_>, id: NodeId| match arena.kind(id) {
        Node::Extension(ext) => span_kinds.iter().any(|kind| ext.kind == *kind),
        _ => false,
    };
    let children = arena.children(parent).to_vec();
    if !children.iter().any(|child| is_span(arena, *child)) {
        return;
    }
    let mut kept: Vec<NodeId> = Vec::with_capacity(children.len());
    let mut at = 0;
    while at < children.len() {
        let child = children[at];
        kept.push(child);
        at += 1;
        if !is_span(arena, child) {
            continue;
        }
        // The run of text nodes after the span; the parse runs over
        // their concatenation.
        let run = children[at..]
            .iter()
            .take_while(|next| matches!(arena.kind(**next), Node::Text(_)))
            .count();
        let joined = joined_text(arena, source, &children[at..at + run]);
        let Some((items, rest)) = parse_prefixed_list(rules, &joined) else {
            continue;
        };
        if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
            continue;
        }
        merge_attributes(arena, child, &items);
        // Rewrite the run: drop the nodes fully under the consumed
        // prefix, trim the one holding the boundary, keep the tail
        // beyond it.
        let mut left = joined.len() - rest.len();
        while left > 0 {
            let Node::Text(text) = arena.kind(children[at]) else {
                unreachable!("counted as text above");
            };
            if text.len() > left {
                let keep = text[left..].to_owned();
                arena.set_kind(children[at], Node::Text(Cow::Owned(keep)));
                break;
            }
            left -= text.len();
            at += 1;
        }
    }
    arena.set_children_from(parent, &kept);
}

/// Parses `text` as one whole attribute list under the first fitting
/// rule: the list must cover the whole text, as a standalone line's
/// content does.
fn parse_whole_list(rules: &[AttributeList], text: &str) -> Option<Vec<AttrItem>> {
    for rule in rules {
        if let Some((items, rest)) = parse_one_list(rule, text) {
            if rest.is_empty() {
                return Some(items);
            }
        }
    }
    None
}

/// Parses `text` as a leading attribute list under the first fitting
/// rule, returning the items and the text after the list's suffix.
fn parse_prefixed_list<'t>(
    rules: &[AttributeList],
    text: &'t str,
) -> Option<(Vec<AttrItem>, &'t str)> {
    for rule in rules {
        if let Some((items, rest)) = parse_one_list(rule, text) {
            return Some((items, rest));
        }
    }
    None
}

/// Parses `text` as one list under `rule`, returning the items and the
/// text after the list's suffix.
fn parse_one_list<'t>(rule: &AttributeList, text: &'t str) -> Option<(Vec<AttrItem>, &'t str)> {
    let mut rest = text.strip_prefix(&rule.prefix)?;
    let mut items = Vec::new();
    loop {
        rest = rest.trim_start_matches([' ', '\t']);
        if let Some(after) = rest.strip_prefix(&rule.suffix) {
            return Some((items, after));
        }
        if items.len() >= 32 {
            // Over the entry cap the list is not a list.
            return None;
        }
        let (item, after) = parse_one_item(rest, &rule.suffix)?;
        items.push(item);
        rest = after;
    }
}

/// Parses one attribute-list item at the start of `rest`, returning it
/// and the text after it.
fn parse_one_item<'t>(rest: &'t str, suffix: &str) -> Option<(AttrItem, &'t str)> {
    let bytes = rest.as_bytes();
    match bytes.first()? {
        b'#' | b'.' => {
            let name_len = ident_len(&bytes[1..]);
            if name_len == 0 {
                return None;
            }
            let name = rest[1..1 + name_len].to_owned();
            let item = if bytes[0] == b'#' {
                AttrItem::Id(name)
            } else {
                AttrItem::Class(name)
            };
            Some((item, &rest[1 + name_len..]))
        }
        _ => {
            let key_len = ident_len(bytes);
            if key_len == 0 {
                return None;
            }
            let key = rest[..key_len].to_owned();
            let rest = &rest[key_len..];
            match rest.strip_prefix('=') {
                Some(after) => {
                    let (value, rest) = parse_value(after, suffix)?;
                    Some((
                        AttrItem::Pair(key, value.replace(QUOTE_BY_REFERENCE, "\"")),
                        rest,
                    ))
                }
                None => Some((AttrItem::Flag(key), rest)),
            }
        }
    }
}

/// Parses a `key=`'s value: double-quoted with no escapes, or unquoted
/// up to the next space, tab or the list's suffix.
fn parse_value<'t>(rest: &'t str, suffix: &str) -> Option<(String, &'t str)> {
    if let Some(quoted) = rest.strip_prefix('"') {
        let end = quoted.find('"')?;
        return Some((quoted[..end].to_owned(), &quoted[end + 1..]));
    }
    let mut end = rest.len();
    for (at, character) in rest.char_indices() {
        if matches!(character, ' ' | '\t') || rest[at..].starts_with(suffix) {
            end = at;
            break;
        }
    }
    Some((rest[..end].to_owned(), &rest[end..]))
}

/// The length of the identifier or key at the start of `bytes`:
/// `[A-Za-z:._-]+` as the format's grammar spells it.
fn ident_len(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .take_while(|byte| {
            matches!(
                **byte,
                b'A'..=b'Z' | b'a'..=b'z' | b':' | b'.' | b'_' | b'-'
            )
        })
        .count()
}

/// Merges parsed attribute items into `target`'s attributes.
///
/// `#id` sets, `.class` appends space-separated, `key=value` sets and
/// a bare `key` sets the empty string. An extension target carries its
/// attributes in the node — the channel the `[[attribute_list]]`
/// entry's declared kind names — and a core target takes them through
/// the arena's attribute table, which the core renderer reads for the
/// kinds that render attributes.
fn merge_attributes(arena: &mut Arena<'_>, target: NodeId, items: &[AttrItem]) {
    if items.is_empty() {
        return;
    }
    let is_ext = matches!(arena.kind(target), Node::Extension(_));
    let mut attrs = match arena.kind(target) {
        Node::Extension(ext) => ext.attrs.clone(),
        _ => arena.attrs(target).to_vec(),
    };
    let mut places: HashMap<String, usize> = HashMap::new();
    for (at, (name, _)) in attrs.iter().enumerate() {
        places.entry(name.to_string()).or_insert(at);
    }
    for item in items {
        let (name, value) = match item {
            AttrItem::Id(value) => ("id", value.as_str()),
            AttrItem::Class(value) => ("class", value.as_str()),
            AttrItem::Pair(key, value) => (key.as_str(), value.as_str()),
            AttrItem::Flag(key) => (key.as_str(), ""),
        };
        if is_ext && matches!(name, "info" | "parse_problem") {
            continue;
        }
        let Some(&at) = places.get(name) else {
            places.insert(name.to_owned(), attrs.len());
            attrs.push((name.into(), AttrValue::Str(value.to_owned())));
            continue;
        };
        match (&mut attrs[at].1, item) {
            // A class joins the ones before it, space-separated.
            (AttrValue::Str(classes), AttrItem::Class(_)) => {
                classes.push(' ');
                classes.push_str(value);
            }
            (slot, _) => *slot = AttrValue::Str(value.to_owned()),
        }
    }
    match arena.kind(target) {
        Node::Extension(ext) => {
            let kind = ext.kind.clone();
            arena.set_kind(target, Node::Extension(Box::new(ExtNode { kind, attrs })));
        }
        _ => arena.set_attrs(target, attrs),
    }
}

/// The string value of `name` on an extension node's attributes.
fn ext_attr_str(node: &ExtNode, name: &str) -> Option<String> {
    node.attrs
        .iter()
        .find(|(attr, _)| attr == name)
        .and_then(|(_, value)| match value {
            AttrValue::Str(text) => Some(text.clone()),
            _ => None,
        })
}

/// Sets one attribute on an extension node, replacing an existing
/// value for the name.
fn set_ext_attr(arena: &mut Arena<'_>, target: NodeId, name: &str, value: String) {
    let (kind, mut attrs) = match arena.kind(target) {
        Node::Extension(ext) => (ext.kind.clone(), ext.attrs.clone()),
        _ => return,
    };
    match attrs.iter_mut().find(|(attr, _)| attr == name) {
        Some(slot) => slot.1 = AttrValue::Str(value),
        None => attrs.push((name.into(), AttrValue::Str(value))),
    }
    arena.set_kind(target, Node::Extension(Box::new(ExtNode { kind, attrs })));
}

#[cfg(test)]
mod private_tests {
    use super::*;

    #[test]
    fn list_parses_across_the_inline_pass_splits() {
        // The inline pass splits `a ==x=={color=red} b` into text nodes
        // at the `=`; the joined run must parse as one list.
        let rules = [AttributeList {
            kind: "hl".to_owned(),
            prefix: "{:".to_owned(),
            suffix: "}".to_owned(),
        }];
        let (items, rest) = parse_prefixed_list(&rules, "{:color=red} b").unwrap();
        assert_eq!(
            items,
            vec![AttrItem::Pair("color".to_owned(), "red".to_owned())]
        );
        assert_eq!(rest, " b");
    }

    #[test]
    fn block_container_children_and_info_suppress_raw_html_in_attr_context() {
        let manifest = Manifest {
            extension: crate::types::Extension {
                name: "block-test".into(),
                version: "1.0.0".into(),
                format: "1.0".into(),
                description: String::new(),
                license: "MIT".into(),
                homepage: None,
                hooks: Vec::new(),
                after: Vec::new(),
                conflicts: Vec::new(),
            },
            kinds: vec![crate::types::KindEntry {
                kind: "note".into(),
                container: true,
                inline_text: false,
                attrs: Vec::new(),
            }],
            options: std::collections::BTreeMap::new(),
            behavior: vec![Behavior::BlockContainer(crate::types::BlockContainer {
                kind: "note".into(),
                marker: ":::".into(),
                name: "note".into(),
                html: "<div data-c=\"{children}\" data-i=\"{info}\">{info}{children}</div>".into(),
                info_html: "<span data-nested=\"{info}\">{info}</span>".into(),
                unclosed_ok: true,
            })],
            wasm: None,
            host: false,
        };
        let mut opts = Options::new();
        opts.extension(crate::compile::compile(manifest));
        let doc = parse_with(":::note *title*\nbody\n:::\n", &opts);
        let out = zmark_core::basic_html::render_with(&doc, &opts);
        assert_eq!(
            out,
            "<div data-c=\"\" data-i=\"\"><span data-nested=\"\"><em>title</em></span><p>body</p>\n</div>"
        );
    }
}
