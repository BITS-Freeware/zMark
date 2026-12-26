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

/// Runtime 1-byte bitmask identifying which of the five canonical GFM
/// extensions are active without monomorphizing across the 32 subsets
/// (decision 0099 amendment).
#[cfg(all(
    any(feature = "native-gfm", feature = "stage1"),
    not(target_family = "wasm")
))]
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct GfmMask(u8);

#[cfg(all(
    any(feature = "native-gfm", feature = "stage1"),
    not(target_family = "wasm")
))]
const _: () = assert!(core::mem::size_of::<GfmMask>() == 1);

#[cfg(all(
    any(feature = "native-gfm", feature = "stage1"),
    not(target_family = "wasm")
))]
impl GfmMask {
    /// Plain CommonMark (0 GFM extensions).
    pub const NONE: Self = Self(0);
    /// Canonical GFM `tables` extension.
    pub const TABLES: Self = Self(1 << 0);
    /// Canonical GFM `strikethrough` extension.
    pub const STRIKETHROUGH: Self = Self(1 << 1);
    /// Canonical GFM `autolink` extension.
    pub const AUTOLINK: Self = Self(1 << 2);
    /// Canonical GFM `tasklist` extension.
    pub const TASKLIST: Self = Self(1 << 3);
    /// Canonical GFM `tagfilter` extension.
    pub const TAGFILTER: Self = Self(1 << 4);
    /// Either inline-phase GFM extension (`STRIKETHROUGH | AUTOLINK`).
    pub const INLINE_ANY: Self = Self(Self::STRIKETHROUGH.0 | Self::AUTOLINK.0);
    /// All five canonical GFM extensions (`0b1_1111`).
    pub const ALL: Self = Self(0b1_1111);

    /// Constructs a mask from raw bits, masking off unused high bits.
    #[inline]
    #[must_use]
    pub const fn from_bits(bits: u8) -> Self {
        Self(bits & Self::ALL.0)
    }

    /// Raw bit representation (`0..=31`).
    #[inline]
    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Whether no GFM extensions are active (`self == Self::NONE`).
    #[inline]
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Whether every bit in `other` is set in `self`.
    #[inline]
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Whether any bit in `other` is set in `self`.
    #[inline]
    #[must_use]
    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    /// Bitwise union of two masks.
    #[inline]
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Bitwise intersection of two masks.
    #[inline]
    #[must_use]
    pub const fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
}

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
    /// The extensions that filter raw HTML output, in registration
    /// order.
    pub(crate) filters: Vec<usize>,
    /// For each extension, the option values its `begin_parse_with`
    /// receives, or `None` for one that declares no options and gets
    /// `begin_parse`.
    pub(crate) option_values: Vec<Option<Vec<(String, OptionValue)>>>,
    /// The bytes whose presence in a leaf block's text sends the leaf
    /// through the tree when one-call HTML renders the other leaves
    /// straight from the inline scan, or `None` when the extensions
    /// rule that path out (see `Extension::inline_from_scan`).
    pub(crate) scan: Option<TreeBytes>,
    /// The extensions that link the text of scanned leaves holding one
    /// of their marks, in registration order (see
    /// `Extension::link_from_scan`); empty when `scan` is `None`.
    pub(crate) linkers: Vec<usize>,
    /// Whether, with `scan`, every leaf renders from the scan: no byte
    /// sends a leaf through the tree, and every kind with inline text
    /// scans (decision 0097).
    pub(crate) scans_every_leaf: bool,
    /// Canonical GFM subset bitmask eligible for the native / Stage-1
    /// one-call fast path (decision 0099 amendment): `Some(GfmMask::NONE)`
    /// for empty options, `Some(mask)` for `1..=5` distinct receiver-verified
    /// canonical GFM extensions with no mutated extension options, or `None`
    /// otherwise. Callers still check `!uses_reference_code_span_memo()` at
    /// call time, and non-`stage1` `render_native_gfm` requires `Some(ALL)`.
    #[cfg(all(
        any(feature = "native-gfm", feature = "stage1"),
        not(target_family = "wasm")
    ))]
    pub(crate) gfm_mask: Option<GfmMask>,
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
    scan: Some(TreeBytes::NONE),
    linkers: Vec::new(),
    scans_every_leaf: true,
    #[cfg(all(
        any(feature = "native-gfm", feature = "stage1"),
        not(target_family = "wasm")
    ))]
    gfm_mask: Some(GfmMask::NONE),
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
        let dispatch = crate::inline::Dispatch::new(Some(extensions));
        let (scan, linkers) = match scan_bytes(extensions, &core_hooks, &kinds, dispatch.marking) {
            Some((bytes, linkers)) => (Some(bytes), linkers),
            None => (None, Vec::new()),
        };
        let scans_every_leaf = scan.as_ref().is_some_and(TreeBytes::is_empty)
            && inline_kinds.iter().all(|kind| kind_scans(&kinds, kind));
        #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
        let gfm_mask = if options.has_no_extension_options() {
            crate::native_gfm::canonical_gfm_mask(extensions)
        } else {
            None
        };
        #[cfg(all(
            feature = "stage1",
            not(feature = "native-gfm"),
            not(target_family = "wasm")
        ))]
        let gfm_mask =
            (extensions.is_empty() && options.has_no_extension_options()).then_some(GfmMask::NONE);
        Prepared {
            start_bytes,
            dispatch,
            inline_kinds,
            stream_kinds,
            kind_hooks,
            kinds,
            core_hooks,
            filters: (0..extensions.len())
                .filter(|&index| extensions[index].filters_html())
                .collect(),
            option_values: extensions
                .iter()
                .map(|extension| options.resolved_values(extension.as_ref()))
                .collect(),
            scan,
            linkers,
            scans_every_leaf,
            #[cfg(all(
                any(feature = "native-gfm", feature = "stage1"),
                not(target_family = "wasm")
            ))]
            gfm_mask,
        }
    }

    /// Whether nodes of this extension kind hold inline text.
    pub(crate) fn is_inline_kind(&self, kind: &str) -> bool {
        self.inline_kinds.iter().any(|listed| listed == kind)
    }

    /// Whether a leaf of this extension kind may render from the inline
    /// scan: the kind streams and no extension renders it through
    /// `render_kind`, so its children render one after another, as a
    /// paragraph's do.
    pub(crate) fn scans_kind(&self, kind: &str) -> bool {
        kind_scans(&self.kinds, kind)
    }
}

/// Whether `kinds` lets a leaf of `kind` render from the inline scan
/// (see [`Prepared::scans_kind`]).
fn kind_scans(kinds: &[(String, KindEntry)], kind: &str) -> bool {
    kinds.iter().any(|(listed, entry)| {
        listed == kind && entry.inline && entry.stream.is_some() && entry.hooks.is_none()
    })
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

/// The core kinds whose rendering reads a leaf block's inline nodes:
/// the leaves themselves and every inline kind.
const LEAF_READERS: [&str; 10] = [
    "heading",
    "paragraph",
    "text",
    "code_span",
    "inline_html",
    "soft_break",
    "hard_break",
    "emphasis",
    "strong",
    "link",
];

/// What one-call HTML needs to render leaf blocks from the inline scan
/// with these extensions (see [`Prepared::scan`]): every extension
/// allows it and none renders a leaf or inline core kind. A leaf goes
/// through the tree when its text holds a trigger byte of an extension
/// with a kind the scan cannot stream, or a text mark of an extension
/// that does not link from the scan (decisions 0089 and 0092). Also
/// returns the extensions that link from the scan; a mark links from
/// it only where the inline parser notes marks (`marking`).
fn scan_bytes(
    extensions: &[Arc<dyn Extension>],
    core_hooks: &[Option<u32>; KIND_NAMES.len()],
    kinds: &[(String, KindEntry)],
    marking: bool,
) -> Option<(TreeBytes, Vec<usize>)> {
    if !extensions
        .iter()
        .all(|extension| extension.inline_from_scan())
    {
        return None;
    }
    let reads_leaves = KIND_NAMES
        .iter()
        .zip(core_hooks)
        .any(|(name, hook)| hook.is_some() && LEAF_READERS.contains(name));
    if reads_leaves {
        return None;
    }
    // A kind the scan renders: streamed, with inline text or no
    // children, and through no `render_kind` hook.
    let streams = |decl: &crate::extension::KindDecl| {
        (decl.inline_text || !decl.container)
            && kinds.iter().any(|(kind, entry)| {
                *kind == decl.kind && entry.stream.is_some() && entry.hooks.is_none()
            })
    };
    let mut bytes: Vec<u8> = Vec::new();
    let mut marked = false;
    let mut linkers = Vec::new();
    for (index, extension) in extensions.iter().enumerate() {
        let scanned = extension.kinds().iter().all(streams);
        let triggers = if scanned {
            &[]
        } else {
            extension.inline_triggers()
        };
        let links = marking && extension.link_from_scan();
        if links {
            linkers.push(index);
        }
        let marks = if links { &[] } else { extension.text_marks() };
        for &byte in marks.iter().chain(triggers) {
            if !bytes.contains(&byte) {
                bytes.push(byte);
            }
        }
        marked |= !marks.is_empty();
    }
    Some((TreeBytes::new(bytes, marked), linkers))
}

/// The bytes whose presence in a leaf block's text sends the leaf
/// through the tree on the one-call path (see [`Prepared::scan`]).
#[derive(Debug)]
pub(crate) struct TreeBytes {
    bytes: Vec<u8>,
    /// Whether a text mark is among `bytes`. A pass reads its marks in
    /// a leaf's text as the parse leaves it, with its character
    /// references decoded, so a reference may stand for one.
    marked: bool,
    /// A byte not in `bytes`, which pads the word search.
    skipped: u8,
    /// `bytes` with the tables a vector search reads.
    #[cfg(feature = "simd")]
    set: zmark_simd::ByteSet,
}

impl TreeBytes {
    /// No bytes: every leaf renders from the scan.
    const NONE: TreeBytes = TreeBytes {
        bytes: Vec::new(),
        marked: false,
        skipped: 0,
        #[cfg(feature = "simd")]
        set: zmark_simd::ByteSet::new(&[false; 256]),
    };

    fn new(bytes: Vec<u8>, marked: bool) -> Self {
        #[cfg(feature = "simd")]
        let set = {
            let mut table = [false; 256];
            for &byte in &bytes {
                table[usize::from(byte)] = true;
            }
            zmark_simd::ByteSet::new(&table)
        };
        TreeBytes {
            skipped: crate::scan::skipped_by(&bytes),
            bytes,
            marked,
            #[cfg(feature = "simd")]
            set,
        }
    }

    /// Whether there are no bytes, so no leaf's text sends it through
    /// the tree.
    pub(crate) fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Whether `text` holds one of the bytes.
    pub(crate) fn held_in(&self, text: &[u8]) -> bool {
        #[cfg(feature = "simd")]
        if zmark_simd::VECTORS && text.len() >= 16 {
            return !self.bytes.is_empty() && self.set.find(text, 0) < text.len();
        }
        crate::scan::holds_any(text, &self.bytes, self.skipped)
    }

    /// Whether `text` may hold a character reference that stands for
    /// a text mark, as `&#64;` stands for an `@`: whether it holds an
    /// `&` at all. A leaf with one goes through the tree, where the
    /// pass sees the decoded text; one that stands for nothing of the
    /// kind goes there for nothing, and the HTML is the same either
    /// way. Without a text mark among the bytes nothing is searched.
    pub(crate) fn may_refer_in(&self, text: &str) -> bool {
        self.marked && text.as_bytes().contains(&b'&')
    }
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

#[cfg(test)]
mod tests {
    use super::TreeBytes;

    /// The search for a tree byte, by vectors or without, finds it
    /// wherever it stands in a text of any length, and finds nothing
    /// where there is none.
    #[test]
    fn a_tree_byte_is_found_wherever_it_stands() {
        for bytes in [&b"@"[..], b"@~", b"@~:_%"] {
            let tree_bytes = TreeBytes::new(bytes.to_vec(), false);
            for len in 0..70 {
                let mut text = vec![b'a'; len];
                assert!(!tree_bytes.held_in(&text), "{len}");
                assert!(!TreeBytes::NONE.held_in(&text), "{len}");
                for at in 0..len {
                    for &byte in bytes {
                        text[at] = byte;
                        assert!(tree_bytes.held_in(&text), "{byte} at {at} of {len}");
                    }
                    assert!(!TreeBytes::NONE.held_in(&text), "{at} of {len}");
                    text[at] = b'a';
                }
            }
        }
    }

    /// An `&` sends a leaf to the tree when a text mark is among the
    /// bytes, since a reference may stand for the mark, and never when
    /// there are trigger bytes alone or no bytes at all.
    #[test]
    fn a_reference_sends_a_leaf_to_the_tree_only_beside_a_text_mark() {
        let marked = TreeBytes::new(b"@~".to_vec(), true);
        let triggers_alone = TreeBytes::new(b"~".to_vec(), false);
        for text in ["&#64;", "a&#x40;b", "&commat;", "a & b", "&amp;"] {
            assert!(marked.may_refer_in(text), "{text}");
            assert!(!triggers_alone.may_refer_in(text), "{text}");
            assert!(!TreeBytes::NONE.may_refer_in(text), "{text}");
        }
        for text in ["", "a", "#64;", "a@b"] {
            assert!(!marked.may_refer_in(text), "{text}");
        }
    }

    #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
    #[test]
    fn gfm_mask_rejects_duplicates_and_mutated_extension_options() {
        use super::{GfmMask, Prepared};
        use crate::extension::{Extension, OptionDecl, OptionValue, Options};
        use std::sync::Arc;

        let empty = Options::new();
        assert_eq!(empty.prepared().gfm_mask, Some(GfmMask::NONE));

        let mut pair = Options::new();
        pair.extension(crate::native_gfm::tables())
            .extension(crate::native_gfm::tagfilter());
        assert_eq!(
            pair.prepared().gfm_mask,
            Some(GfmMask::TABLES.union(GfmMask::TAGFILTER))
        );

        let mut dup = Options::new();
        dup.extension(crate::native_gfm::tables())
            .extension(crate::native_gfm::tables());
        assert_eq!(dup.prepared().gfm_mask, None);

        struct OptExt;
        impl Extension for OptExt {
            fn name(&self) -> &str {
                "opt-ext"
            }
            fn option_decls(&self) -> Vec<OptionDecl> {
                vec![OptionDecl {
                    name: "flag".into(),
                    default: OptionValue::Bool(false),
                }]
            }
        }

        let mut with_opt = Options::new();
        with_opt
            .extension(crate::native_gfm::tables())
            .extension(Arc::new(OptExt));
        with_opt
            .set_extension_option("opt-ext", "flag", OptionValue::Bool(true))
            .expect("valid option");
        assert_eq!(Prepared::new(&with_opt).gfm_mask, None);
    }
}
