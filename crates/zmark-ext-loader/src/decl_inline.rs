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

use std::collections::{HashMap, HashSet};

use zmark_core::arena::{Arena, NodeId};
use zmark_core::extension::{
    AttrValue, ExtNode, Extension, InlineBracketCtx, InlineTriggerCtx, KindDecl, Name,
    RenderedChild, Run, TreeCtx,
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
    /// The opening delimiter's byte length; a shorter delimiter run
    /// never opens or closes this span.
    open_len: usize,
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
                    open_len: span.open.len(),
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
            if let Some(byte) = span.open.as_bytes().first() {
                if !triggers.contains(byte) {
                    triggers.push(*byte);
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
        let mut run: Run = ctx.scan_run();
        for span in &self.spans {
            if span.open.as_bytes().first() != Some(&byte) {
                continue;
            }
            // A run shorter than the delimiter is not an occurrence of
            // it: a two-byte delimiter needs at least two of its byte,
            // so `=x=` stays literal under an `==` rule.
            if run.length < span.open_len {
                continue;
            }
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
        // Only entries with `multiline = false` need the pass.
        if self.spans.iter().all(|span| span.multiline) {
            return;
        }
        unwrap_violations(ctx.arena, ctx.root, &self.spans);
    }

    fn render(&self, node: &ExtNode, children: &[RenderedChild<'_>], out: &mut String) {
        let declared = self.kinds.iter().find(|decl| decl.kind == node.kind);
        if let Some(span) = self.spans.iter().find(|span| span.kind == node.kind) {
            substitute(
                &span.html,
                |name| {
                    if name == "children" {
                        return Some(
                            children
                                .iter()
                                .map(|child| child.html.as_str())
                                .collect::<String>(),
                        );
                    }
                    attr_substitution(declared, node, name)
                },
                out,
            );
        } else if let Some(wiki) = self.wikis.iter().find(|wiki| wiki.kind == node.kind) {
            substitute(
                &wiki.html,
                |name| {
                    if name == "target" {
                        return Some(
                            attr_value(node, "target")
                                .map(|value| encode_target(&value))
                                .unwrap_or_default(),
                        );
                    }
                    if name == "children" {
                        // The claimed node has no inline children; the label
                        // the group carried rides in the `children`
                        // attribute, escaped like inline text.
                        return Some(match attr_value(node, "children") {
                            Some(value) => zmark_core::basic_html::escape_html(&value),
                            None => children
                                .iter()
                                .map(|child| child.html.as_str())
                                .collect::<String>(),
                        });
                    }
                    attr_substitution(declared, node, name)
                },
                out,
            );
        }
    }
}

/// The inline math rule for an opening delimiter: no digit stands right
/// after the run or right before it, so `$5$` and `5$x$` stay literal.
/// That the content starts and ends without whitespace is the flanking
/// rule every delimiter follows.
fn math_open_allowed(ctx: &InlineTriggerCtx<'_, '_, '_, '_>, run_len: usize) -> bool {
    let digit = |byte: Option<&u8>| byte.is_some_and(u8::is_ascii_digit);
    // The prefix ends with the run itself.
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
fn unwrap_violations(arena: &mut Arena<'_>, root: NodeId, spans: &[SpanRule]) {
    // Every node before its children, so that the reverse order has
    // each node's subtree settled before the node.
    let mut order: Vec<NodeId> = vec![root];
    let mut at = 0;
    while let Some(&id) = order.get(at) {
        order.extend_from_slice(arena.children(id));
        at += 1;
    }
    let mut broken: HashSet<NodeId> = HashSet::new();
    let mut unwrap: HashMap<NodeId, &SpanRule> = HashMap::new();
    for &id in order.iter().rev() {
        if !matches!(arena.kind(id), Node::SoftBreak) && !broken.contains(&id) {
            continue;
        }
        if let Some(parent) = arena.parent(id) {
            broken.insert(parent);
        }
        if let Node::Extension(ext) = arena.kind(id) {
            if let Some(span) = spans
                .iter()
                .find(|span| !span.multiline && span.kind == ext.kind)
            {
                unwrap.insert(id, span);
            }
        }
    }
    for &parent in &order {
        if unwrap.contains_key(&parent)
            || !arena
                .children(parent)
                .iter()
                .any(|child| unwrap.contains_key(child))
        {
            continue;
        }
        let mut rebuilt = Vec::new();
        let mut work = arena.take_children(parent);
        work.reverse();
        while let Some(id) = work.pop() {
            let Some(span) = unwrap.get(&id) else {
                rebuilt.push(id);
                continue;
            };
            let Span { start, end, .. } = arena.span(id);
            let delimiter = |arena: &mut Arena<'_>, text: &str, start: usize| {
                let span = Span::new(start, start + text.len());
                arena.alloc(Node::Text(text.to_owned().into()), span)
            };
            rebuilt.push(delimiter(arena, &span.open, start));
            work.push(delimiter(
                arena,
                &span.close,
                end.saturating_sub(span.close.len()),
            ));
            work.extend(arena.take_children(id).into_iter().rev());
        }
        arena.set_children(parent, rebuilt);
    }
}

/// The substitution for one declared attribute's `{name}` slot: the
/// node's value, escaped for HTML. A declared attribute the node does
/// not carry renders empty; an undeclared name is not a substitution
/// and stays literal.
fn attr_substitution(declared: Option<&KindDecl>, node: &ExtNode, name: &str) -> Option<String> {
    let declared = declared.is_some_and(|decl| decl.attrs.iter().any(|attr| attr == name));
    if !declared {
        return None;
    }
    Some(
        attr_value(node, name)
            .map(|value| zmark_core::basic_html::escape_html(&value))
            .unwrap_or_default(),
    )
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
    zmark_core::basic_html::escape_href(target)
        .replace('#', "%23")
        .replace('?', "%3F")
}

/// Writes `template` to `out`, replacing each `{name}` the resolver
/// knows with its value and emitting every other `{...}` span
/// literally, as the format requires.
fn substitute(template: &str, resolve: impl Fn(&str) -> Option<String>, out: &mut String) {
    let mut rest = 0usize;
    while rest < template.len() {
        let Some(at) = template[rest..].find('{') else {
            out.push_str(&template[rest..]);
            break;
        };
        let open = rest + at;
        out.push_str(&template[rest..open]);
        let Some(relative) = template[open + 1..].find('}') else {
            out.push_str(&template[open..]);
            break;
        };
        let close = open + 1 + relative;
        match resolve(&template[open + 1..close]) {
            Some(value) => out.push_str(&value),
            None => out.push_str(&template[open..=close]),
        }
        rest = close + 1;
    }
}
