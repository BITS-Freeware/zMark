//! Fuzz target: the safe preset and the raw HTML policies. The first
//! byte picks the policy (`omit` through `Options::safe`, or `escape`)
//! and the extension set (every built-in, the GFM set, or none); the
//! rest is the document. Whatever the document holds, the output may
//! contain only the tags the renderer and the built-ins generate, the
//! omission comment, and no link or image destination the URL policy
//! refuses: no raw tag survives.

#![no_main]

use libfuzzer_sys::fuzz_target;
use zmark_core::basic_html::{is_dangerous_url, render_with};
use zmark_core::extension::{Options, RawHtml};
use zmark_core::parser::parse_with;

/// Every tag the renderer and the built-in extensions write.
const TAGS: &[&str] = &[
    "a",
    "blockquote",
    "br",
    "code",
    "dd",
    "del",
    "div",
    "dl",
    "dt",
    "em",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "img",
    "input",
    "li",
    "mark",
    "ol",
    "p",
    "pre",
    "section",
    "span",
    "strong",
    "sup",
    "table",
    "tbody",
    "td",
    "th",
    "thead",
    "tr",
    "ul",
];

const OMITTED: &str = "<!-- raw HTML omitted -->";

fuzz_target!(|data: &[u8]| {
    let Some((&pick, rest)) = data.split_first() else {
        return;
    };
    let mut options = if pick & 1 == 0 {
        Options::safe()
    } else {
        let mut options = Options::new();
        options.raw_html(RawHtml::Escape);
        options
    };
    let set = match (pick >> 1) % 3 {
        0 => Some("all"),
        1 => Some("gfm"),
        _ => None,
    };
    if let Some(set) = set {
        for extension in zmark_ext::by_name(set).expect("the bundle exists") {
            options.extension(extension);
        }
    }
    let source = String::from_utf8_lossy(rest);
    let html = render_with(&parse_with(&source, &options), &options);
    let mut rest = html.as_str();
    while let Some(at) = rest.find('<') {
        let tag = &rest[at..];
        if let Some(after) = tag.strip_prefix(OMITTED) {
            assert_eq!(
                options.raw_html_policy(),
                RawHtml::Omit,
                "an omission under escape"
            );
            rest = after;
            continue;
        }
        let end = tag
            .find('>')
            .unwrap_or_else(|| panic!("an unclosed tag in {html:?}"));
        let inside = &tag[1..end];
        let name: String = inside
            .trim_start_matches('/')
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect();
        assert!(
            TAGS.contains(&name.as_str()),
            "a tag the renderer does not write: <{inside}> in {html:?} from {source:?}"
        );
        for attribute in ["href=\"", "src=\""] {
            if let Some(start) = inside.find(attribute) {
                let value = &inside[start + attribute.len()..];
                let value = &value[..value.find('"').unwrap_or(value.len())];
                assert!(
                    !is_dangerous_url(value),
                    "a refused destination survived: {value:?} from {source:?}"
                );
            }
        }
        rest = &tag[end + 1..];
    }
});
