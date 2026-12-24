//! A reusable session with the built-in extensions (decision 0074): every
//! document renders as a one-off call renders it, while the session moves
//! between option sets and keeps its storage from one document to the
//! next.

use zmark_core::Session;
use zmark_core::basic_html::render_with;
use zmark_core::extension::Options;
use zmark_core::parser::parse_with;

const SPECS: [&str; 13] = [
    include_str!("../spec/strikethrough.md"),
    include_str!("../spec/tables.md"),
    include_str!("../spec/autolink.md"),
    include_str!("../spec/tasklist.md"),
    include_str!("../spec/tagfilter.md"),
    include_str!("../spec/footnotes.md"),
    include_str!("../spec/front_matter.md"),
    include_str!("../spec/heading_identifiers.md"),
    include_str!("../spec/description_lists.md"),
    include_str!("../spec/math.md"),
    include_str!("../spec/wiki_links.md"),
    include_str!("../spec/highlight.md"),
    include_str!("../spec/smart_typography.md"),
];

fn options_for(name: &str) -> Options {
    let mut options = Options::new();
    for extension in zmark_ext::by_name(name).expect("a built-in name") {
        options.extension(extension);
    }
    options
}

#[test]
fn every_extension_example_matches_a_one_off_render_across_option_sets() {
    let option_sets = [Options::new(), options_for("gfm"), options_for("all")];
    let mut session = Session::new();
    let mut checked = 0;
    for spec in SPECS {
        for example in zmark_spec_harness::parse(spec).expect("the spec parses") {
            // Each example goes through every option set in turn, so the
            // session's storage comes from a document parsed with other
            // extensions each time.
            for options in &option_sets {
                let expected = render_with(&parse_with(&example.markdown, options), options);
                let html = session
                    .to_html(&example.markdown, options)
                    .expect("no limit set");
                assert_eq!(html, expected, "example {}", example.number);
                checked += 1;
            }
        }
    }
    assert!(checked > 300, "only {checked} renders were compared");
}

#[test]
fn footnotes_and_heading_identifiers_start_over_for_each_document() {
    let options = options_for("all");
    let mut session = Session::new();
    let src = "# Title\n\nText[^n].\n\n[^n]: Note.\n";
    let first = session
        .to_html(src, &options)
        .expect("no limit set")
        .to_owned();
    let second = session.to_html(src, &options).expect("no limit set");
    assert_eq!(first, second);
    assert_eq!(second, render_with(&parse_with(src, &options), &options));
}

/// A session gives a document's extension nodes the storage of those an
/// earlier document dropped (decision 0097), so each table cell here is
/// made in the box of a cell that had an alignment: the new one keeps
/// neither that kind nor those attributes.
#[test]
fn extension_nodes_keep_nothing_of_the_document_before() {
    let options = options_for("all");
    let mut session = Session::new();
    let aligned = "| a | b |\n|:-|-:|\n| c | d |\n\nTerm\n: Details\n";
    let plain = "Term\n: Details\n\n| e | f |\n|-|-|\n| g | h |\n";
    for src in [aligned, plain, aligned] {
        let document = session.parse(src, &options);
        let expected = parse_with(src, &options);
        assert_eq!(
            format!("{:?}", document.arena),
            format!("{:?}", expected.arena),
            "{src:?}"
        );
        session.recycle(document);
    }
}
