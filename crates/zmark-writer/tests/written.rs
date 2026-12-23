//! What the writer writes, pinned. That a written document reads back
//! as the same document is checked elsewhere; this suite checks the
//! writer's other promise, that it writes normalized Markdown and no
//! more caution than the text needs. An escape too many, a marker
//! changed without a reason, or a block that falls back to a copy of
//! its source still reads back right, so only the text shows it.
//!
//! The cases are strung together from tokens of every kind the writer
//! treats specially, by a fixed generator, with and without the built-in
//! extensions. `tests/written.golden` holds each
//! case's source and what is written for it; where one pass without
//! checking the output writes something else, that comes third. When
//! the writer changes on purpose, rewrite the record with
//! `ZMARK_WRITTEN_BLESS=1` and review the differences.

use std::fmt::Write as _;
use zmark_core::extension::Options;
use zmark_core::parser::parse_with;
use zmark_writer::{to_common_mark_unverified, to_common_mark_with};

/// Cases per set.
const CASES: usize = 600;

/// Tokens of every kind CommonMark has.
const TOKENS: &[&str] = &[
    "a",
    "b",
    "b c",
    " ",
    " ",
    "\n",
    "\n",
    "\n\n",
    "\n\n",
    "*",
    "*",
    "**",
    "_",
    "__",
    "`",
    "``",
    "[",
    "]",
    "![",
    "](/u)",
    "](<a b> \"t\")",
    "<",
    ">",
    "&",
    "&amp;",
    "&#42;",
    "\\",
    "\\*",
    "#",
    "é",
    "\t",
    "  \n",
    "\\\n",
    "\r\n",
    "> ",
    "\n> ",
    "- ",
    "\n- ",
    "\n+ ",
    "\n  - ",
    "1. ",
    "\n1) ",
    "\n2. ",
    "\n    ",
    "\n  ",
    "# ",
    "\n## ",
    "\n---\n",
    "\n***\n",
    "\n===\n",
    "```\n",
    "\n```x\n",
    "~~~\n",
    "[a]: /d\n",
    "\n\n[a b]: </e> 't'\n",
    "[a]",
    "[x][a]",
    "<b>",
    "</b>",
    "\n<div>\n",
    "</div>\n",
    "<!-- c -->",
    "<pre>",
    "2",
    ".",
    ")",
    "-",
    "+",
    "=",
    "!",
];

/// More tokens for the built-in extensions.
const EXTENSION_TOKENS: &[&str] = &[
    "~",
    "~~",
    "~~s~~",
    "|",
    " | ",
    "\n| a | b |\n| - | :-: |\n| c | d |\n",
    "\n|-|\n",
    "- [ ] ",
    "- [x] ",
    "[x]",
    "[^1]",
    "\n\n[^1]: n\n",
    "^[i]",
    "$",
    "$x$",
    "$$y$$",
    "==",
    "==m==",
    "[[",
    "[[t]]",
    "[[t|l]]",
    "www.a.b",
    "https://a.b/c",
    "x@y.zz",
    "<https://a.b>",
    "<x@y.zz>",
    "mailto:x@y.zz",
    ":",
    "\n: d\n",
    "\n~ e\n",
    "\"",
    "'",
    "--",
    "...",
    "<xmp>",
    "www.",
    "@",
];

/// Emphasis inside, beside, and against emphasis.
const EMPHASIS_TOKENS: &[&str] = &[
    "*", "*", "*", "**", "**", "***", "_", "_", "__", "a", "a", "b", " ", ".", "\n",
];

/// Lists that touch and nest, with definitions and rules among them.
const LIST_TOKENS: &[&str] = &[
    "- ",
    "- ",
    "- ",
    "+ ",
    "* ",
    "1. ",
    "1) ",
    "\n",
    "\n",
    "\n- ",
    "\n+ ",
    "\n  ",
    "\n    ",
    "\n\n",
    "\n\n  ",
    "a",
    "a",
    "***",
    "> ",
    "[a]: /u",
    "[b]: /v\n",
    "<!-- -->",
    "\n\n- ",
    "\n\n  - ",
];

/// Bare addresses against the text around them.
const LINK_TOKENS: &[&str] = &[
    "www.a.b",
    "www.a.b",
    "https://a.b/c",
    "https://a.b/c",
    "x@y.zz",
    "x@y.zz",
    "<https://a.b>",
    "<x@y.zz>",
    " ",
    " ",
    " ",
    "a",
    "(",
    ")",
    "*",
    "**",
    "_",
    "~~",
    ".",
    "&",
    "\n",
    "\\\n",
    "  \n",
    "<b>",
    "![",
    "[",
    "](/u)",
    "\\",
    "/",
    "`c`",
    "é",
    "&#32;",
    "|",
    "# ",
];

/// Description lists and tables, with definitions among them.
const BLOCK_TOKENS: &[&str] = &[
    "T",
    "a",
    "\n",
    "\n",
    "\n\n",
    "\n: a",
    "\n: b",
    "\n~ c",
    "\n\n: d",
    "[a]: /u",
    "\n[b]: /v",
    "\n\n[c]: /w\n",
    "\n: ",
    "\n  ",
    "> ",
    "- ",
    "\n| a | b |\n|:-|-:|\n| c | d |",
    "\n|:-:|\n",
    "| e |",
    "\n[^1]: n",
    "[^1]",
];

/// Each set's name, extensions, and tokens.
const SETS: &[(&str, &str, &[&[&str]])] = &[
    ("core", "", &[TOKENS]),
    ("gfm", "gfm", &[TOKENS, EXTENSION_TOKENS]),
    ("all", "all", &[TOKENS, EXTENSION_TOKENS]),
    ("emphasis", "", &[EMPHASIS_TOKENS]),
    ("lists", "", &[LIST_TOKENS]),
    ("links", "gfm", &[LINK_TOKENS]),
    ("blocks", "all", &[BLOCK_TOKENS]),
];

/// Sources picked by hand, under every built-in extension: each shows a
/// choice the generated ones miss.
const CHOSEN: &[&str] = &[
    // Which emphasis takes the underscore.
    " ***__  a*a**a",
    "*a***a**b_*",
    "b**ab***a_b*a",
    "**_***.*____",
    // The marker of a list beside one that is copied from the source.
    "- a\n  <b>\n\n* b\n\n\n  c\n",
    "1. a\n   <b>\n\n1) b\n\n\n   c\n",
    // A rule on a list item's marker line.
    "> - ***",
    "- - \n\n  - ***",
    // A table whose first line shares a list item's marker line.
    "- | a | b |\n  |:-|-:|\n  | c | d |\n",
    // Definitions before a description with no term.
    "[a]: /u\n\n# b\n\n[c]: /v\n: d\n",
    "> # a\n>\n> [b]: /u\n> [c]: /v\n> : d\n",
    "a\n: b\n\n[c]: /u\n\n: d\n",
    // Addresses that are links of another kind.
    "[a@b.cc](mailto:a@b.cc \"t\") ![a@b.cc](mailto:a@b.cc)",
    "[www.a.b](http://www.a.b) [https://a.b](https://a.b)",
    "www.a.b \nhttps://a.b/c  \na@b.cc\n",
    "[x\\\nhttps://a.b/c \ta](/u) ~~www.a.b ~~ a\n",
];

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n
    }
}

fn record() -> String {
    let mut record = String::new();
    let mut add = |name: &str, case: usize, source: &str, options: &Options| {
        let document = parse_with(source, options);
        let checked = to_common_mark_with(&document, source, options);
        let unchecked = to_common_mark_unverified(&document, source, options);
        write!(record, "{name} {case} {source:?}\n  {checked:?}\n").expect("a string grows");
        if unchecked != checked {
            writeln!(record, "  {unchecked:?}").expect("a string grows");
        }
    };
    for (seed, (name, extensions, tokens)) in (1..).zip(SETS) {
        let mut options = Options::new();
        if !extensions.is_empty() {
            for extension in zmark_ext::by_name(extensions).expect("a built-in name") {
                options.extension(extension);
            }
        }
        let tokens = tokens.concat();
        let mut rng = Rng(0x7772_6974_7465_6e00 + seed);
        for case in 0..CASES {
            let count = 1 + rng.below(12);
            let source: String = (0..count)
                .map(|_| tokens[rng.below(tokens.len())])
                .collect();
            add(name, case, &source, &options);
        }
    }
    let mut all = Options::new();
    for extension in zmark_ext::by_name("all").expect("a built-in name") {
        all.extension(extension);
    }
    for (case, source) in CHOSEN.iter().enumerate() {
        add("chosen", case, source, &all);
    }
    record
}

#[test]
fn what_is_written_matches_the_record() {
    let record = record();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/written.golden");
    if std::env::var_os("ZMARK_WRITTEN_BLESS").is_some() {
        std::fs::write(path, &record).expect("write the record");
        return;
    }
    let expected = std::fs::read_to_string(path)
        .expect("read tests/written.golden (write it with ZMARK_WRITTEN_BLESS=1)")
        .replace("\r\n", "\n");
    // One entry per case: its first line is not indented.
    let entries = |text: &str| -> Vec<String> {
        let mut entries: Vec<String> = Vec::new();
        for line in text.lines() {
            match entries.last_mut() {
                Some(entry) if line.starts_with(' ') => {
                    entry.push('\n');
                    entry.push_str(line);
                }
                _ => entries.push(line.to_owned()),
            }
        }
        entries
    };
    let (now, recorded) = (entries(&record), entries(&expected));
    assert_eq!(now.len(), recorded.len(), "the number of cases changed");
    let differences: Vec<String> = now
        .iter()
        .zip(&recorded)
        .filter(|(now, recorded)| now != recorded)
        .map(|(now, recorded)| format!("recorded {recorded}\nnow      {now}"))
        .collect();
    assert!(
        differences.is_empty(),
        "{} cases are written differently:\n{}",
        differences.len(),
        differences[..differences.len().min(20)].join("\n")
    );
}
