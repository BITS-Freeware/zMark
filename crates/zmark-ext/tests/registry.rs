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
