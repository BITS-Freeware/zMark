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

/// The strikethrough extension as a shared extension value.
#[must_use]
pub fn strikethrough() -> std::sync::Arc<dyn Extension> {
    #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
    {
        zmark_core::native_gfm::strikethrough()
    }
    #[cfg(not(all(feature = "native-gfm", not(target_family = "wasm"))))]
    std::sync::Arc::new(Strikethrough)
}

/// The autolink extension as a shared extension value.
#[must_use]
pub fn autolink() -> std::sync::Arc<dyn Extension> {
    #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
    {
        zmark_core::native_gfm::autolink()
    }
    #[cfg(not(all(feature = "native-gfm", not(target_family = "wasm"))))]
    std::sync::Arc::new(autolink::Autolink)
}

/// The tables extension as a shared extension value.
#[must_use]
pub fn tables() -> std::sync::Arc<dyn Extension> {
    #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
    {
        zmark_core::native_gfm::tables()
    }
    #[cfg(not(all(feature = "native-gfm", not(target_family = "wasm"))))]
    std::sync::Arc::new(tables::Tables)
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
