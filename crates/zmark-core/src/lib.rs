//! The zMark core: a CommonMark parser, its document tree, options, limits,
//! and the extension API.
//!
//! zMark parses Markdown in the two phases the specification itself
//! describes: first the block structure, line by line; then the inline
//! content of each leaf block, with the delimiter-stack algorithm from the
//! specification's appendix. The document is an arena tree whose nodes carry
//! source spans, so renderers and tools can map output back to the input.

#![deny(missing_docs)]

pub mod arena;
pub mod basic_html;
#[doc(hidden)]
pub mod debug;
pub mod extension;
mod inline;
#[cfg(feature = "native-gfm")]
#[doc(hidden)]
pub mod native_gfm;
pub mod node;
pub mod parser;
mod prepared;
pub mod problems;
mod scan;
pub mod session;
pub mod span;
#[cfg(feature = "stage1")]
#[doc(hidden)]
pub mod stage1;

/// Unicode classification for extension scanners, the same classes the
/// inline phase uses: `is_space` covers Unicode Zs, Zl and Zp plus
/// tab, newline, form feed and carriage return; `is_punct_or_symbol`
/// covers Unicode P* and S*.
pub mod unicode {
    pub use crate::inline::unicode::{is_punct_or_symbol, is_space};
}

pub use inline::{code_span_value, normalize_code};

#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
pub use inline::{FragmentLinkDefs, ResolvedLinkDef};

/// Returns `true` when `ext` is one of the core-owned canonical GFM
/// built-in extensions (verified by receiver-pointer identity when
/// `native-gfm` is compiled in). Not part of the stable API.
#[cfg(feature = "_incremental-seam")]
#[doc(hidden)]
#[must_use]
pub fn is_canonical_gfm_extension(ext: &dyn extension::Extension) -> bool {
    #[cfg(feature = "native-gfm")]
    {
        native_gfm::is_canonical_gfm_extension(ext)
    }
    #[cfg(not(feature = "native-gfm"))]
    {
        let _ = ext;
        false
    }
}

/// Decodes HTML character references in `text` once, leaving backslash
/// escapes untouched. Not part of the stable API.
#[doc(hidden)]
#[must_use]
pub fn decode_html_entities(text: &str) -> std::borrow::Cow<'_, str> {
    inline::unescape_html_f(text)
}

pub use parser::{Document, parse_document};
pub use session::{Session, to_html};

/// The version of this crate, from its manifest.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

// The README's examples run as doctests, so the page crates.io shows
// cannot drift from the API.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
