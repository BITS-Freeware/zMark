//! Round-trip gate: every CommonMark spec example must survive being
//! written back to Markdown and re-parsed, both in rendered HTML and in
//! the writer's own output.

use zmark_core::basic_html::render;
use zmark_core::parser::parse_document;
use zmark_spec_harness::parse as parse_spec;
use zmark_writer::to_common_mark;

/// Returns the example numbers failing HTML round-trip or idempotence, with
/// a short diff-style summary for each.
fn collect_failures() -> Vec<(usize, &'static str, String)> {
    let spec = include_str!("../../../spec/spec.txt");
    let examples = match parse_spec(spec) {
        Ok(examples) => examples,
        Err(error) => panic!("spec.txt must parse: {error}"),
    };
    let mut failures = Vec::new();
    for example in &examples {
        let source = &example.markdown;
        let doc1 = parse_document(source);
        let written1 = to_common_mark(&doc1);
        let html1 = render(&doc1);
        let doc2 = parse_document(&written1);
        let html2 = render(&doc2);
        if html1 != html2 {
            failures.push((
                example.number,
                "html",
                format!(
                    "source:\n{source}\nwritten:\n{written1}\nhtml1:\n{html1}\nhtml2:\n{html2}"
                ),
            ));
            continue;
        }
        let written2 = to_common_mark(&doc2);
        if written2 != written1 {
            failures.push((
                example.number,
                "idempotence",
                format!("written1:\n{written1}\nwritten2:\n{written2}"),
            ));
        }
    }
    failures
}

#[test]
fn spec_examples_round_trip() {
    let spec = include_str!("../../../spec/spec.txt");
    let count = parse_spec(spec).expect("spec parses").len();
    assert_eq!(count, 652, "spec example count drifted");
    let failures = collect_failures();
    if !failures.is_empty() {
        for (number, kind, detail) in &failures {
            eprintln!("example {number} [{kind}]\n{detail}\n---");
        }
        let numbers: Vec<String> = failures.iter().map(|(n, _, _)| n.to_string()).collect();
        panic!(
            "{} failing examples: {}",
            failures.len(),
            numbers.join(", ")
        );
    }
}

/// The writer for `source`, for use in the golden tests below.
fn written(source: &str) -> String {
    to_common_mark(&parse_document(source))
}

#[test]
fn setext_headings_normalize_to_atx() {
    assert_eq!(
        written("Title\n=====\n\nSection\n---\n"),
        "# Title\n\n## Section\n"
    );
}

#[test]
fn bullet_and_ordered_markers_normalize() {
    assert_eq!(written("* a\n+ b\n"), "- a\n\n+ b\n");
    assert_eq!(written("3) a\n4) b\n"), "3. a\n4. b\n");
}

#[test]
fn adjacent_lists_rotate_markers_to_stay_separate() {
    assert_eq!(written("- a\n\n+ b\n\n* c\n"), "- a\n\n+ b\n\n* c\n");
    assert_eq!(written("1. a\n\n1) b\n"), "1. a\n\n1) b\n");
}

#[test]
fn thematic_breaks_normalize() {
    assert_eq!(written("***\n_ _ _\n"), "---\n\n---\n");
}

#[test]
fn fence_sizing_grows_with_inner_runs() {
    assert_eq!(written("```\nplain\n```\n"), "```\nplain\n```\n");
    assert_eq!(written("```\na ``` b\n```\n"), "````\na ``` b\n````\n");
    assert_eq!(written("    indented\n"), "```\nindented\n```\n");
}

#[test]
fn code_spans_keep_their_content() {
    assert_eq!(written("` raw `"), "` raw `\n");
    assert_eq!(written("``two ` ``"), "``two ` ``\n");
    assert_eq!(written("`` `x` ``"), "`` `x` ``\n");
}

#[test]
fn text_escaping_stays_minimal() {
    assert_eq!(written("a * b\n"), "a * b\n");
    assert_eq!(written("\\*a\\*\n"), "\\*a\\*\n");
    assert_eq!(written("2 &lt; 3\n"), "2 \\< 3\n");
    assert_eq!(written("a<br>b\n"), "a<br>b\n"); // inline html is verbatim
}

#[test]
fn nested_emphasis_switches_delimiters() {
    assert_eq!(written("***a***\n"), "***a***\n");
    assert_eq!(written("**_a_**\n"), "**_a_**\n");
    assert_eq!(written("*a **b** c*\n"), "*a **b** c*\n");
}

#[test]
fn reference_definitions_are_reemitted() {
    assert_eq!(
        written("[a][b]\n\n[b]: /u \"t\"\n"),
        "[a](/u \"t\")\n\n[b]: /u \"t\"\n"
    );
}

#[test]
fn empty_containers_survive() {
    assert_eq!(written(">\n"), ">\n");
    assert_eq!(written("-\n\n  foo\n"), "- \n\nfoo\n");
    assert_eq!(written("- foo\n-\n- bar\n"), "- foo\n- \n- bar\n");
}

#[test]
fn thematic_breaks_avoid_marker_and_setext_collisions() {
    // `- ---` is itself a thematic break, so the rule character differs
    // from the marker character.
    assert_eq!(written("- Foo\n- * * *\n"), "- Foo\n- ***\n");
    // After paragraph content with no blank line, `---` would be a setext
    // underline.
    assert_eq!(written("- a\n  ***\n"), "- a\n  ***\n");
}

#[test]
fn heading_content_escapes_closing_sequences() {
    assert_eq!(written("# \\# foo\n"), "# \\# foo\n");
    assert_eq!(written("# a \\#\n"), "# a \\#\n");
    assert_eq!(written("# a#b\n"), "# a#b\n");
}

#[test]
fn heading_content_stays_on_one_line() {
    // A setext heading covering two lines with emphasis spanning them.
    assert_eq!(written("Foo *bar\nbaz*\n===\n"), "# Foo *bar&#10;baz*\n");
    // A hard break inside a two-line setext heading keeps the setext form.
    assert_eq!(written("Foo  \nbar\n===\n"), "Foo  \nbar\n===\n");
}

#[test]
fn unusual_destinations_reparse() {
    assert_eq!(
        written("[a](b%20c\\)d \"ti\\\"tle\")\n"),
        "[a](<b%20c)d> \"ti\\\"tle\")\n"
    );
    assert_eq!(written("[a](x&amp;y)\n"), "[a](x&amp;y)\n");
}

/// Adversarial inputs beyond the spec corpus must also round-trip.
#[test]
fn stress_inputs_round_trip() {
    let inputs = [
        "> - a\n>   - b\n>     - c\n",
        "- > quoted\n> more\n",
        "1. a\n\n   1. b\n\n      1. c\n",
        "- ```\n  code\n  ```\n- after\n",
        "> ```\n> x\n> ```\n",
        "******deep******\n",
        "****both****\n",
        "***nested*** ***pairs***\n",
        "**a *b* c** *d **e** f*\n",
        "*_a_* __b__ _c_\n",
        "[a](<>) [b](< >) [c](x\\ y)\n",
        "[a]: <>\n\n[b]: x \"a\\\"b\"\n\n[c]: &#10;\n",
        "[a\\]b]: u\n\n[a\\]b]\n",
        "|not|a|table|\n",
        "~~~\ntilde ~~~ block\n~~~\n",
        "``` a&#96;b\ninfo with backtick\n```\n",
        "<div>\n\n  <span>x</span>\n\n</div>\n",
        "a  \nb  \n",
        "term\n: def\n",
        "&#35;&#35; not heading\n",
        "1\\. not list\n",
        "\\- not list\n",
        "foo&#10;&#10;bar\n",
        "- \n\n  x\n",
        "> > > deep\n",
        "* * *\n\n---\n\n___\n",
        "[x](y \"t\") *em* `c` <b>r</b>\n",
        "h\u{e9}llo — em\u{2014}dash ✓\n",
        "a\\\nb\n",
        "- a\n  ---\n",
        // A literal `*` kept raw by the space after it: that space must
        // stay a space, even where the source split the text at an
        // escape.
        "&amp; \\*  =*%x=y***&#>=",
        // An opener nested two levels down is judged by the character
        // right before it, wherever the source split the text there.
        "**x *y\\| *z* w* v**",
        "**x *y\\| **z** w* v**",
    ];
    for source in inputs {
        let doc1 = parse_document(source);
        let once = to_common_mark(&doc1);
        let html1 = render(&doc1);
        let doc2 = parse_document(&once);
        assert_eq!(
            render(&doc2),
            html1,
            "html round-trip failed for {source:?} (written {once:?})"
        );
        let twice = to_common_mark(&doc2);
        assert_eq!(
            twice, once,
            "idempotence failed for {source:?} (written {once:?})"
        );
    }
}

/// A list nested inside a list does not decide its parent's marker for
/// the parent's next sibling list: the sibling rotates away from the
/// parent's own marker.
#[test]
fn a_nested_list_does_not_hide_its_parents_marker() {
    assert_eq!(written("- a\n  1. b\n\n* c\n"), "- a\n  1. b\n\n+ c\n");
    assert_eq!(written("1. a\n   - b\n\n1) c\n"), "1. a\n   - b\n\n1) c\n");
    for source in ["- a\n  1. b\n\n* c\n", "1. a\n   - b\n\n1) c\n"] {
        let doc1 = parse_document(source);
        let once = to_common_mark(&doc1);
        let doc2 = parse_document(&once);
        assert_eq!(render(&doc2), render(&doc1), "for {source:?}");
    }
}

/// A link reference definition in a list item counts as a block when
/// deciding whether the list is loose (decision 0071), so the writer
/// keeps it in the item, where it stands; moved to the end, it left a
/// one-item loose list tight.
#[test]
fn definitions_in_list_items_stay_in_place() {
    assert_eq!(
        written("- item\n\n  [r]: /u\n\nx [r]\n"),
        "- item\n  \n  [r]: /u\n\nx [r](/u)\n"
    );
    assert_eq!(written("- [r]: /u\n\n  item\n"), "- [r]: /u\n  \n  item\n");
    assert_eq!(
        written("- a\n  - b\n\n    [r]: /u\n- c\n"),
        "- a\n  - b\n    \n    [r]: /u\n- c\n"
    );
    for source in [
        "- item\n\n  [r]: /u\n\nx [r]\n",
        "- [r]: /u\n\n  item\n",
        "- a\n  - b\n\n    [r]: /u\n- c\n",
        "- # h\n  [r]: /u\n- c\n",
        "> - a\n>\n>   [r]: /u\n",
        "- [r]: /u\n\n  [s]: /v\n",
        "- [r]: /u\n  item\n\n[s]: /v\n",
    ] {
        let doc1 = parse_document(source);
        let once = to_common_mark(&doc1);
        let doc2 = parse_document(&once);
        assert_eq!(
            render(&doc2),
            render(&doc1),
            "for {source:?} (written {once:?})"
        );
        assert_eq!(to_common_mark(&doc2), once, "idempotence for {source:?}");
    }
}

/// Each source with the text it is written as, which must read back the
/// same.
fn written_as(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        let text = written(source);
        assert_eq!(&text, expected, "written from {source:?}");
        assert_eq!(
            render(&parse_document(&text)),
            render(&parse_document(source)),
            "{source:?} reads back differently from {text:?}"
        );
    }
}

/// Only the first item of a list stands on the line of the markers
/// around the list.
#[test]
fn a_list_that_starts_an_item_keeps_its_items() {
    written_as(&[
        ("- - a\n  - b\n", "- - a\n  - b\n"),
        ("- 1. a\n  2. b\n- c\n", "- 1. a\n  2. b\n- c\n"),
        ("> - a\n> - b\n", "> - a\n> - b\n"),
    ]);
}

/// Digits of any length a list number can have, however the source
/// spells them, stay text.
#[test]
fn text_that_looks_like_a_list_number_is_escaped() {
    written_as(&[
        ("1986\\. A year\n", "1986\\. A year\n"),
        ("12&#41; b\n", "12\\) b\n"),
        ("1&#50;&#46; b\n", "12\\. b\n"),
        ("123456789\\.\n", "123456789\\.\n"),
        ("1234567890. b\n", "1234567890. b\n"),
        ("3.14 is pi\n", "3.14 is pi\n"),
    ]);
}

/// Bullets with nothing after them are not a thematic break.
#[test]
fn nested_empty_lists_are_not_a_rule() {
    written_as(&[
        ("- - *\n", "- - + \n"),
        ("- - - - *\n", "- - + - - \n"),
        ("> - - *\n", "> - - + \n"),
        ("- - * - - *\n", "- - + - - + \n"),
        ("1. - - *\n", "1. - - + \n"),
        ("- - 1.\n", "- - 1. \n"),
    ]);
}

/// Raw HTML left open at the end of a container takes no blank line and
/// no definition written after it.
#[test]
fn open_raw_html_takes_nothing_written_after_it() {
    written_as(&[
        ("1. <!--\n> a\n", "1. <!--\n> a\n"),
        ("> <!--\n\n> a\n", "> <!--\n\n> a\n"),
        ("[b]: v\n\n<!-- [b]\n", "[b]: v\n\n<!-- [b]\n"),
        ("a\n\n[b]: v\n\n- <!--\n", "a\n\n- <!--\n[b]: v\n"),
        ("- <!-- a -->\n- b\n", "- <!-- a -->\n- b\n"),
    ]);
}

/// A tag inside a paragraph stays inside it, wherever its line starts.
#[test]
fn a_tag_in_a_paragraph_opens_no_html_block() {
    written_as(&[
        ("<b>\\\na\n", "<b>\\\na\n"),
        ("[b]: v\n<b>\n", "[b]: v\n<b>\n"),
        ("[b]: v\n    <div>\n", "[b]: v\n    <div>\n"),
        ("a\\\n    <div>\n", "a  \n    <div>\n"),
        ("a <b\n    > c\n", "a <b\n    > c\n"),
        ("a <b\nc> d\n===\n", "a <b\nc> d\n===\n"),
    ]);
}

/// The indentation of raw HTML is part of it, and neither adds to a list
/// marker's nor makes the text part of the list before it.
#[test]
fn indented_raw_html_keeps_its_place() {
    written_as(&[
        ("-\n    <div>\n", "-\n    <div>\n"),
        ("-   a\n\n  <div>\n", "-   a\n\n  <div>\n"),
        // A list or a quote before the marker does not keep the text on
        // its line, and three markers alone are not a rule.
        ("- > a\n  -\n     <div>\n", "- > a\n  -\n     <div>\n"),
        ("+ * +\n         <div>\n", "- - +\n         <div>\n"),
        ("1.\n     </pre>\n  <pre>\n", "1.\n     </pre>\n\n  <pre>\n"),
        (">   <div>\n", ">   <div>\n"),
        // A tab reaches as far as it did.
        (">> \t<div>\n", ">  > \t<div>\n"),
        ("   >   \t<div>\n", "   >   \t<div>\n"),
    ]);
}

/// Emphasis can open before a hard break only in its backslash form.
#[test]
fn emphasis_that_starts_with_a_hard_break_opens() {
    written_as(&[("*\\\na*\n", "*\\\na*\n")]);
}

/// A rule differs from the bullet right before it, whatever stands
/// before that one.
#[test]
fn a_rule_does_not_run_into_its_bullet() {
    written_as(&[
        ("* - ***\n", "- - ***\n"),
        ("-\n\n+\n\n* + ---\n", "- \n\n+ \n\n* - ***\n"),
        ("- > ***\n", "- > ---\n"),
    ]);
}

/// A line break that is written as a reference is punctuation to the
/// delimiters beside it, and in an image's text it is a space.
#[test]
fn a_break_written_as_a_reference_keeps_what_it_was() {
    written_as(&[
        ("a\n*\n*\n===\n", "# a&#10;\\*&#10;\\*\n"),
        ("*a*\n(*b*)\n===\n", "# *a*&#10;(*b*)\n"),
        ("![a\nb](/u)\n===\n", "# ![a&#32;b](/u)\n"),
        ("![a\n<b>](/u)\n", "![a&#32;<b>](/u)\n"),
        ("(*&#32;\n*)\n", "(\\*&#32;\n\\*)\n"),
    ]);
}

/// A link inside a link can only be an autolink.
#[test]
fn an_autolink_in_a_link_stays_one() {
    written_as(&[
        ("[<x@y.zz>](/u)\n", "[<x@y.zz>](/u)\n"),
        ("[*<https://a.b>*](/u)\n", "[*<https://a.b>*](/u)\n"),
        (
            "[![<https://a.b>](/v)](/u)\n",
            "[![<https://a.b>](/v)](/u)\n",
        ),
        ("<https://a.b>\n", "[https://a.b](https://a.b)\n"),
    ]);
}

/// Emphasis that opens inside a word would close the emphasis around it
/// if both used the same character.
#[test]
fn emphasis_inside_a_word_differs_from_the_emphasis_around_it() {
    written_as(&[
        ("_a*b*_\n", "_a*b*_\n"),
        ("__a*b*__\n", "__a*b*__\n"),
        ("*a *b**\n", "*a _b_*\n"),
        ("_a[c*b*](/u)_\n", "*a[c*b*](/u)*\n"),
    ]);
}
