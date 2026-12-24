//! The top-level compiler: one extension manifest becomes one
//! [`Extension`] object. Tier-1 behavior entries delegate to the
//! declarative tiers (inline, block, post-processing), the HTML filter
//! entries are implemented here, and tier 2/3 wiring joins later
//! milestones.

use std::sync::Arc;

use zmark_core::extension::{
    BlockContinueCtx, BlockStartCtx, CloseCtx, ContinueOutcome, ExtNode, Extension, Incremental,
    InlineBracketCtx, InlineTriggerCtx, KindDecl, LookCtx, OptionDecl, OptionValue, Options,
    RenderedChild, TreeCtx,
};

use crate::types::{Behavior, Manifest};

/// Immutable compiled state shared across per-render instances of one
/// declarative extension so `render_instance_with_options` only bumps an
/// `Arc` instead of cloning the manifest and compiled tiers.
struct CompiledShared {
    manifest: Manifest,
    inline: crate::decl_inline::InlineTier,
    block: crate::decl_block::BlockTier,
    post: crate::decl_block::PostTier,
    /// Kinds rendered by the block tier (the container kinds).
    block_kinds: Vec<String>,
    /// Kinds rendered by the inline tier (the span and wiki kinds).
    inline_kinds: Vec<String>,
    /// Every denied raw-HTML tag start, from the filter entries.
    denied_tags: Vec<String>,
}

/// One loaded extension manifest compiled onto the extension API.
#[doc(hidden)]
pub struct Compiled {
    shared: Arc<CompiledShared>,
    /// Render-time policy for container `info_html` templates, captured
    /// once per render when any container declares `info_html`.
    info_policy: Option<crate::decl_block::InfoRenderPolicy>,
}

/// Compiles a validated manifest into an extension object. The manifest
/// must have come through [`crate::manifest::parse`]; compiling an
/// unvalidated manifest skips the checks the loader guarantees.
pub fn compile(manifest: Manifest) -> Arc<dyn Extension> {
    let inline_kinds = manifest
        .behavior
        .iter()
        .filter_map(|entry| match entry {
            Behavior::InlineSpan(entry) => Some(entry.kind.clone()),
            Behavior::WikiLink(entry) => Some(entry.kind.clone()),
            _ => None,
        })
        .collect();
    let block_kinds = manifest
        .behavior
        .iter()
        .filter_map(|entry| match entry {
            Behavior::BlockContainer(entry) => Some(entry.kind.clone()),
            _ => None,
        })
        .collect();
    let denied_tags = manifest
        .behavior
        .iter()
        .filter_map(|entry| match entry {
            Behavior::HtmlFilter(entry) => Some(entry.deny.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    Arc::new(Compiled {
        shared: Arc::new(CompiledShared {
            inline: crate::decl_inline::InlineTier::from_manifest(&manifest),
            block: crate::decl_block::BlockTier::from_manifest(&manifest),
            post: crate::decl_block::PostTier::from_manifest(&manifest),
            block_kinds,
            inline_kinds,
            denied_tags,
            manifest,
        }),
        info_policy: None,
    })
}

impl Compiled {
    /// The manifest this extension was compiled from.
    pub fn manifest(&self) -> &Manifest {
        &self.shared.manifest
    }
}

/// The manifest's `[options.*]` declarations as the core declares
/// options, in name order (the order the manifest map keeps).
#[doc(hidden)]
pub fn option_decls(manifest: &Manifest) -> Vec<OptionDecl> {
    manifest
        .options
        .iter()
        .map(|(name, decl)| OptionDecl {
            name: name.clone(),
            default: decl.default.clone(),
        })
        .collect()
}

/// The incremental class a declarative manifest allows, from its
/// behavior entries (decision 0059). Every pattern reads only the
/// block it sits in, except the attribute list, whose block form
/// attaches to the block before it and removes its own paragraph,
/// across top-level blocks: that one forces a full parse. Block
/// containers open and close inside the block structure the core
/// already reparses; wiki links and the HTML filter act on one
/// block's inline content or one HTML block; both stay
/// [`Incremental::BlockLocal`]. Replacements and single-line spans
/// work as a post-parse pass over each block's text, so they declare
/// [`Incremental::BlockLocalPass`], which reruns the pass on the
/// reparsed blocks alone.
#[doc(hidden)]
pub fn incremental_class(manifest: &Manifest) -> Incremental {
    let mut class = Incremental::BlockLocal;
    for entry in &manifest.behavior {
        match entry {
            Behavior::AttributeList(_) => return Incremental::FullParse,
            Behavior::Replace(_) => class = Incremental::BlockLocalPass,
            Behavior::InlineSpan(span) if !span.multiline => {
                class = Incremental::BlockLocalPass;
            }
            _ => {}
        }
    }
    class
}

impl Extension for Compiled {
    fn name(&self) -> &str {
        self.shared.inline.name()
    }

    fn option_decls(&self) -> Vec<OptionDecl> {
        option_decls(&self.shared.manifest)
    }

    fn incremental(&self) -> Incremental {
        incremental_class(&self.shared.manifest)
    }

    fn kinds(&self) -> Vec<KindDecl> {
        self.shared.inline.kinds()
    }

    fn inline_triggers(&self) -> &[u8] {
        self.shared.inline.inline_triggers()
    }

    fn inline_skip_bytes(&self) -> &[u8] {
        self.shared.inline.inline_skip_bytes()
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        self.shared.inline.inline_trigger(ctx);
    }

    fn inline_bracket(&self, ctx: &mut InlineBracketCtx<'_, '_, '_, '_>) {
        self.shared.inline.inline_bracket(ctx);
    }

    fn contains_blocks(&self) -> bool {
        self.shared.block.contains_blocks()
    }

    fn block_start_looks(&self, ctx: &LookCtx<'_, '_>) -> bool {
        self.shared.block.block_start_looks(ctx)
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        self.shared.block.try_start(ctx);
    }

    fn try_continue(&self, ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        self.shared.block.try_continue(ctx)
    }

    fn close(&self, state: &mut dyn std::any::Any, ctx: &mut CloseCtx<'_, '_>) {
        self.shared.block.close(state, ctx);
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        self.shared.inline.post_process(ctx);
        self.shared.post.post_process(ctx);
    }

    fn filters_html(&self) -> bool {
        !self.shared.denied_tags.is_empty()
    }

    fn html_filter(&self, literal: &[u8]) -> bool {
        // The denied tag is compared case-insensitively with the whole
        // name: one that merely starts like it is not denied.
        let name = tag_name(literal);
        !self
            .shared
            .denied_tags
            .iter()
            .any(|deny| name.eq_ignore_ascii_case(deny.as_bytes()))
    }

    fn render(&self, node: &ExtNode, children: &[RenderedChild<'_>], out: &mut String) {
        if self
            .shared
            .block_kinds
            .iter()
            .any(|kind| node.kind == *kind)
        {
            self.shared
                .block
                .render_with_policy(node, children, out, self.info_policy.as_ref());
        } else if self
            .shared
            .inline_kinds
            .iter()
            .any(|kind| node.kind == *kind)
        {
            self.shared.inline.render(node, children, out);
        }
    }

    fn render_instance_with_options(
        &self,
        _values: &[(String, OptionValue)],
        options: &Options,
    ) -> Option<Arc<dyn Extension>> {
        if !self.shared.block.has_info_html() {
            return None;
        }
        Some(Arc::new(Compiled {
            shared: Arc::clone(&self.shared),
            info_policy: Some(crate::decl_block::InfoRenderPolicy::from_options(options)),
        }))
    }
}

/// The name of the tag `literal` starts with: the letters, digits,
/// hyphens and underscores after its `<` or `</`.
fn tag_name(literal: &[u8]) -> &[u8] {
    let rest = literal.strip_prefix(b"<").unwrap_or(literal);
    let rest = rest.strip_prefix(b"/").unwrap_or(rest);
    let len = rest
        .iter()
        .take_while(|&&byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        .count();
    &rest[..len]
}
