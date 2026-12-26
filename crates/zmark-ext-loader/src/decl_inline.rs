//! The declarative inline tier of the extension format (version 1):
//! `[[inline_span]]` and `[[wiki_link]]` entries, compiled onto the
//! core extension API.
//!
//! The tier is one [`Extension`]. The span entries share the delimiter
//! machinery the emphasis parser drives
//! ([`InlineTriggerCtx::scan_run`] plus [`InlineTriggerCtx::push_delim`]),
//! so pairing, flanking, the rule of three and backslash escapes come
//! from the engine; the tier decides, per run, which entry owns the
//! trigger byte and whether the run may open or close. Wiki entries
//! claim bracket groups the link parser did not match. Entries with
//! `multiline = false` unwrap to literal delimiter text in
//! post-processing when their content crossed a soft break. Rendering
//! substitutes the entry's `html` template: `{children}` for the
//! span's inline children (or the wiki's label), `{target}` for the
//! wiki's percent-encoded target, and one `{name}` slot per declared
//! attribute the node carries — absent attributes render empty.

use zmark_core::arena::{Arena, NodeId};
use zmark_core::extension::{
    AttrValue, ExtNode, Extension, InlineBracketCtx, InlineTriggerCtx, KindDecl, Name,
    RenderedChild, TreeCtx,
};
use zmark_core::node::Node;
use zmark_core::span::Span;

use crate::types::{Behavior, Manifest};

/// One compiled `[[inline_span]]` entry.
#[derive(Debug, Clone)]
struct SpanRule {
    /// The node kind the span wraps its content into.
    kind: Name,
    /// The opening delimiter, one to sixteen bytes.
    open: String,
    /// The closing delimiter, one to sixteen bytes.
    close: String,
    /// The render template.
    html: String,
    /// Whether an opener-flanking run may open the span.
    can_open: bool,
    /// Whether a closer-flanking run may close the span.
    can_close: bool,
    /// Whether the span may cross soft breaks.
    multiline: bool,
    /// Whether the span's delimiters follow the inline math border
    /// rules instead of the general delimiter rules.
    math: bool,
}

/// One compiled `[[wiki_link]]` entry.
#[derive(Debug, Clone)]
struct WikiRule {
    /// The node kind the link becomes.
    kind: Name,
    /// The bracket prefix, `[[` by default. The group's own `[`
    /// consumes the prefix's first byte, so the group's content must
    /// start with the prefix's remainder.
    prefix: String,
    /// The bracket suffix, `]]` by default. The group's `]` is the
    /// suffix's last byte, so the group's content must end with the
    /// suffix's remainder.
    suffix: String,
    /// The render template.
    html: String,
}

/// The declarative inline extension: every `[[inline_span]]` and
/// `[[wiki_link]]` entry of a manifest, compiled into one extension.
///
/// Create it with [`InlineTier::from_manifest`] and register it on the
/// core [`zmark_core::extension::Options`] like any other extension.
#[derive(Debug, Clone)]
pub struct InlineTier {
    /// The extension's name, taken from the manifest.
    name: String,
    /// The manifest's node kinds, in declaration order.
    kinds: Vec<KindDecl>,
    /// The compiled span entries, in declaration order.
    spans: Vec<SpanRule>,
    /// The compiled wiki entries, in declaration order.
    wikis: Vec<WikiRule>,
    /// The span entries' trigger bytes, deduplicated in first-seen
    /// order.
    triggers: Vec<u8>,
}

impl InlineTier {
    /// Compiles the manifest's inline entries into one extension.
    ///
    /// Entries are matched in declaration order everywhere: the first
    /// entry sharing a trigger byte owns each run it accepts, and the
    /// first wiki entry whose brackets fit a group claims it.
    ///
    /// A span entry whose `open` is empty contributes no trigger byte
    /// and can never fire; the manifest validator rejects empty
    /// delimiters first, and an entry whose kind the `[[kinds]]` table
    /// omits.
    #[must_use]
    pub fn from_manifest(manifest: &Manifest) -> Self {
        let spans: Vec<SpanRule> = manifest
            .behavior
            .iter()
            .filter_map(|behavior| match behavior {
                Behavior::InlineSpan(span) => Some(SpanRule {
                    kind: span.kind.as_str().into(),
                    open: span.open.clone(),
                    close: span.close.clone(),
                    html: span.html.clone(),
                    can_open: span.can_open,
                    can_close: span.can_close,
                    multiline: span.multiline,
                    math: span.math,
                }),
                _ => None,
            })
            .collect();
        let wikis: Vec<WikiRule> = manifest
            .behavior
            .iter()
            .filter_map(|behavior| match behavior {
                Behavior::WikiLink(wiki) => Some(WikiRule {
                    kind: wiki.kind.as_str().into(),
                    prefix: wiki.prefix.clone(),
                    suffix: wiki.suffix.clone(),
                    html: wiki.html.clone(),
                }),
                _ => None,
            })
            .collect();
        let mut triggers: Vec<u8> = Vec::new();
        for span in &spans {
            if is_symmetric_single_byte(span) {
                let byte = span.open.as_bytes()[0];
                if !triggers.contains(&byte) {
                    triggers.push(byte);
                }
            }
        }
        Self {
            name: manifest.extension.name.clone(),
            kinds: manifest
                .kinds
                .iter()
                .map(|entry| KindDecl {
                    kind: entry.kind.clone(),
                    container: entry.container,
                    inline_text: entry.inline_text,
                    attrs: entry.attrs.clone(),
                })
                .collect(),
            spans,
            wikis,
            triggers,
        }
    }
}

impl Extension for InlineTier {
    fn name(&self) -> &str {
        &self.name
    }

    fn kinds(&self) -> Vec<KindDecl> {
        self.kinds.clone()
    }

    fn inline_triggers(&self) -> &[u8] {
        &self.triggers
    }

    fn inline_skip_bytes(&self) -> &[u8] {
        // Every trigger byte opens or closes a span entry, and spans
        // pair as emphasis does, so emphasis looks through them.
        &self.triggers
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        let byte = ctx.byte();
        let rest = ctx.rest_of_line();
        for span in &self.spans {
            if !is_symmetric_single_byte(span) {
                continue;
            }
            let ob = span.open.as_bytes();
            // Bounded non-consuming lookahead (O(open.len()) <= 16 bytes):
            // a run shorter than `open` is not an occurrence of this rule,
            // so later rules sharing the trigger byte can still inspect it.
            if ob[0] != byte || !rest.starts_with(ob) {
                continue;
            }
            let mut run = ctx.scan_run();
            let can_open =
                run.can_open && span.can_open && (!span.math || math_open_allowed(ctx, run.length));
            let can_close = run.can_close && span.can_close;
            if can_open || can_close {
                // The stack cell carries the refined flags, not the raw
                // flanking verdicts: the math guards narrow them, and a
                // narrower run must not match as an opener or closer the
                // entry declined.
                run.can_open = can_open;
                run.can_close = can_close;
                ctx.push_delim(&run, span.kind.clone());
            }
            // The first entry in declaration order that accepts the
            // run's shape owns it; entries later in the list sharing
            // the byte only see the shapes this one rejected outright.
            break;
        }
    }

    fn inline_bracket(&self, ctx: &mut InlineBracketCtx<'_, '_, '_, '_>) {
        for wiki in &self.wikis {
            // The group's own `[` and `]` consume the outer bracket
            // characters; prefixes/suffixes not framed by `[` / `]`
            // cannot match a bracket group.
            let Some(head) = wiki.prefix.strip_prefix('[') else {
                continue;
            };
            let Some(tail) = wiki.suffix.strip_suffix(']') else {
                continue;
            };
            // The group's own `[` consumed the prefix's first byte, so
            // the content must start with the prefix's remainder.
            if !ctx.content_starts_with(head.as_bytes()) {
                continue;
            }
            let Some(content) = ctx.content() else {
                continue;
            };
            let Some(inner) = content
                .strip_prefix(head)
                .and_then(|rest| rest.strip_suffix(tail))
            else {
                continue;
            };
            // The first `|` splits the target from the rendered
            // children; without one the target is also the label.
            let (target, label) = match inner.split_once('|') {
                Some((target, label)) => (target.to_owned(), label.to_owned()),
                None => (inner.to_owned(), inner.to_owned()),
            };
            // The content borrow ends here; the claim drops every node
            // the group holds, including any delimiters pushed inside
            // it, so plain text spans and wiki links inside brackets
            // stay plain text.
            ctx.claim(
                wiki.kind.clone(),
                vec![
                    (Name::from_static("target"), AttrValue::Str(target)),
                    (Name::from_static("children"), AttrValue::Str(label)),
                ],
            );
            // The first matching entry claims the group.
            break;
        }
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        // Only supported symmetric single-byte entries with `multiline = false`
        // need the unwrap pass; unsupported asymmetric or mixed-byte rules
        // never pair runs and must not unwrap or fabricate delimiters.
        if !self
            .spans
            .iter()
            .any(|span| !span.multiline && is_symmetric_single_byte(span))
        {
            return;
        }
        unwrap_violations(ctx.arena, ctx.root, ctx.source, &self.spans);
    }

    fn render(&self, node: &ExtNode, children: &[RenderedChild<'_>], out: &mut String) {
        let declared = self.kinds.iter().find(|decl| decl.kind == node.kind);
        if let Some(span) = self.spans.iter().find(|span| span.kind == node.kind) {
            crate::template::substitute(
                &span.html,
                &mut |name, ctx, dst| {
                    if name == "children" {
                        if ctx == crate::template::SubstContext::Text {
                            for child in children {
                                dst.push_str(&child.html);
                            }
                        }
                        return true;
                    }
                    push_attr_substitution(declared, node, name, ctx, dst)
                },
                out,
            );
        } else if let Some(wiki) = self.wikis.iter().find(|wiki| wiki.kind == node.kind) {
            crate::template::substitute(
                &wiki.html,
                &mut |name, ctx, dst| {
                    if name == "target" {
                        if let Some(value) = attr_value(node, "target") {
                            dst.push_str(&encode_target(&value));
                        }
                        return true;
                    }
                    if name == "children" {
                        match attr_value(node, "children") {
                            Some(value) => crate::template::escape_text_into(&value, ctx, dst),
                            None => {
                                if ctx == crate::template::SubstContext::Text {
                                    for child in children {
                                        dst.push_str(&child.html);
                                    }
                                }
                            }
                        }
                        return true;
                    }
                    push_attr_substitution(declared, node, name, ctx, dst)
                },
                out,
            );
        }
    }
}

/// Whether `span` is a symmetric single-byte repeated delimiter (`open == close`
/// and every byte equals `open[0]`). `InlineTier` pairs delimiter runs through
/// `ctx.scan_run()` + `ctx.push_delim()`, which operates on runs of a single
/// trigger byte; asymmetric (`open != close`) or mixed-byte declarations remain
/// accepted by the 1.0 manifest schema for compatibility but do not register
/// triggers or pair runs (asymmetric open/close spans are not paired here).
fn is_symmetric_single_byte(span: &SpanRule) -> bool {
    let open = span.open.as_bytes();
    !open.is_empty() && open == span.close.as_bytes() && open.iter().all(|&b| b == open[0])
}

/// The inline math rule for an opening delimiter: no digit stands right
/// after the run or right before it, so `$5$` and `5$x$` stay literal.
fn math_open_allowed(ctx: &InlineTriggerCtx<'_, '_, '_, '_>, run_len: usize) -> bool {
    let digit = |byte: Option<&u8>| byte.is_some_and(u8::is_ascii_digit);
    !digit(ctx.rest_of_line().first()) && !digit(ctx.line_prefix().iter().rev().nth(run_len))
}

/// Replaces each multiline-off span whose content crossed a soft break
/// with its delimiters as literal text around its children: the opener
/// and closer the machinery consumed reappear as text, the span's inline
/// content stays.
///
/// Each node is visited a fixed number of times and each child list is
/// rebuilt once, however many spans one paragraph holds and however
/// deeply they nest (decision 0094).
fn unwrap_violations<'a>(arena: &mut Arena<'a>, root: NodeId, source: &'a str, spans: &[SpanRule]) {
    // Every node before its children, so that the reverse order has
    // each node's subtree settled before the node.
    let mut order: Vec<NodeId> = vec![root];
    let mut at = 0;
    while let Some(&id) = order.get(at) {
        order.extend_from_slice(arena.children(id));
        at += 1;
    }
    // Per-node tag indexed by `NodeId::index()`:
    //   0 => unbroken
    //   1 => contains a break in its subtree
    //   rule_idx + 2 => broken and marked for unwrap using `spans[rule_idx]`
    // Avoiding hash tables keeps the pass linear with zero hashing overhead.
    let mut state: Vec<u32> = vec![0; arena.len()];
    for &id in order.iter().rev() {
        let idx = id.index();
        if !matches!(arena.kind(id), Node::SoftBreak | Node::HardBreak)
            && state.get(idx).copied().unwrap_or(0) == 0
        {
            continue;
        }
        if let Some(parent) = arena.parent(id) {
            if let Some(slot) = state.get_mut(parent.index()) {
                *slot = 1;
            }
        }
        if let Node::Extension(ext) = arena.kind(id) {
            if let Some(rule_idx) = spans.iter().position(|span| {
                !span.multiline && is_symmetric_single_byte(span) && span.kind == ext.kind
            }) {
                if let Some(slot) = state.get_mut(idx) {
                    *slot = rule_idx as u32 + 2;
                }
            }
        }
    }
    let is_unwrap = |id: NodeId| state.get(id.index()).copied().unwrap_or(0) >= 2;
    for &parent in &order {
        if is_unwrap(parent) || !arena.children(parent).iter().any(|&child| is_unwrap(child)) {
            continue;
        }
        let mut rebuilt = Vec::new();
        let mut work = arena.take_children(parent);
        work.reverse();
        while let Some(id) = work.pop() {
            let tag = state.get(id.index()).copied().unwrap_or(0);
            if tag < 2 {
                rebuilt.push(id);
                continue;
            }
            let span = &spans[(tag - 2) as usize];
            let node_span = arena.span(id);
            let kids = arena.take_children(id);
            let (open_text, open_span, close_text, close_span) =
                consumed_delimiters(source, node_span, &kids, arena, span);
            rebuilt.push(arena.alloc(Node::Text(open_text), open_span));
            work.push(arena.alloc(Node::Text(close_text), close_span));
            work.extend(kids.into_iter().rev());
        }
        arena.set_children(parent, rebuilt);
    }
}

/// Recovers the exact consumed opener and closer delimiter runs and their
/// source spans for an unwrapped `multiline = false` span node. Keeps empty
/// spans empty when source provenance is synthetic or unavailable rather than
/// inventing fake offsets.
#[inline(never)]
fn consumed_delimiters<'a>(
    source: &'a str,
    node_span: Span,
    kids: &[NodeId],
    arena: &Arena<'_>,
    rule: &SpanRule,
) -> (
    std::borrow::Cow<'a, str>,
    Span,
    std::borrow::Cow<'a, str>,
    Span,
) {
    use std::borrow::Cow;
    let (start, end) = (node_span.start, node_span.end);
    if start < end {
        if let Some(whole) = source.get(start..end) {
            let wb = whole.as_bytes();
            let ob = rule.open.as_bytes();
            let cb = rule.close.as_bytes();

            let open_limit = kids
                .first()
                .map(|&f| arena.span(f).start)
                .filter(|&s| start <= s && s <= end)
                .unwrap_or(end)
                - start;
            let run = if !ob.is_empty() && ob.iter().all(|&x| x == ob[0]) {
                let n = wb[..open_limit].iter().take_while(|&&b| b == ob[0]).count();
                if n >= ob.len() { n } else { 0 }
            } else if wb[..open_limit].starts_with(ob) {
                ob.len()
            } else {
                0
            };
            let (open_text, open_span, open_end) =
                if run > 0 && source.is_char_boundary(start + run) {
                    (
                        Cow::Borrowed(&source[start..start + run]),
                        Span::new(start, start + run),
                        start + run,
                    )
                } else {
                    (Cow::Owned(rule.open.clone()), Span::empty(start), start)
                };

            let close_floor = kids
                .last()
                .map(|&l| arena.span(l).end)
                .filter(|&e| open_end <= e && e <= end)
                .unwrap_or(open_end)
                - start;
            let crun = if !cb.is_empty() && cb.iter().all(|&x| x == cb[0]) {
                let n = wb[close_floor..]
                    .iter()
                    .rev()
                    .take_while(|&&b| b == cb[0])
                    .count();
                if n >= cb.len() { n } else { 0 }
            } else if wb[close_floor..].ends_with(cb) {
                cb.len()
            } else {
                0
            };
            let (close_text, close_span) = if crun > 0 && source.is_char_boundary(end - crun) {
                (
                    Cow::Borrowed(&source[end - crun..end]),
                    Span::new(end - crun, end),
                )
            } else {
                (Cow::Owned(rule.close.clone()), Span::empty(end))
            };
            return (open_text, open_span, close_text, close_span);
        }
    }

    (
        Cow::Owned(rule.open.clone()),
        Span::empty(start),
        Cow::Owned(rule.close.clone()),
        Span::empty(end),
    )
}

/// Writes one declared attribute's `{name}` substitution into `out`,
/// returning `true` when `name` is declared on the kind.
#[inline(never)]
fn push_attr_substitution(
    declared: Option<&KindDecl>,
    node: &ExtNode,
    name: &str,
    ctx: crate::template::SubstContext,
    out: &mut String,
) -> bool {
    let Some(decl) = declared else {
        return false;
    };
    if !decl.attrs.iter().any(|allowed| allowed == name) {
        return false;
    }
    if let Some(value) = attr_value(node, name) {
        crate::template::escape_text_into(&value, ctx, out);
    }
    true
}

/// The node's value for `name`, as display text.
fn attr_value(node: &ExtNode, name: &str) -> Option<String> {
    node.attrs
        .iter()
        .find(|(attr, _)| attr == name)
        .map(|(_, value)| match value {
            AttrValue::Str(text) => text.clone(),
            AttrValue::Int(number) => number.to_string(),
            AttrValue::Bool(flag) => flag.to_string(),
        })
}

/// The wiki target for an `href`: the core's href escaping, with `#`
/// and `?` encoded past it so a page name stays one page name. A target
/// the core's URL policy treats as dangerous (`javascript:` and the
/// rest, in any case) substitutes as the empty string, exactly as a
/// core link with that destination renders an empty `href`.
fn encode_target(target: &str) -> String {
    if zmark_core::basic_html::is_dangerous_url(target) {
        return String::new();
    }
    // Percent-encode `#` and `?` BEFORE `escape_href` so HTML entities
    // emitted by `escape_href` (such as `&#x27;` for `'`) are never
    // corrupted into `&%23x27;`.
    let mut encoded = String::with_capacity(target.len());
    let mut start = 0;
    for (idx, b) in target.bytes().enumerate() {
        let repl = match b {
            b'#' => "%23",
            b'?' => "%3F",
            _ => continue,
        };
        encoded.push_str(&target[start..idx]);
        encoded.push_str(repl);
        start = idx + 1;
    }
    encoded.push_str(&target[start..]);
    zmark_core::basic_html::escape_href(&encoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consumed_delimiters_keeps_empty_spans_for_synthetic_nodes() {
        let arena = Arena::new();
        let rule = SpanRule {
            kind: Name::from_static("hl"),
            open: "==".into(),
            close: "++".into(),
            html: "<mark>{children}</mark>".into(),
            can_open: true,
            can_close: true,
            multiline: false,
            math: false,
        };
        let (open_text, open_span, close_text, close_span) =
            consumed_delimiters("==a\nb++", Span::empty(0), &[], &arena, &rule);
        assert_eq!(open_text.as_ref(), "==");
        assert_eq!(open_span, Span::empty(0));
        assert_eq!(close_text.as_ref(), "++");
        assert_eq!(close_span, Span::empty(0));
    }

    #[test]
    fn wiki_stripped_children_attr_suppresses_raw_html_in_attr_but_renders_body() {
        use std::borrow::Cow;
        use zmark_core::extension::{Options, RawHtml};

        let manifest = Manifest {
            extension: crate::types::Extension {
                name: "wiki-test".into(),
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
                kind: "wiki".into(),
                container: true,
                inline_text: true,
                attrs: vec!["target".into(), "children".into()],
            }],
            options: std::collections::BTreeMap::new(),
            behavior: vec![Behavior::WikiLink(crate::types::WikiLink {
                kind: "wiki".into(),
                prefix: "[[".into(),
                suffix: "]]".into(),
                html: "<a href=\"{target}\" title=\"{children}\">{children}</a>".into(),
            })],
            wasm: None,
            host: false,
        };

        let mut opts = Options::new();
        opts.raw_html(RawHtml::Allow)
            .extension(std::sync::Arc::new(InlineTier::from_manifest(&manifest)));

        // Case 1: `children` attribute stripped from wiki ExtNode, raw HTML child attached.
        let mut doc = zmark_core::parser::parse_with("[[Page|label]]\n", &opts);
        let mut stack = vec![doc.root];
        let mut wiki_id = None;
        while let Some(id) = stack.pop() {
            if let Node::Extension(ext) = doc.arena.kind(id) {
                if ext.kind == "wiki" {
                    wiki_id = Some(id);
                    break;
                }
            }
            stack.extend_from_slice(doc.arena.children(id));
        }
        let wiki_id = wiki_id.expect("wiki extension node parsed");
        doc.arena.set_kind(
            wiki_id,
            Node::Extension(Box::new(ExtNode {
                kind: Name::from_static("wiki"),
                attrs: vec![(Name::from_static("target"), AttrValue::Str("Page".into()))],
            })),
        );
        let raw_child = doc.arena.alloc(
            Node::InlineHtml(Cow::Borrowed("<b>\"x\"</b>")),
            Span::empty(0),
        );
        doc.arena.set_children(wiki_id, vec![raw_child]);

        let out = zmark_core::basic_html::render_with(&doc, &opts);
        assert_eq!(out, "<p><a href=\"Page\" title=\"\"><b>\"x\"</b></a></p>\n");

        // Case 2: ordinary wiki link with `children` attr carrying quotes & angle brackets.
        let doc_ordinary = zmark_core::parser::parse_with("[[Page|a\"b'c<d>]]\n", &opts);
        let out_ordinary = zmark_core::basic_html::render_with(&doc_ordinary, &opts);
        assert_eq!(
            out_ordinary,
            "<p><a href=\"Page\" title=\"a&quot;b&#39;c&lt;d&gt;\">a&quot;b'c&lt;d&gt;</a></p>\n"
        );
    }

    #[test]
    fn inline_span_children_in_attr_context_emits_empty_while_text_stays_intact() {
        use zmark_core::extension::{Options, RawHtml};

        let manifest = Manifest {
            extension: crate::types::Extension {
                name: "span-test".into(),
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
                kind: "hl".into(),
                container: true,
                inline_text: true,
                attrs: Vec::new(),
            }],
            options: std::collections::BTreeMap::new(),
            behavior: vec![Behavior::InlineSpan(crate::types::InlineSpan {
                kind: "hl".into(),
                open: "==".into(),
                close: "==".into(),
                html: "<mark title=\"{children}\">{children}</mark>".into(),
                can_open: true,
                can_close: true,
                multiline: true,
                math: false,
            })],
            wasm: None,
            host: false,
        };
        let mut opts = Options::new();
        opts.raw_html(RawHtml::Allow)
            .extension(std::sync::Arc::new(InlineTier::from_manifest(&manifest)));
        let doc = zmark_core::parser::parse_with("==<b>\"x\"</b>==\n", &opts);
        let out = zmark_core::basic_html::render_with(&doc, &opts);
        assert_eq!(out, "<p><mark title=\"\"><b>&quot;x&quot;</b></mark></p>\n");
    }
}
