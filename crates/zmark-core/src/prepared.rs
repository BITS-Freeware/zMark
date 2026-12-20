//! What the registered extensions declare, read once for a set of
//! [`Options`](crate::extension::Options) and kept with them (decision
//! 0084): the parser's table of block start bytes, the inline phase's
//! trigger tables, the renderer's kind lists, and the option values
//! each parse hands the extensions. A parse or render reads these
//! instead of asking every extension again, so a short document costs
//! what its own text costs.

use std::sync::Arc;

use crate::extension::{Extension, OptionValue, Options};
use crate::node::KIND_NAMES;

/// How many extensions have a bit of their own in the table of block
/// start bytes; every extension registered past these shares the last
/// bit and is asked about every line.
pub(crate) const EXTENSION_START_BITS: usize = 31;

/// The extensions' declarations, gathered once (see the module
/// documentation).
pub(crate) struct Prepared {
    /// For each byte, the extensions whose `try_start` may act on a
    /// line whose content begins with it, one bit per extension in
    /// registration order (see `Extension::block_start_bytes`).
    pub(crate) start_bytes: [u32; 256],
    /// The inline phase's trigger tables.
    pub(crate) dispatch: crate::inline::Dispatch,
    /// The extension kinds whose nodes hold inline text, each once.
    pub(crate) inline_kinds: Vec<String>,
    /// The kinds extensions stream, each with its listing extensions in
    /// registration order (see `Extension::stream_kinds`).
    pub(crate) stream_kinds: Vec<(String, Vec<usize>)>,
    /// The kinds extensions render through `render_kind`, each with its
    /// listing extensions in registration order.
    pub(crate) kind_hooks: Vec<(String, Vec<usize>)>,
    /// Every kind named in the three lists above, each once, with what
    /// the renderer reads about it: a node's kind is found here once
    /// rather than in each list.
    pub(crate) kinds: Vec<(String, KindEntry)>,
    /// For each core kind, by [`Node::kind_index`](crate::node::Node::kind_index),
    /// its place in `kind_hooks` when an extension renders it.
    pub(crate) core_hooks: [Option<u32>; KIND_NAMES.len()],
    /// The extensions that filter raw HTML output.
    pub(crate) filters: Vec<Arc<dyn Extension>>,
    /// For each extension, the option values its `begin_parse_with`
    /// receives, or `None` for one that declares no options and gets
    /// `begin_parse`.
    pub(crate) option_values: Vec<Option<Vec<(String, OptionValue)>>>,
}

/// The declarations of no extensions, which options without any use
/// without reading or keeping anything.
pub(crate) static PLAIN: Prepared = Prepared {
    start_bytes: [0; 256],
    dispatch: crate::inline::PLAIN_DISPATCH,
    inline_kinds: Vec::new(),
    stream_kinds: Vec::new(),
    kind_hooks: Vec::new(),
    kinds: Vec::new(),
    core_hooks: [None; KIND_NAMES.len()],
    filters: Vec::new(),
    option_values: Vec::new(),
};

impl Prepared {
    /// Reads the declarations of the extensions registered on
    /// `options`.
    pub(crate) fn new(options: &Options) -> Self {
        let extensions = options.extensions();
        let mut start_bytes = [0u32; 256];
        for (index, extension) in extensions.iter().enumerate() {
            // The last bit stands for every extension past the
            // thirty-first, which are always asked.
            let bit = 1u32 << index.min(EXTENSION_START_BITS);
            match extension.block_start_bytes() {
                Some(bytes) if index < EXTENSION_START_BITS => {
                    for &byte in bytes {
                        start_bytes[usize::from(byte)] |= bit;
                    }
                }
                _ => start_bytes.iter_mut().for_each(|entry| *entry |= bit),
            }
        }
        let mut inline_kinds: Vec<String> = Vec::new();
        for extension in extensions {
            for decl in extension.kinds() {
                if decl.inline_text && !inline_kinds.contains(&decl.kind) {
                    inline_kinds.push(decl.kind);
                }
            }
        }
        let stream_kinds = listed_kinds(extensions, |extension| extension.stream_kinds());
        let kind_hooks = listed_kinds(extensions, |extension| extension.render_kinds());
        let kinds = kind_entries(&inline_kinds, &stream_kinds, &kind_hooks);
        let core_hooks = KIND_NAMES.map(|name| place(&kind_hooks, name));
        Prepared {
            start_bytes,
            dispatch: crate::inline::Dispatch::new(Some(extensions)),
            inline_kinds,
            stream_kinds,
            kind_hooks,
            kinds,
            core_hooks,
            filters: extensions
                .iter()
                .filter(|extension| extension.filters_html())
                .cloned()
                .collect(),
            option_values: extensions
                .iter()
                .map(|extension| options.resolved_values(extension.as_ref()))
                .collect(),
        }
    }

    /// Whether nodes of this extension kind hold inline text.
    pub(crate) fn is_inline_kind(&self, kind: &str) -> bool {
        self.inline_kinds.iter().any(|listed| listed == kind)
    }
}

/// What the renderer reads about one kind (see [`Prepared::kinds`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct KindEntry {
    /// Whether the kind's nodes hold inline text.
    pub(crate) inline: bool,
    /// The kind's place in [`Prepared::stream_kinds`], if streamed.
    pub(crate) stream: Option<u32>,
    /// The kind's place in [`Prepared::kind_hooks`], if listed there.
    pub(crate) hooks: Option<u32>,
}

/// Where `kind` sits in a list of kinds, if anywhere.
fn place(list: &[(String, Vec<usize>)], kind: &str) -> Option<u32> {
    let at = list.iter().position(|(listed, _)| listed == kind)?;
    // A list holds fewer kinds than a u32 counts: each came from a
    // declaration call.
    u32::try_from(at).ok()
}

/// Gathers every kind the three lists name, each once, in first-named
/// order (see [`Prepared::kinds`]).
fn kind_entries(
    inline_kinds: &[String],
    stream_kinds: &[(String, Vec<usize>)],
    kind_hooks: &[(String, Vec<usize>)],
) -> Vec<(String, KindEntry)> {
    let mut kinds: Vec<(String, KindEntry)> = Vec::new();
    let names = inline_kinds
        .iter()
        .chain(stream_kinds.iter().map(|(kind, _)| kind))
        .chain(kind_hooks.iter().map(|(kind, _)| kind));
    for name in names {
        if kinds.iter().any(|(listed, _)| listed == name) {
            continue;
        }
        let entry = KindEntry {
            inline: inline_kinds.contains(name),
            stream: place(stream_kinds, name),
            hooks: place(kind_hooks, name),
        };
        kinds.push((name.clone(), entry));
    }
    kinds
}

/// Collects the kinds the registered extensions list through `list`,
/// in first-listed order, each with its listing extensions in
/// registration order. `"document"` is never rendered as a node and is
/// left out.
fn listed_kinds(
    extensions: &[Arc<dyn Extension>],
    list: impl Fn(&dyn Extension) -> Vec<String>,
) -> Vec<(String, Vec<usize>)> {
    let mut hooks: Vec<(String, Vec<usize>)> = Vec::new();
    for (index, extension) in extensions.iter().enumerate() {
        for kind in list(extension.as_ref()) {
            if kind == "document" {
                continue;
            }
            match hooks.iter_mut().find(|(listed, _)| *listed == kind) {
                Some((_, indices)) => {
                    if !indices.contains(&index) {
                        indices.push(index);
                    }
                }
                None => hooks.push((kind, vec![index])),
            }
        }
    }
    hooks
}
