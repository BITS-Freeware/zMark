//! GFM heading identifiers: every ATX or setext heading carries an
//! `id` attribute generated from its inline content, and a claimed
//! heading renders as `<hN id="...">...</hN>` instead of the plain
//! built-in `<hN>` form.
//!
//! The identifier algorithm follows github-slugger 2.0.0 exactly — the
//! implementation the GFM appendix "Generating IDs" describes and that
//! GitHub anchors use: lowercase, remove every character the reference's
//! removal expression matches, turn spaces into hyphens, and dedupe
//! repeats with `-1`, `-2`, ... suffixes. Nothing here is transcribed by
//! hand: the removal table in [`crate::slug_table`] is generated from the
//! vendored reference expression (`tools/github-slugger-regex.txt`), and
//! the port's behavior is frozen against the machine-generated fixture
//! `tests/fixtures/slugger_oracle.json` (`tools/slugger_probe.mjs`).
//!
//! The text an identifier is generated from is the heading's decoded
//! inline text content, in document order — what GitHub's DOM pipeline
//! would see as the heading's text content: text and code spans
//! contribute their text (entities are decoded at parse time, so text
//! nodes already carry the decoded characters), emphasis, strong, links
//! and inline extension nodes contribute their descendants' text, soft
//! and hard breaks contribute a newline each, and raw HTML nodes and
//! images contribute nothing, exactly as a comment, processing
//! instruction or `img` element contributes nothing to an element's
//! text content. Decoded angle brackets need no stripping: the removal
//! table drops `<` and `>` itself (`&lt;tag&gt;` slugs to `tag`, the
//! value the reference pipeline produces).
//!
//! Four quirks of the reference pipeline (marked-gfm-heading-id) are
//! deliberately not reproduced; each follows from marked keeping named
//! entities raw in its rendered HTML — which is not
//! CommonMark-conformant — and stripping tags with a lazy regex, and
//! every case was confirmed against the real pipeline
//! (`tools/heading_oracle_probe.mjs`):
//!
//! - `# caf&eacute;`: the reference eats the named entity (`caf`);
//!   decoded text keeps the accent (`café`).
//! - `# <!-- a > b --> title`: the reference's regex stops at the
//!   first `>` and leaks ` b -->` into the slug (`-b----title`); a
//!   comment contributes nothing here (`title`).
//! - `# <?php ?> code`: the reference's regex never matches a
//!   processing instruction (`php--code`); one contributes nothing
//!   here (`code`).
//! - `# x <b> `: the reference strips after unescaping and keeps the
//!   inner space as a trailing hyphen (`x-`); trimming the extracted
//!   text gives `x` here.
//!
//! Identifiers are assigned in document order, so two headings with the
//! same text get `text` and `text-1`; the state lives on the stack of a
//! single pass, and the extension keeps none between parses.

use zmark_core::arena::Arena;
use zmark_core::arena::NodeId;
use zmark_core::extension::{
    AttrValue, CoreNode, Extension, Name, OverrideChildren, TreeCtx, WindowCtx,
};
use zmark_core::node::Node;

/// The GFM heading identifiers extension.
///
/// The extension claims every heading in the document during
/// `post_process`, sets the generated `id` (and the heading's level, for
/// the override) as attributes, and renders claimed headings itself.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct HeadingIdentifiers;

impl HeadingIdentifiers {
    /// The `id` attribute the extension sets on claimed headings.
    pub const ID: &'static str = "id";

    /// The heading level attribute the extension sets on claimed
    /// headings, for its rendering override to read.
    pub const LEVEL: &'static str = "level";

    /// The option whose value goes in front of every generated `id`,
    /// such as `user-content-` (micromark's `clobberPrefix`); empty by
    /// default. Deduplication runs on the slugs before the prefix is
    /// added, so the prefix never changes which suffix a heading gets.
    pub const ID_PREFIX: &'static str = "id_prefix";
}

impl Extension for HeadingIdentifiers {
    fn incremental(&self) -> zmark_core::extension::Incremental {
        // Slugs depend on every earlier heading, so the pass reruns over
        // the whole assembled document; it overwrites the attributes and
        // claims it sets and records no problems.
        zmark_core::extension::Incremental::WholeTreePass
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        // A tree pass only.
        Some(&[])
    }

    fn name(&self) -> &str {
        "heading_identifiers"
    }

    fn option_decls(&self) -> Vec<zmark_core::extension::OptionDecl> {
        vec![zmark_core::extension::OptionDecl {
            name: Self::ID_PREFIX.to_owned(),
            default: zmark_core::extension::OptionValue::String(String::new()),
        }]
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        // The hook has no index of its own; the registration order in
        // the options is the index the arena's claim slot stores.
        let Some(index) = ctx
            .options
            .extensions()
            .iter()
            .position(|ext| ext.name() == self.name())
        else {
            return;
        };
        // One slugger per parse, exactly like the reference pipeline's
        // per-document instance.
        let mut slugger = crate::slugger::Slugger::new();
        let prefix = match ctx.options.extension_option(self.name(), Self::ID_PREFIX) {
            Some(zmark_core::extension::OptionValue::String(prefix)) => prefix,
            _ => String::new(),
        };
        // Depth-first pre-order over the tree visits headings in
        // document order; children are pushed reversed so they pop in
        // order.
        let mut text = String::new();
        for node in headings(ctx.arena, &[ctx.root]) {
            let Node::Heading(data) = ctx.arena.kind(node) else {
                continue;
            };
            let level = data.level;
            text.clear();
            collect_text(ctx.arena, ctx.arena.children(node), &mut text);
            // The extracted text is trimmed before slugging; the slug
            // itself never trims again.
            let id = format!("{prefix}{}", slugger.slug(text.trim(), false));
            ctx.arena.set_extension(node, index);
            ctx.arena
                .set_attr(node, Name::from_static(Self::ID), AttrValue::Str(id));
            ctx.arena.set_attr(
                node,
                Name::from_static(Self::LEVEL),
                AttrValue::Int(i64::from(level)),
            );
        }
    }

    fn post_process_window(&self, ctx: &mut WindowCtx<'_, '_, '_>) -> bool {
        // An identifier depends on the slugs of the headings before it,
        // so when the replaced blocks and the new ones hold headings
        // with the same slugs in the same order, every identifier in
        // the document stays as it was: the new headings take the
        // replaced ones' identifiers.
        let Some(index) = ctx
            .options
            .extensions()
            .iter()
            .position(|ext| ext.name() == self.name())
        else {
            return false;
        };
        let old = headings(ctx.previous, ctx.replaced);
        let new = headings(ctx.arena, ctx.window);
        if old.len() != new.len()
            || old.iter().zip(&new).any(|(&before, &after)| {
                base_slug(ctx.previous, before) != base_slug(ctx.arena, after)
            })
        {
            return false;
        }
        for (&before, &after) in old.iter().zip(&new) {
            let Some(id) = ctx.previous.attr(before, Self::ID).cloned() else {
                return false;
            };
            let Node::Heading(data) = ctx.arena.kind(after) else {
                return false;
            };
            let level = data.level;
            ctx.arena.set_extension(after, index);
            ctx.arena.set_attr(after, Name::from_static(Self::ID), id);
            ctx.arena.set_attr(
                after,
                Name::from_static(Self::LEVEL),
                AttrValue::Int(i64::from(level)),
            );
        }
        true
    }

    fn render_override(
        &self,
        node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) {
        if node.kind != "heading" {
            return;
        }
        let Some(level) = level_of(node.attrs) else {
            return;
        };
        let Some(AttrValue::Str(id)) = node
            .attrs
            .iter()
            .find(|(name, _)| name == Self::ID)
            .map(|(_, value)| value)
        else {
            return;
        };
        // A slug holds only letters, marks, numbers and connector
        // punctuation, but the prefix is the host's, so the id is
        // escaped as any attribute value is.
        out.push_str("<h");
        out.push(char::from(b'0' + level));
        out.push_str(" id=\"");
        out.push_str(&zmark_core::basic_html::escape_html(id));
        out.push_str("\">");
        while children.render_next(out) {}
        out.push_str("</h");
        out.push(char::from(b'0' + level));
        out.push_str(">\n");
    }
}

/// The heading level the extension set on a claimed heading, if it is a
/// plausible level of 1 to 6.
fn level_of(attrs: &[(Name, AttrValue)]) -> Option<u8> {
    let value = attrs
        .iter()
        .find(|(name, _)| name == HeadingIdentifiers::LEVEL)
        .map(|(_, value)| value)?;
    let AttrValue::Int(level) = value else {
        return None;
    };
    let level = u8::try_from(*level).ok()?;
    (1..=6).contains(&level).then_some(level)
}

/// Collects the inline text a heading's identifier is generated from:
/// the heading's decoded text content in document order, with raw HTML
/// nodes and images contributing nothing and line breaks contributing
/// newlines. It walks an explicit stack, since emphasis can nest as
/// deep as the heading is long.
/// The headings under `roots`, `roots` included, in document order:
/// depth-first pre-order through the block containers that carry them
/// (children pushed reversed so they pop in order). Nothing else holds
/// a heading the pass names.
fn headings(arena: &Arena<'_>, roots: &[NodeId]) -> Vec<NodeId> {
    let mut found = Vec::new();
    let mut stack: Vec<NodeId> = roots.iter().rev().copied().collect();
    while let Some(node) = stack.pop() {
        match arena.kind(node) {
            Node::Heading(_) => found.push(node),
            Node::Document
            | Node::BlockQuote
            | Node::List(_)
            | Node::Item(_)
            | Node::Extension(_) => {
                stack.extend(arena.children(node).iter().rev().copied());
            }
            _ => {}
        }
    }
    found
}

/// The slug `heading`'s text gives before the slugger makes it unique:
/// what the identifiers after it depend on.
fn base_slug(arena: &Arena<'_>, heading: NodeId) -> String {
    let mut text = String::new();
    collect_text(arena, arena.children(heading), &mut text);
    crate::slugger::slug(text.trim(), false)
}

fn collect_text(arena: &zmark_core::arena::Arena<'_>, children: &[NodeId], out: &mut String) {
    let mut stack: Vec<NodeId> = children.iter().rev().copied().collect();
    while let Some(child) = stack.pop() {
        let push_kids = match arena.kind(child) {
            Node::Text(text) => {
                out.push_str(text);
                false
            }
            Node::CodeSpan(text) => {
                out.push_str(&zmark_core::normalize_code(text));
                false
            }
            Node::Emphasis | Node::Strong => true,
            Node::Link(data) if !data.image => true,
            Node::Extension(ext) => {
                let kids = arena.children(child);
                if !kids.is_empty() {
                    true
                } else {
                    let want = match ext.kind.as_str() {
                        "wiki_link" => "children",
                        "math_inline" | "math_display" => "value",
                        _ => "",
                    };
                    if !want.is_empty() {
                        for (name, val) in &ext.attrs {
                            if name.as_str() == want {
                                if let AttrValue::Str(s) = val {
                                    out.push_str(s);
                                }
                                break;
                            }
                        }
                    }
                    false
                }
            }
            _ => false,
        };
        if push_kids {
            stack.extend(arena.children(child).iter().rev());
        }
    }
}

/// Private non-ZST canonical wrapper returned by [`heading_identifiers`].
/// Overrides [`Extension::as_any`] so `zmark-incremental` can verify built-in
/// identity via receiver-pointer equality without exposing a spoofable ZST or
/// offset-0 embeddable type.
#[cfg(feature = "_incremental-seam")]
struct CanonicalHeadingIdentifiers(#[allow(dead_code)] u8);

#[cfg(feature = "_incremental-seam")]
const _: () = assert!(std::mem::size_of::<CanonicalHeadingIdentifiers>() > 0);

#[cfg(feature = "_incremental-seam")]
impl Extension for CanonicalHeadingIdentifiers {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn incremental(&self) -> zmark_core::extension::Incremental {
        HeadingIdentifiers.incremental()
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        HeadingIdentifiers.block_start_bytes()
    }

    fn name(&self) -> &str {
        HeadingIdentifiers.name()
    }

    fn option_decls(&self) -> Vec<zmark_core::extension::OptionDecl> {
        HeadingIdentifiers.option_decls()
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        HeadingIdentifiers.post_process(ctx);
    }

    fn post_process_window(&self, ctx: &mut WindowCtx<'_, '_, '_>) -> bool {
        HeadingIdentifiers.post_process_window(ctx)
    }

    fn render_override(
        &self,
        node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) {
        HeadingIdentifiers.render_override(node, children, out);
    }
}

#[cfg(feature = "_incremental-seam")]
pub(crate) fn is_canonical_heading_identifiers(any: &dyn std::any::Any) -> bool {
    any.downcast_ref::<CanonicalHeadingIdentifiers>().is_some()
}

/// Extracts the heading's decoded inline text content using the exact
/// single-source-of-truth traversal (`S2.1.5`). Not part of the stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
pub fn extract_heading_text(arena: &Arena<'_>, heading: NodeId, out: &mut String) {
    collect_text(arena, arena.children(heading), out);
}

/// Computes the unprefixed base slug for `heading` before deduplication.
/// Not part of the stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
#[must_use]
pub fn heading_base_slug(arena: &Arena<'_>, heading: NodeId) -> String {
    base_slug(arena, heading)
}

/// The heading identifiers extension as a shared extension value.
#[must_use]
pub fn heading_identifiers() -> std::sync::Arc<dyn Extension> {
    #[cfg(feature = "_incremental-seam")]
    {
        std::sync::Arc::new(CanonicalHeadingIdentifiers(0))
    }
    #[cfg(not(feature = "_incremental-seam"))]
    {
        std::sync::Arc::new(HeadingIdentifiers)
    }
}
