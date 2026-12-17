//! The shared built-in registry (`by_name`, `BUILTIN_NAMES`) that every
//! binding and the CLI resolve names through.

use zmark_core::basic_html::render_with;
use zmark_core::extension::Options;
use zmark_core::parser::parse_with;

/// The bundle names; every other registry name is a single built-in.
const BUNDLES: [&str; 2] = ["gfm", "all"];

#[test]
fn every_listed_name_resolves() {
    for name in zmark_ext::BUILTIN_NAMES {
        let extensions = zmark_ext::by_name(name).unwrap_or_else(|| panic!("{name} resolves"));
        assert!(!extensions.is_empty(), "{name} enables something");
    }
}

#[test]
fn a_single_name_enables_the_extension_of_that_name() {
    for name in zmark_ext::BUILTIN_NAMES {
        if BUNDLES.contains(name) {
            continue;
        }
        let extensions = zmark_ext::by_name(name).expect("resolves");
        assert_eq!(extensions.len(), 1, "{name} is one extension");
        assert_eq!(extensions[0].name(), *name, "{name}");
    }
}

#[test]
fn all_holds_every_single_built_in_once() {
    let all: Vec<String> = zmark_ext::by_name("all")
        .expect("all resolves")
        .iter()
        .map(|extension| extension.name().to_owned())
        .collect();
    for name in zmark_ext::BUILTIN_NAMES {
        if BUNDLES.contains(name) {
            continue;
        }
        assert_eq!(
            all.iter().filter(|member| member == name).count(),
            1,
            "all holds {name} exactly once"
        );
    }
    assert_eq!(all.len(), zmark_ext::BUILTIN_NAMES.len() - BUNDLES.len());
}

#[test]
fn unknown_names_resolve_to_nothing() {
    for name in ["", "GFM", "table", "wiki-links", "smart"] {
        assert!(zmark_ext::by_name(name).is_none(), "{name:?} is unknown");
    }
}

#[test]
fn all_renders_each_editor_feature() {
    let mut options = Options::default();
    for extension in zmark_ext::by_name("all").expect("all resolves") {
        options.extension(extension);
    }
    let html = render_with(
        &parse_with("$x$ [[Page|label]] ==mark== ~~del~~\n", &options),
        &options,
    );
    assert_eq!(
        html,
        "<p><span data-math-style=\"inline\">x</span> \
         <a href=\"Page\" class=\"wikilink\">label</a> \
         <mark>mark</mark> <del>del</del></p>\n"
    );
}

/// Every built-in declares the bytes its block start can act on, so a
/// line of plain text takes the parser's short way whatever set is
/// registered. One that declared nothing would be asked about every
/// line, and would send every line of every document the long way.
#[test]
fn every_builtin_declares_its_block_start_bytes() {
    for name in zmark_ext::BUILTIN_NAMES {
        for extension in zmark_ext::by_name(name).expect("a built-in name") {
            assert!(
                extension.block_start_bytes().is_some(),
                "{} declares no block start bytes",
                extension.name()
            );
        }
    }
}

/// The declared bytes are the ones the block starts act on: each
/// construct still opens on its marker, at the start of a line and
/// after a container's prefix, and a table takes a row that begins
/// with any byte while it is the innermost open block.
#[test]
fn declared_block_start_bytes_let_every_construct_start() {
    let mut options = zmark_core::extension::Options::new();
    for extension in zmark_ext::by_name("all").expect("the full set") {
        options.extension(extension);
    }
    let html = |src: &str| {
        zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(src, &options),
            &options,
        )
    };
    // A table: the delimiter row begins with a pipe, a colon or a
    // hyphen, and the body rows with anything.
    for delimiter in ["| - | - |", ":- | -:", "-|-"] {
        let out = html(&format!("a | b\n{delimiter}\nx | y\n1 | 2\n"));
        assert!(out.contains("<table>"), "{out}");
        assert!(out.contains(">x</td>") && out.contains(">1</td>"), "{out}");
    }
    // In a block quote and a list item, after text lines.
    let out = html("> text\n>\n> a | b\n> :- | -\n> x | y\n");
    assert!(out.contains("<blockquote>\n<p>text</p>\n<table>"), "{out}");
    let out = html("- text\n\n  a | b\n  -|-\n  x | y\n");
    assert!(out.contains("<p>text</p>\n<table>"), "{out}");
    // A footnote definition, a description, a task item.
    let out = html("text[^n]\n\n[^n]: note\n");
    assert!(out.contains("class=\"footnotes\""), "{out}");
    let out = html("term\n: description\n");
    assert!(out.contains("<dd>description</dd>"), "{out}");
    let out = html("term\n\n~ description\n");
    assert!(out.contains("<dd>"), "{out}");
    let out = html("- [x] done\n- [ ] open\n");
    assert_eq!(out.matches("type=\"checkbox\"").count(), 2, "{out}");
    // A paragraph line that begins with a declared byte and starts
    // nothing stays text.
    let out = html("text\n[not a note\n:colon\n");
    assert!(out.starts_with("<p>text\n[not a note\n:colon</p>"), "{out}");
}
