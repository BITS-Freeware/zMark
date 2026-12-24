//! The GFM disallowed raw HTML filter: raw HTML tags on a fixed
//! blacklist — `title`, `textarea`, `style`, `xmp`, `iframe`,
//! `noembed`, `noframes`, `script`, `plaintext` — have their `<`
//! replaced with `&lt;` on output, in HTML blocks and in inline raw
//! HTML alike. Filtering happens at render time over the literals the
//! core already produced; parsing is untouched.
//!
//! Every `<` in an inline raw HTML literal is checked, where cmark-gfm
//! checks only the literal's start. CommonMark keeps text inside one
//! inline node that a browser does not: the browser ends a comment at
//! `--!>`, and a processing instruction or a CDATA section (a bogus
//! comment in HTML) at the first `>`, so a `<script>` after either is a
//! real tag. Checking every `<` filters it. Elsewhere in a node it
//! changes nothing a browser shows: a comment is not shown, and `&lt;`
//! in an attribute value decodes to the same `<`. The cmark-gfm
//! differential lists the cases where the outputs differ.
//!
//! The matcher follows the reference's `is_tag` byte for byte: the
//! literal must start at `<`, an optional `/` allows closing tags, the
//! tag name matches case-insensitively in full, and the byte after it
//! must be whitespace, `>` or the `/>` of a self-closing tag. The
//! boundary whitespace is the reference's `cmark_isspace` class —
//! space, tab, carriage return and line feed; vertical tab and form
//! feed do not count there even though the core treats them as
//! whitespace (decision 0016 covers the class difference).

use zmark_core::extension::Extension;

/// The tags whose raw start tags are filtered.
const BLACKLIST: [&str; 9] = [
    "title",
    "textarea",
    "style",
    "xmp",
    "iframe",
    "noembed",
    "noframes",
    "script",
    "plaintext",
];

/// The GFM disallowed raw HTML filter extension.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Tagfilter;

impl Extension for Tagfilter {
    fn incremental(&self) -> zmark_core::extension::Incremental {
        // Each block parses from its own lines: nothing carries between
        // blocks, and there is no post-processing pass.
        zmark_core::extension::Incremental::BlockLocal
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        // A filter on rendered HTML only.
        Some(&[])
    }

    fn inline_from_scan(&self) -> bool {
        // The filter reads raw HTML as it renders, from the scan as
        // from the tree.
        true
    }

    fn name(&self) -> &str {
        "tagfilter"
    }

    fn filters_html(&self) -> bool {
        true
    }

    fn html_filter(&self, literal: &[u8]) -> bool {
        !starts_with_listed_tag(literal)
    }
}

/// Whether `literal` starts at a `<` that opens a raw tag on the
/// blacklist per the reference's `is_tag`. This runs at every `<` of
/// every raw HTML literal, so the name's first letter rules out most
/// listed names before any is compared, and a name is compared only as
/// far as it agrees.
fn starts_with_listed_tag(literal: &[u8]) -> bool {
    let Some(rest) = literal.strip_prefix(b"<") else {
        return false;
    };
    let rest = rest.strip_prefix(b"/").unwrap_or(rest);
    let Some(&first) = rest.first() else {
        return false;
    };
    let first = first.to_ascii_lowercase();
    BLACKLIST
        .iter()
        .any(|tag| tag.as_bytes()[0] == first && names_tag(rest, tag.as_bytes()))
}

/// Whether `rest`, what follows a raw tag's `<` and optional `/`,
/// starts with the name `tag`, in any case, and a byte that ends a
/// name. A literal that ends right after the name has no such byte
/// and is not filtered.
fn names_tag(rest: &[u8], tag: &[u8]) -> bool {
    rest.len() > tag.len()
        && rest
            .iter()
            .zip(tag)
            .all(|(have, want)| have.to_ascii_lowercase() == *want)
        && match &rest[tag.len()..] {
            [b'/', b'>', ..] => true,
            [byte, ..] => *byte == b'>' || is_boundary_space(*byte),
            [] => false,
        }
}

/// The reference's `cmark_isspace` as tagfilter sees it: space, tab,
/// carriage return and line feed.
fn is_boundary_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

/// The disallowed raw HTML filter as a shared extension value.
#[must_use]
pub fn tagfilter() -> std::sync::Arc<dyn Extension> {
    #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
    {
        zmark_core::native_gfm::tagfilter()
    }
    #[cfg(not(all(feature = "native-gfm", not(target_family = "wasm"))))]
    std::sync::Arc::new(Tagfilter)
}
