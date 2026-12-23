//! A reusable session (decision 0074): every document parses and renders
//! exactly as a one-off call would, whatever the session handled before,
//! and nothing one document defines reaches the next.

use zmark_core::Session;
use zmark_core::basic_html::{render, render_with};
use zmark_core::extension::Options;
use zmark_core::parse_document;
use zmark_core::parser::{InputTooLarge, parse_with};

const SPEC: &str = include_str!("../../../spec/spec.txt");

fn spec_inputs() -> Vec<String> {
    zmark_spec_harness::parse(SPEC)
        .expect("the vendored spec parses")
        .into_iter()
        .map(|example| example.markdown)
        .collect()
}

/// The one-off result, with the tree's debug form, its definitions, and
/// its problems, so a session that leaked any state would differ.
fn one_off(src: &str) -> (String, String, usize, usize) {
    let document = parse_document(src);
    (
        render(&document),
        format!("{:?}", document.arena),
        document.defs.len(),
        document.problems.len(),
    )
}

#[test]
fn every_spec_example_matches_a_one_off_parse_in_either_order() {
    let inputs = spec_inputs();
    let expected: Vec<_> = inputs.iter().map(|src| one_off(src)).collect();
    let options = Options::new();
    let mut session = Session::new();
    let forwards = (0..inputs.len()).collect::<Vec<_>>();
    let backwards = (0..inputs.len()).rev().collect::<Vec<_>>();
    for order in [forwards, backwards] {
        for index in order {
            let document = session.parse(&inputs[index], &options);
            let html = session.render_html(&document, &options).to_owned();
            let got = (
                html,
                format!("{:?}", document.arena),
                document.defs.len(),
                document.problems.len(),
            );
            assert_eq!(got, expected[index], "example {}", index + 1);
            session.recycle(document);
        }
    }
}

#[test]
fn to_html_matches_render_for_every_spec_example() {
    let options = Options::new();
    let mut session = Session::new();
    for src in spec_inputs() {
        let html = session.to_html(&src, &options).expect("no limit set");
        assert_eq!(html, render(&parse_document(&src)), "{src:?}");
    }
}

#[test]
fn definitions_do_not_reach_the_next_document() {
    let options = Options::new();
    let mut session = Session::new();
    let first = session
        .to_html("[x]\n\n[x]: https://example.com\n", &options)
        .expect("no limit set")
        .to_owned();
    assert_eq!(first, "<p><a href=\"https://example.com\">x</a></p>\n");
    let second = session.to_html("[x]\n", &options).expect("no limit set");
    assert_eq!(second, "<p>[x]</p>\n");
}

#[test]
fn problems_and_definitions_start_empty_for_each_document() {
    let options = Options::new();
    let mut session = Session::new();
    let first = session.parse("[a]: /u\n[a]: /v\n\n[b][missing]\n", &options);
    assert_eq!(first.defs.len(), 2);
    assert!(!first.problems.is_empty());
    session.recycle(first);
    let second = session.parse("plain\n", &options);
    assert!(second.defs.is_empty());
    assert!(second.problems.is_empty());
    assert!(second.link_defs.is_empty());
}

#[test]
fn a_kept_document_stays_whole_while_the_session_moves_on() {
    let options = Options::new();
    let mut session = Session::new();
    let kept = session.parse("# Kept\n\n- one\n- two\n", &options);
    for other in ["*a*", "> b\n> c", "1. d\n\n   e"] {
        let document = session.parse(other, &options);
        session.recycle(document);
    }
    assert_eq!(
        session.render_html(&kept, &options),
        "<h1>Kept</h1>\n<ul>\n<li>one</li>\n<li>two</li>\n</ul>\n"
    );
}

#[test]
fn a_one_off_document_can_be_recycled() {
    let options = Options::new();
    let mut session = Session::new();
    session.recycle(parse_with("a *b* [c](/d)\n", &options));
    let html = session.to_html("e\n", &options).expect("no limit set");
    assert_eq!(html, "<p>e</p>\n");
}

#[test]
fn the_input_limit_refuses_before_parsing() {
    let mut options = Options::new();
    options.max_input_bytes(4);
    let mut session = Session::new();
    let refused = |error: InputTooLarge| (error.len, error.limit);
    assert_eq!(
        session.to_html("hello", &options).map_err(refused),
        Err((5, 4))
    );
    assert_eq!(
        session.try_parse("hello", &options).err().map(refused),
        Some((5, 4))
    );
    assert_eq!(session.to_html("hi", &options), Ok("<p>hi</p>\n"));
}

#[test]
fn a_large_document_then_small_ones_render_alike() {
    let options = Options::new();
    let large: String = (0..2_000)
        .map(|n| format!("{n}. item *{n}* with `code` and [link](/u{n})\n\n> quote {n}\n\n"))
        .collect();
    let mut session = Session::new();
    let html = session.to_html(&large, &options).expect("no limit set");
    assert_eq!(html, render_with(&parse_with(&large, &options), &options));
    for small in ["x", "", "\n\n", "- a\n- b"] {
        let html = session.to_html(small, &options).expect("no limit set");
        assert_eq!(html, render(&parse_document(small)), "{small:?}");
    }
}

#[test]
fn a_session_prints_its_name() {
    assert_eq!(format!("{:?}", Session::new()), "Session { .. }");
}
