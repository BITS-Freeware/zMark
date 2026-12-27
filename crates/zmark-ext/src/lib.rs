//! Built-in zMark extensions: GitHub Flavored Markdown (tables,
//! strikethrough, extended autolinks, task list items, and the disallowed
//! raw HTML filter), footnotes, front matter, heading identifiers,
//! definition lists, and the editor features (math, wiki links, highlight
//! marks, smart typography).
//!
//! Built-in extensions use only the public extension API of the core, exactly
//! like loaded extensions, so the API stays honest. See the repository
//! roadmap.

use zmark_core::extension::{Extension, InlineTriggerCtx, KindDecl, Name, Run, StreamNode};

/// GFM strikethrough: text wrapped in a matching pair of one or two tildes
/// becomes a `strikethrough` node, rendered as `<del>`.
///
/// The semantics follow the reference implementation: a run of one or two
/// tildes with at least one flanking side joins the delimiter stack; runs
/// of three or more tildes, and runs with no flanking side, are literal
/// text. An opener and a closer pair only when their runs have the same
/// length, so `~~a~` never opens a node.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Strikethrough;

impl Strikethrough {
    /// The strikethrough extension's node kind name.
    pub const KIND: &'static str = "strikethrough";
}

impl Extension for Strikethrough {
    fn incremental(&self) -> zmark_core::extension::Incremental {
        // Each block parses from its own lines: nothing carries between
        // blocks, and there is no post-processing pass.
        zmark_core::extension::Incremental::BlockLocal
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        // An inline delimiter only.
        Some(&[])
    }

    fn inline_from_scan(&self) -> bool {
        // The trigger pushes a delimiter run of this extension's kind
        // and keeps nothing; the render hooks read only the node's
        // kind, so one-call HTML streams the node from the scan.
        true
    }

    fn name(&self) -> &str {
        "strikethrough"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![KindDecl {
            kind: Self::KIND.to_owned(),
            container: true,
            inline_text: true,
            attrs: Vec::new(),
        }]
    }

    fn inline_triggers(&self) -> &[u8] {
        b"~"
    }

    fn inline_skip_bytes(&self) -> &[u8] {
        // Emphasis looks through tildes, as in the reference: a
        // strikethrough run pairs as an emphasis run does.
        b"~"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        let run: Run = ctx.scan_run();
        // The reference implementation pushes runs of one or two tildes
        // that have at least one flanking side; longer runs are literal.
        if (run.can_open || run.can_close) && run.length <= 2 {
            ctx.push_delim(&run, Name::from_static(Self::KIND));
        }
    }

    fn stream_kinds(&self) -> Vec<String> {
        vec![Self::KIND.to_owned()]
    }

    fn render_open(&self, node: StreamNode<'_>, out: &mut String) {
        if node.node().kind == Self::KIND {
            out.push_str("<del>");
        }
    }

    fn render_close(&self, node: StreamNode<'_>, out: &mut String) {
        if node.node().kind == Self::KIND {
            out.push_str("</del>");
        }
    }
}

/// Private non-ZST wrapper for canonical stateless built-in extensions.
/// Overrides [`Extension::as_any`] so `zmark-incremental` can verify built-in
/// stateless renderers via receiver-pointer equality without exposing any
/// spoofable ZST or offset-0 embeddable type.
#[cfg(feature = "_incremental-seam")]
pub(crate) struct CanonicalStateless<T>(T, #[allow(dead_code)] u8);

#[cfg(feature = "_incremental-seam")]
const _: () = assert!(std::mem::size_of::<CanonicalStateless<Strikethrough>>() > 0);

#[cfg(feature = "_incremental-seam")]
pub(crate) fn canonical_stateless<T: Extension + 'static>(
    inner: T,
) -> std::sync::Arc<dyn Extension> {
    std::sync::Arc::new(CanonicalStateless(inner, 0))
}

#[cfg(not(feature = "_incremental-seam"))]
#[inline(always)]
pub(crate) fn canonical_stateless<T: Extension + 'static>(
    inner: T,
) -> std::sync::Arc<dyn Extension> {
    std::sync::Arc::new(inner)
}

#[cfg(feature = "_incremental-seam")]
impl<T: Extension + 'static> Extension for CanonicalStateless<T> {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn name(&self) -> &str {
        self.0.name()
    }

    fn front_matter_delimiter(&self) -> Option<&str> {
        self.0.front_matter_delimiter()
    }

    fn kinds(&self) -> Vec<KindDecl> {
        self.0.kinds()
    }

    fn inline_triggers(&self) -> &[u8] {
        self.0.inline_triggers()
    }

    fn inline_trigger_follow(&self, byte: u8) -> &[u8] {
        self.0.inline_trigger_follow(byte)
    }

    fn inline_skip_bytes(&self) -> &[u8] {
        self.0.inline_skip_bytes()
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        self.0.inline_trigger(ctx);
    }

    fn inline_bracket(&self, ctx: &mut zmark_core::extension::InlineBracketCtx<'_, '_, '_, '_>) {
        self.0.inline_bracket(ctx);
    }

    fn parse_instance(&self) -> Option<std::sync::Arc<dyn Extension>> {
        self.0.parse_instance()
    }

    fn render_instance(
        &self,
        values: &[(String, zmark_core::extension::OptionValue)],
    ) -> Option<std::sync::Arc<dyn Extension>> {
        self.0.render_instance(values)
    }

    fn render_instance_with_options(
        &self,
        values: &[(String, zmark_core::extension::OptionValue)],
        options: &zmark_core::extension::Options,
    ) -> Option<std::sync::Arc<dyn Extension>> {
        self.0.render_instance_with_options(values, options)
    }

    fn begin_parse(&self) {
        self.0.begin_parse();
    }

    fn option_decls(&self) -> Vec<zmark_core::extension::OptionDecl> {
        self.0.option_decls()
    }

    fn begin_parse_with(&self, values: &[(String, zmark_core::extension::OptionValue)]) {
        self.0.begin_parse_with(values);
    }

    fn incremental(&self) -> zmark_core::extension::Incremental {
        self.0.incremental()
    }

    fn takes_preceding_paragraph(&self) -> bool {
        self.0.takes_preceding_paragraph()
    }

    fn take_error(&self) -> Option<String> {
        self.0.take_error()
    }

    fn contains_blocks(&self) -> bool {
        self.0.contains_blocks()
    }

    fn block_start_looks(&self, ctx: &zmark_core::extension::LookCtx<'_, '_>) -> bool {
        self.0.block_start_looks(ctx)
    }

    fn begin_render(&self) {
        self.0.begin_render();
    }

    fn document_suffix(&self, out: &mut String) {
        self.0.document_suffix(out);
    }

    fn fills_slots(&self) -> bool {
        self.0.fills_slots()
    }

    fn fill_slot(&self, key: &str, out: &mut String) -> bool {
        self.0.fill_slot(key, out)
    }

    fn post_process(&self, ctx: &mut zmark_core::extension::TreeCtx<'_, '_, '_, '_>) {
        self.0.post_process(ctx);
    }

    fn text_marks(&self) -> &[u8] {
        self.0.text_marks()
    }

    fn inline_from_scan(&self) -> bool {
        self.0.inline_from_scan()
    }

    fn link_from_scan(&self) -> bool {
        self.0.link_from_scan()
    }

    fn text_links(&self, text: &str, links: &mut Vec<zmark_core::extension::TextLink>) {
        self.0.text_links(text, links);
    }

    fn post_process_window(&self, ctx: &mut zmark_core::extension::WindowCtx<'_, '_, '_>) -> bool {
        self.0.post_process_window(ctx)
    }

    fn owns_problem(&self, problem: &zmark_core::problems::Problem) -> bool {
        self.0.owns_problem(problem)
    }

    fn filters_html(&self) -> bool {
        self.0.filters_html()
    }

    fn html_filter(&self, literal: &[u8]) -> bool {
        self.0.html_filter(literal)
    }

    fn render(
        &self,
        node: &zmark_core::extension::ExtNode,
        children: &[zmark_core::extension::RenderedChild<'_>],
        out: &mut String,
    ) {
        self.0.render(node, children, out);
    }

    fn stream_kinds(&self) -> Vec<String> {
        self.0.stream_kinds()
    }

    fn render_open(&self, node: StreamNode<'_>, out: &mut String) {
        self.0.render_open(node, out);
    }

    fn render_close(&self, node: StreamNode<'_>, out: &mut String) {
        self.0.render_close(node, out);
    }

    fn render_override(
        &self,
        node: &zmark_core::extension::CoreNode<'_>,
        children: &mut zmark_core::extension::OverrideChildren<'_, '_>,
        out: &mut String,
    ) {
        self.0.render_override(node, children, out);
    }

    fn render_kinds(&self) -> Vec<String> {
        self.0.render_kinds()
    }

    fn render_kind(
        &self,
        node: &zmark_core::extension::CoreNode<'_>,
        children: &mut zmark_core::extension::OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        self.0.render_kind(node, children, out)
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        self.0.block_start_bytes()
    }

    fn try_start(&self, ctx: &mut zmark_core::extension::BlockStartCtx<'_, '_, '_, '_>) {
        self.0.try_start(ctx);
    }

    fn try_continue(
        &self,
        ctx: &mut zmark_core::extension::BlockContinueCtx<'_, '_, '_>,
    ) -> zmark_core::extension::ContinueOutcome {
        self.0.try_continue(ctx)
    }

    fn close(
        &self,
        state: &mut dyn std::any::Any,
        ctx: &mut zmark_core::extension::CloseCtx<'_, '_>,
    ) {
        self.0.close(state, ctx);
    }
}

/// Which built-in whole-document incremental extension a trait object is.
/// Not part of the stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinIncrementalKind {
    /// Canonical [`heading_identifiers()`] extension.
    HeadingIdentifiers,
    /// Canonical [`footnotes()`] extension.
    Footnotes,
}

/// Verifies whether `ext` is the genuine built-in [`heading_identifiers()`] or
/// [`footnotes()`] extension using receiver-pointer equality and `Any`
/// downcasting (defeating `Arc` delegation and offset-0/ZST spoofing with zero
/// `unsafe` and zero global state). Not part of the stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
#[must_use]
pub fn identify_builtin_incremental(ext: &dyn Extension) -> Option<BuiltinIncrementalKind> {
    let any = ext.as_any()?;
    if !std::ptr::eq(
        std::ptr::from_ref(any).cast::<()>(),
        std::ptr::from_ref(ext).cast::<()>(),
    ) {
        return None;
    }
    if heading_identifiers::is_canonical_heading_identifiers(any) {
        return Some(BuiltinIncrementalKind::HeadingIdentifiers);
    }
    if footnotes::is_canonical_footnotes(any) {
        return Some(BuiltinIncrementalKind::Footnotes);
    }
    None
}

/// Verifies whether `ext` is one of the canonical stateless built-in
/// extensions (`tables`, `strikethrough`, `autolink`, `tasklist`, `tagfilter`,
/// `front_matter`, `front_matter_with`, `deflists`, `math`, `wiki_links`,
/// `highlight`, `smart_typography`). Not part of the stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
#[must_use]
pub fn is_canonical_stateless_builtin(ext: &dyn Extension) -> bool {
    if zmark_core::is_canonical_gfm_extension(ext) {
        return true;
    }
    let Some(any) = ext.as_any() else {
        return false;
    };
    if !std::ptr::eq(
        std::ptr::from_ref(any).cast::<()>(),
        std::ptr::from_ref(ext).cast::<()>(),
    ) {
        return false;
    }
    any.downcast_ref::<CanonicalStateless<Strikethrough>>()
        .is_some()
        || any
            .downcast_ref::<CanonicalStateless<autolink::Autolink>>()
            .is_some()
        || any
            .downcast_ref::<CanonicalStateless<tables::Tables>>()
            .is_some()
        || any
            .downcast_ref::<CanonicalStateless<tasklist::Tasklist>>()
            .is_some()
        || any
            .downcast_ref::<CanonicalStateless<tagfilter::Tagfilter>>()
            .is_some()
        || any
            .downcast_ref::<CanonicalStateless<front_matter::FrontMatter>>()
            .is_some()
        || any
            .downcast_ref::<CanonicalStateless<front_matter::FrontMatterWith>>()
            .is_some()
        || any
            .downcast_ref::<CanonicalStateless<deflists::DescriptionLists>>()
            .is_some()
        || any
            .downcast_ref::<CanonicalStateless<math::Math>>()
            .is_some()
        || any
            .downcast_ref::<CanonicalStateless<wiki_links::WikiLinks>>()
            .is_some()
        || any
            .downcast_ref::<CanonicalStateless<highlight::Highlight>>()
            .is_some()
        || any
            .downcast_ref::<CanonicalStateless<smart_typography::SmartTypography>>()
            .is_some()
}

/// The strikethrough extension as a shared extension value.
#[must_use]
pub fn strikethrough() -> std::sync::Arc<dyn Extension> {
    #[cfg(feature = "native-gfm")]
    {
        zmark_core::native_gfm::strikethrough()
    }
    #[cfg(not(feature = "native-gfm"))]
    canonical_stateless(Strikethrough)
}

/// The autolink extension as a shared extension value.
#[must_use]
pub fn autolink() -> std::sync::Arc<dyn Extension> {
    #[cfg(feature = "native-gfm")]
    {
        zmark_core::native_gfm::autolink()
    }
    #[cfg(not(feature = "native-gfm"))]
    canonical_stateless(autolink::Autolink)
}

/// The tables extension as a shared extension value.
#[must_use]
pub fn tables() -> std::sync::Arc<dyn Extension> {
    #[cfg(feature = "native-gfm")]
    {
        zmark_core::native_gfm::tables()
    }
    #[cfg(not(feature = "native-gfm"))]
    canonical_stateless(tables::Tables)
}

/// The task list item extension as a shared extension value.
#[must_use]
pub fn tasklist() -> std::sync::Arc<dyn Extension> {
    tasklist::tasklist()
}

/// The disallowed raw HTML filter extension as a shared extension value.
#[must_use]
pub fn tagfilter() -> std::sync::Arc<dyn Extension> {
    tagfilter::tagfilter()
}

/// The footnotes extension as a shared extension value.
#[must_use]
pub fn footnotes() -> std::sync::Arc<dyn Extension> {
    footnotes::footnotes()
}

/// The front matter extension as a shared extension value, with the
/// default `---` delimiter.
#[must_use]
pub fn front_matter() -> std::sync::Arc<dyn Extension> {
    front_matter::front_matter()
}

/// The front matter extension as a shared extension value, opening
/// and closing the prologue with a caller-chosen delimiter.
#[must_use]
pub fn front_matter_with(delimiter: impl Into<String>) -> std::sync::Arc<dyn Extension> {
    front_matter::front_matter_with(delimiter)
}

/// The heading identifiers extension as a shared extension value.
#[must_use]
pub fn heading_identifiers() -> std::sync::Arc<dyn Extension> {
    heading_identifiers::heading_identifiers()
}

/// The description-list extension as a shared extension value.
#[must_use]
pub fn deflists() -> std::sync::Arc<dyn Extension> {
    deflists::deflists()
}

/// The math extension as a shared extension value.
#[must_use]
pub fn math() -> std::sync::Arc<dyn Extension> {
    math::Math::extension()
}

/// The wiki-links extension as a shared extension value.
#[must_use]
pub fn wiki_links() -> std::sync::Arc<dyn Extension> {
    wiki_links::WikiLinks::extension()
}

/// The highlight extension as a shared extension value.
#[must_use]
pub fn highlight() -> std::sync::Arc<dyn Extension> {
    highlight::Highlight::extension()
}

/// Smart typography: curly quotes, en and em dashes, and ellipses, as
/// the reference's smart punctuation produces them. See
/// [`smart_typography`](mod@smart_typography).
#[must_use]
pub fn smart_typography() -> std::sync::Arc<dyn Extension> {
    smart_typography::SmartTypography::extension()
}

pub mod autolink;
pub mod deflists;
#[doc(hidden)]
pub mod fold_u16;
pub mod footnotes;
pub mod front_matter;
pub mod heading_identifiers;
pub mod highlight;
pub mod math;
#[doc(hidden)]
pub mod slug_table;
pub mod slugger;
pub mod smart_typography;
pub mod tables;
pub mod tagfilter;
pub mod tasklist;
pub mod wiki_links;

/// Every name [`by_name`] accepts, in the order the error messages of
/// every binding list them: the single built-ins, then the bundles
/// `gfm` (the five GitHub Flavored Markdown extensions) and `all`
/// (every built-in).
///
/// This is the one registry behind `enable_builtin` in the C ABI, the
/// JavaScript, Python and Swift bindings, and the CLI's `--builtin`
/// flag, so a built-in added here is reachable everywhere at once.
pub const BUILTIN_NAMES: &[&str] = &[
    "tables",
    "strikethrough",
    "autolink",
    "tasklist",
    "tagfilter",
    "footnotes",
    "front_matter",
    "heading_identifiers",
    "description_lists",
    "math",
    "wiki_links",
    "highlight",
    "smart_typography",
    "gfm",
    "all",
];

/// The built-ins one name stands for, in registration order, or
/// `None` for a name no built-in answers to. See [`BUILTIN_NAMES`].
///
/// A bundle lists its members in the engine's canonical order: front
/// matter claims the prologue before block parsing; the block
/// extensions come next, then the inline triggers, then the output
/// filter; footnotes, heading identifiers and description lists
/// post-process after them. Registering a member that is already
/// registered is the caller's to skip (every binding does), so bundles
/// and single names compose.
#[must_use]
pub fn by_name(name: &str) -> Option<Vec<std::sync::Arc<dyn Extension>>> {
    let one = |make: fn() -> std::sync::Arc<dyn Extension>| vec![make()];
    match name {
        "tables" => Some(one(tables)),
        "strikethrough" => Some(one(strikethrough)),
        "autolink" => Some(one(autolink)),
        "tasklist" => Some(one(tasklist)),
        "tagfilter" => Some(one(tagfilter)),
        "footnotes" => Some(one(footnotes)),
        "front_matter" => Some(one(front_matter)),
        "heading_identifiers" => Some(one(heading_identifiers)),
        "description_lists" => Some(one(deflists)),
        "math" => Some(one(math)),
        "wiki_links" => Some(one(wiki_links)),
        "highlight" => Some(one(highlight)),
        "smart_typography" => Some(one(smart_typography)),
        "gfm" => Some(vec![
            tables(),
            strikethrough(),
            autolink(),
            tasklist(),
            tagfilter(),
        ]),
        "all" => Some(vec![
            front_matter(),
            tables(),
            strikethrough(),
            autolink(),
            tasklist(),
            math(),
            wiki_links(),
            highlight(),
            smart_typography(),
            tagfilter(),
            footnotes(),
            heading_identifiers(),
            deflists(),
        ]),
        _ => None,
    }
}

// The README's examples run as doctests, so the page crates.io shows
// cannot drift from the API.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
