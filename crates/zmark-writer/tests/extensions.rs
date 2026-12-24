//! Round-trip gate with extensions: every example of every built-in
//! extension's spec file, and every CommonMark spec example, written back
//! with the extensions it was parsed with, must render to the same HTML
//! and write to the same text a second time.

use zmark_core::basic_html::render_with;
use zmark_core::extension::Options;
use zmark_core::parser::Document;
use zmark_core::parser::parse_with;
use zmark_spec_harness::parse as parse_spec;
use zmark_writer::{to_common_mark_unverified, to_common_mark_with};

/// A writer entry point.
type Write = fn(&Document<'_>, &str, &Options) -> String;

/// The spec files, each with the built-in names it runs under.
const SPECS: &[(&str, &str, &str)] = &[
    (
        "strikethrough",
        "strikethrough",
        include_str!("../../zmark-ext/spec/strikethrough.md"),
    ),
    (
        "tables",
        "tables",
        include_str!("../../zmark-ext/spec/tables.md"),
    ),
    (
        "autolink",
        "autolink",
        include_str!("../../zmark-ext/spec/autolink.md"),
    ),
    (
        "tasklist",
        "tasklist",
        include_str!("../../zmark-ext/spec/tasklist.md"),
    ),
    (
        "tagfilter",
        "tagfilter",
        include_str!("../../zmark-ext/spec/tagfilter.md"),
    ),
    (
        "footnotes",
        "footnotes",
        include_str!("../../zmark-ext/spec/footnotes.md"),
    ),
    (
        "front_matter",
        "front_matter",
        include_str!("../../zmark-ext/spec/front_matter.md"),
    ),
    (
        "heading_identifiers",
        "heading_identifiers",
        include_str!("../../zmark-ext/spec/heading_identifiers.md"),
    ),
    (
        "description_lists",
        "description_lists",
        include_str!("../../zmark-ext/spec/description_lists.md"),
    ),
    ("math", "math", include_str!("../../zmark-ext/spec/math.md")),
    (
        "wiki_links",
        "wiki_links",
        include_str!("../../zmark-ext/spec/wiki_links.md"),
    ),
    (
        "highlight",
        "highlight",
        include_str!("../../zmark-ext/spec/highlight.md"),
    ),
    (
        "smart_typography",
        "smart_typography",
        include_str!("../../zmark-ext/spec/smart_typography.md"),
    ),
    ("commonmark", "", include_str!("../../../spec/spec.txt")),
];

fn options(names: &[&str]) -> Options {
    let mut options = Options::new();
    for name in names {
        for extension in zmark_ext::by_name(name).expect("a built-in name") {
            if options.by_name(extension.name()).is_none() {
                options.extension(extension);
            }
        }
    }
    options
}

/// Writes `source` back and returns why it fails to round-trip, if it does.
fn round_trip(source: &str, options: &Options, write: Write) -> Option<String> {
    let doc1 = parse_with(source, options);
    let html1 = render_with(&doc1, options);
    let written1 = write(&doc1, source, options);
    let doc2 = parse_with(&written1, options);
    let html2 = render_with(&doc2, options);
    if html1 != html2 {
        return Some(format!(
            "[html]\nsource:\n{source}\nwritten:\n{written1}\nhtml1:\n{html1}\nhtml2:\n{html2}"
        ));
    }
    let written2 = write(&doc2, &written1, options);
    if written2 != written1 {
        return Some(format!(
            "[idempotence]\nsource:\n{source}\nwritten1:\n{written1}\nwritten2:\n{written2}"
        ));
    }
    None
}

/// Runs every spec file under the option sets `sets` picks for it and
/// fails with every failing example listed.
fn check(sets: impl Fn(&'static str) -> Vec<Vec<&'static str>>) {
    let mut failures = Vec::new();
    let mut total = 0;
    for (name, own, spec) in SPECS {
        let examples = parse_spec(spec).expect("spec parses");
        for set in sets(own) {
            let options = options(&set);
            for example in &examples {
                total += 1;
                if let Some(why) =
                    round_trip(&example.markdown, &options, to_common_mark_unverified)
                {
                    failures.push(format!("{name} #{} with {set:?}\n{why}", example.number));
                }
            }
        }
    }
    if !failures.is_empty() {
        for failure in &failures {
            eprintln!("{failure}\n---");
        }
        panic!("{} of {total} round trips fail", failures.len());
    }
}

#[test]
fn every_spec_round_trips_with_its_own_extension() {
    check(|own| {
        if own.is_empty() {
            vec![]
        } else {
            vec![vec![own]]
        }
    });
}

#[test]
fn every_spec_round_trips_with_every_builtin() {
    check(|_| vec![vec!["all"]]);
}

#[test]
fn every_spec_round_trips_with_the_gfm_set() {
    check(|_| vec![vec!["gfm"]]);
}

#[test]
fn every_spec_round_trips_with_no_extension() {
    check(|_| vec![vec![]]);
}

/// Tokens the seeded fuzz test strings together: core punctuation and
/// every built-in's syntax, so the generated documents put the
/// extensions next to each other and next to the core constructs.
const TOKENS: &[&str] = &[
    "\r",
    "\r\n",
    "\u{b}",
    "a",
    "b c",
    " ",
    "  ",
    "\t",
    "\n",
    "\n\n",
    "*",
    "_",
    "**",
    "`",
    "[",
    "]",
    "(",
    ")",
    "!",
    "<",
    ">",
    "&",
    "\\",
    "#",
    "> ",
    "- ",
    "1. ",
    "```",
    "    ",
    "&amp;",
    "é",
    "~",
    "~~",
    "|",
    "| a |",
    "| a | b |",
    "\n|-|",
    "\n| --- | :-: |",
    "\n|:-|",
    "- [ ] ",
    "- [x] ",
    "[ ]",
    "[x]",
    "[^1]",
    "[^a b]",
    "\n[^1]: ",
    "[^1]:",
    "$",
    "$$",
    "$x$",
    "$$y$$",
    "==",
    "==m==",
    "[[",
    "]]",
    "[[t]]",
    "[[t|l]]",
    "www.example.com",
    "a@b.co",
    "http://x.y/z",
    " www.x.org ",
    "---\n",
    "---",
    "+++",
    ": ",
    "\n: ",
    "Term\n: def",
    "~ ",
    "\"",
    "'",
    "--",
    "---",
    "...",
    ".",
    "-",
    "<del>",
    "<xmp>",
    "<!-- c -->",
    "2",
    "=",
    ":",
];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// How many documents each option set gets; `ZMARK_WRITER_FUZZ` raises
/// it for a long local run, and `ZMARK_WRITER_SEED` picks another seed.
fn iterations() -> usize {
    std::env::var("ZMARK_WRITER_FUZZ")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(3000)
}

#[test]
fn seeded_documents_round_trip_with_extensions() {
    let sets: Vec<Vec<&str>> = vec![
        vec!["all"],
        vec!["gfm"],
        vec!["footnotes"],
        vec!["description_lists"],
        vec!["math", "highlight", "wiki_links"],
        vec!["smart_typography"],
        vec!["front_matter", "tables"],
    ];
    let seed = std::env::var("ZMARK_WRITER_SEED")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0x00c0_ffee_d00d_5eed);
    let mut rng = Rng(seed);
    let mut failures = Vec::new();
    let mut cautious = Vec::new();
    for set in &sets {
        let options = options(set);
        for _ in 0..iterations() {
            let count = (rng.next() % 16) as usize + 1;
            let mut source = String::new();
            for _ in 0..count {
                source.push_str(TOKENS[(rng.next() as usize) % TOKENS.len()]);
            }
            if let Some(why) = round_trip(&source, &options, to_common_mark_with) {
                failures.push(format!("with {set:?}: {source:?}\n{why}"));
            } else if round_trip(&source, &options, to_common_mark_unverified).is_some() {
                // The checked writer needed a second pass or a copy.
                cautious.push(format!("with {set:?}: {source:?}"));
            }
        }
    }
    eprintln!(
        "{} of {} seeded documents needed a checked pass",
        cautious.len(),
        sets.len() * iterations()
    );
    if std::env::var_os("ZMARK_WRITER_SHOW").is_some() {
        for case in &cautious {
            eprintln!("{case}");
        }
    }
    if !failures.is_empty() {
        for failure in failures.iter().take(12) {
            eprintln!("{failure}\n---");
        }
        panic!("{} seeded documents fail to round-trip", failures.len());
    }
}

/// Documents the seeded runs found, each with the built-ins it failed
/// under.
#[test]
fn found_cases_round_trip() {
    let cases: &[(&[&str], &str)] = &[
        // Text the source split at an escape is written as one run.
        (&["math", "highlight", "wiki_links"], "~~\n**$$[[*"),
        (
            &["math", "highlight", "wiki_links"],
            "\"**$x$==**[x][^1]:<--> a",
        ),
        // Nested display math has no normalized form: it is copied.
        (&["all"], "~ ]])  $$y$$$$y$$$$y$$| a | b |"),
        // An email address that starts with `_` inside a mark.
        (&["all"], "---=    ==_a@b.co==m=="),
        // A carriage return ends no line of front matter.
        (
            &["front_matter", "tables"],
            "---\n...=$x$=\r---\n---\n!]---]][[",
        ),
        // The definition is outside the paragraph that is copied.
        (&[], "- a\r\r  [b]: u\r\r\u{b}\r"),
        // A bare link at the edge of emphasis.
        (&["gfm"], "_http://x.y/z_<"),
        // A bare link before a hard break.
        (&["gfm"], "- [ ] * www.x.org \n    ="),
        (&["gfm"], "_2~]_&-~ - [ ] [^a b]  \n\t<!-- c -->[^1]:"),
        // A link whose text an escape or a reference split: it has an
        // autolink form when its whole text does, as it will when the
        // text is read back as one run.
        (&["gfm"], "a [D\\@b.c](mailto:D@b.c)\n"),
        (&["gfm"], "a [%\\@b.c](mailto:%@b.c)\n"),
        (&["gfm"], "a\n[P\\:/\\{](P:/{)\n"),
        (&[], "[a\\@b.c](mailto:a@b.c) [x&#58;y](x:y)\n"),
        (
            &["gfm"],
            "[http\\://x.y](http://x.y) [www\\.x.y](http://www.x.y)\n",
        ),
    ];
    let mut failures = Vec::new();
    for (set, source) in cases {
        if let Some(why) = round_trip(source, &options(set), to_common_mark_with) {
            failures.push(format!("with {set:?}: {source:?}\n{why}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n---\n"));
}

/// A block the writer cannot write in normalized form is copied from
/// the source, and only that block: the others are still normalized.
#[test]
fn only_the_block_that_reads_differently_is_copied() {
    let source = "Title\n=====\n\n$$y$$$$y$$$$y$$\n\n* item\n";
    let options = options(&["math"]);
    let document = parse_with(source, &options);
    let written = to_common_mark_with(&document, source, &options);
    assert_eq!(written, "# Title\n\n$$y$$$$y$$$$y$$\n\n- item\n");
}

/// Every input of the fuzz seed corpus round-trips through the checked
/// writer with every built-in, the GFM set and none.
#[test]
fn fuzz_seeds_round_trip() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds");
    let mut failures = Vec::new();
    let mut total = 0;
    for target in [
        "to_html",
        "parse_document",
        "parse_with_extension",
        "round_trip",
    ] {
        let mut paths: Vec<_> = std::fs::read_dir(root.join(target))
            .expect("the seed directory exists")
            .map(|entry| entry.expect("a seed entry").path())
            .collect();
        paths.sort();
        for path in paths {
            let bytes = std::fs::read(&path).expect("the seed is read");
            let source = String::from_utf8_lossy(&bytes);
            for set in [vec!["all"], vec!["gfm"], vec![]] {
                total += 1;
                if let Some(why) = round_trip(&source, &options(&set), to_common_mark_with) {
                    failures.push(format!("{} with {set:?}\n{why}", path.display()));
                }
            }
        }
    }
    assert!(total > 1000, "only {total} seed runs");
    assert!(failures.is_empty(), "{}", failures.join("\n---\n"));
}

/// A link reference definition whose label runs over several lines is
/// written with the label on one line.
#[test]
fn a_multi_line_definition_label_is_written_on_one_line() {
    for set in [vec![], vec!["all"]] {
        let options = options(&set);
        let source = "> - [a\n  b\n]: /u\n\n[a b] and [ ^c ]\n\n[ ^c\n]: /v\n";
        assert_eq!(
            round_trip(source, &options, to_common_mark_with),
            None,
            "{set:?}"
        );
        let document = parse_with(source, &options);
        let written = to_common_mark_with(&document, source, &options);
        assert!(written.contains("[a b]: /u\n"), "{written}");
    }
}

/// A line of the source ends at a carriage return as it does at a line
/// feed, also where the writer copies lines: what it writes does not
/// depend on which one the source uses.
#[test]
fn the_sources_line_ends_do_not_show_in_what_is_written() {
    let mut sources: Vec<String> = SPECS
        .iter()
        .flat_map(|(_, _, spec)| parse_spec(spec).expect("spec parses"))
        .map(|example| example.markdown)
        .collect();
    // The definition is written once, however often the text is written
    // back: the paragraph below it, of a vertical tab, is copied.
    sources.push("- a\n\n  [b]: u\n\n\u{b}\n".to_owned());
    // A block no rule writes is copied without its quote's marks.
    sources.push("> $$y$$$$y$$$$y$$\n> b\n".to_owned());
    let mut rng = Rng(0x0d0a_0d0a_0d0a_0d0a);
    for _ in 0..3000 {
        let count = (rng.next() % 16) as usize + 1;
        sources.push(
            (0..count)
                .map(|_| TOKENS[(rng.next() as usize) % TOKENS.len()])
                .filter(|token| !token.contains('\r'))
                .collect(),
        );
    }
    let mut failures = Vec::new();
    for set in [vec![], vec!["gfm"], vec!["all"]] {
        let options = options(&set);
        for source in &sources {
            for write in [to_common_mark_with, to_common_mark_unverified] {
                let written = |source: &str| write(&parse_with(source, &options), source, &options);
                let expected = written(source);
                // Front matter is copied as it is.
                let text = source.trim_start_matches('\u{feff}');
                if set == ["all"] && text.starts_with("---\n") {
                    continue;
                }
                for line_end in ["\r", "\r\n"] {
                    let source = source.replace('\n', line_end);
                    let written = written(&source);
                    if written != expected {
                        failures.push(format!(
                            "with {set:?}: {source:?}\n  {written:?}\n  {expected:?}"
                        ));
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} differ, first:\n{}",
        failures.len(),
        failures[..failures.len().min(12)].join("\n")
    );
}

/// One pass, without a look at the output, reads back the same too
/// wherever the syntax leaves a choice that does.
#[test]
fn one_pass_picks_a_form_that_reads_back() {
    let cases: &[(&str, &str)] = &[
        // A definition between two descriptions stands apart from the
        // first one's text.
        ("T\n: b\n\n[c]: /w\n: d\n", "T\n: b\n\n[c]: /w\n: d\n"),
        // Raw HTML in a description keeps its indentation, and a term
        // that starts with a tag has a definition before it.
        ("T\n: \n   <div>\n", "T\n: \n   <div>\n"),
        ("[b]: /v\n</pre>\n: c\n", "[b]: /v\n</pre>\n: c\n"),
        // A box is read behind the first marker of its line only, and
        // before text only.
        ("+\n  - [x] a\n", "-\n  - [x] a\n"),
        ("- [ ] \n  > a\n", "- [ ] \n  > a\n"),
        ("+ +\n    +\n      - [ ] a\n", "- - +\n      - [ ] a\n"),
        // A bare address stays bare before whitespace that is kept.
        ("www.a.b &#32;c\n", "www.a.b  c\n"),
        ("www.a.b &#32;\n", "[www\\.a.b](http://www.a.b)&#32;&#32;\n"),
        (
            "www.a.b &#13;c\n",
            "[www\\.a.b](http://www.a.b)&#32;&#13;c\n",
        ),
    ];
    let all = options(&["all"]);
    for (source, expected) in cases {
        let written = to_common_mark_unverified(&parse_with(source, &all), source, &all);
        assert_eq!(&written, expected, "written from {source:?}");
        assert_eq!(round_trip(source, &all, to_common_mark_unverified), None);
    }
}
