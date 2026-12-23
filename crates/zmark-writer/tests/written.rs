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
//! checking the output writes something else, that comes next, and then,
//! if it differs, what is written from the document alone. `WRONG` marks
//! one that reads back as another document, which the forms that do not
//! check their output may write for tangled delimiters. When the writer changes on purpose, rewrite the record with
//! `ZMARK_WRITTEN_BLESS=1` and review the differences.

use std::fmt::Write as _;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{Extension, Options, TreeCtx};
use zmark_core::node::Node;
use zmark_core::parser::parse_with;
use zmark_writer::{to_common_mark, to_common_mark_unverified, to_common_mark_with};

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

/// The delimiters of the built-in spans, alone, in runs, and at the
/// edges of emphasis.
const RUN_TOKENS: &[&str] = &[
    "~", "~", "~~", "~~", "=", "=", "==", "==", "$", "$", "$$", "$$", "*", "*", "**", "**", "a",
    "a", "b", " ", "`", "\\~", "\\$", "\\=", "~~s~~", "==m==",
];

/// What a link's destination, a title, an info string, or a code span
/// can hold, as it is or through a reference or an escape.
const DETAIL_TOKENS: &[&str] = &[
    "a",
    "b",
    "é",
    " ",
    "&#32;",
    "&#9;",
    "&#10;",
    "&#13;",
    "&amp;",
    "&",
    "&amp;amp;",
    "\\\\",
    "\\<",
    "\\>",
    "\\(",
    "\\)",
    "\\\"",
    "(",
    ")",
    "'",
    "|",
    "\\`",
];

/// Where the details go: `{}` stands for a few of them.
const DETAIL_FRAMES: &[&str] = &[
    "[a](<{}>)",
    "[a]({})",
    "[a](<{}> \"{}\")",
    "![{}](<{}>)",
    "[{}]: <{}> \"{}\"\n\n[{}]",
    "```{}\nx\n```",
    "~~~{}\nx\n",
    "`{}`",
    "`` {} ``",
    "{}",
    "*{}*",
    "| {} |\n|-|",
];

/// The syntax of the conformance kit's packages, which the writer has
/// no rule for, with containers and blocks an extension claims.
const COPIED_TOKENS: &[&str] = &[
    "==",
    "==m==",
    "%d%",
    "%",
    "$x$",
    "[[t]]",
    "[[",
    "::: frame\n",
    "\n::: frame\n",
    "\n+++ callout\n",
    "\n:::\n",
    "\n:::\n",
    "\n+++\n",
    "a",
    "a",
    "b",
    " ",
    "\n",
    "\n",
    "\n\n",
    "\n  ",
    "> ",
    "\n> ",
    "- ",
    "\n- ",
    "\n* ",
    "\n+ ",
    "\n+    ",
    "1. ",
    "\n1) ",
    "\n12) ",
    "\n    ",
    "\n\n    ",
    "<pre>",
    "<?",
    "<!A",
    "<![CDATA[",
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
    ("runs", "all", &[RUN_TOKENS]),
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
    "  \nwww.a.b\t__",
    "_x@y.zz  \\\n*é**(",
    "**)**www.a.b\\\n(**&#32;**)*",
    // Definitions around a block that must follow one.
    "\n\n[a b]: </e> 't'\n</b>\n***\n[a]: /d\n--^[i]**",
    "a\n\n[^1]: n\n  \n[a]: /u-\n\n[c]: /w\n<b>",
    // Raw HTML that ends inside a list item copied from the source.
    "\n+ \n    + \n    <!-- -->\n- \n  \n\n  \n    \na",
    // A list whose first item holds indented HTML, right after a quote.
    "- > a\n  -\n     <div>\n",
    "+ *\n  +\n         <div>\n",
    "+ * +\n         <div>\n",
    // A third bullet with nothing after it on its line.
    "- - +\n       <div>\n",
    "- - +\n      - [ ] a\n",
    // The marker of a list beside one that only a copy keeps.
    "1. *******b****a*\n\n1) b\n",
    "- *******b****a*\n\n+ b\n",
    // A copy of lines that end in carriage returns.
    "a\r\n> *******b****a*\r>\r> - c\r>   d\r",
    // A raw tag alone on its line opens a block.
    "<b>\\\n/",
    // Links that angle brackets would change, and ones they would not.
    "[![ab:c](ab:c)](/u) ![[ab:c](ab:c 't')](/u)",
    "[a@b.cc](a@b.cc) ![[a@b.cc](a@b.cc)](/u)",
    "!<ab:c>",
    // Addresses that smart typography would change.
    "<a--b@c.de> [a\\--b@c.de](mailto:a--b@c.de) [a..b@c.de](mailto:a..b@c.de)",
    // Dollars inside display math.
    "$$a $$b$$ $$$a$$b$$$",
    // A backtick at one edge of a code span.
    "`` `a `` `` a` ``",
    // Raw HTML indented by a tab whose column moves.
    "-  - a\n\n     \t<div>\n",
    // A delimiter before whitespace that is written as a reference.
    "a *&#9;\nb* _&#32;\n",
    "a \\*&#10;b\\* c \\*&#32;&#10;d\\*",
    // Blank lines in front matter.
    "---\na\n  \n---\n\\\nb\n",
    // A raw tag behind a task's box, which keeps it from opening a block.
    "[a]: /u\n\n- [x] <b>\n- [ ] <!-- c -->b\n",
    "- [x] [a]: /u\n  <b>\n",
];

/// The same for the options of [`copying_options`].
const CHOSEN_COPIED: &[&str] = &[
    // What an extension's own node puts beside the text around it.
    "&[[a]]b;",
    "a*[[b]]*c &%d% &==e==",
];

/// Claims blocks the way an extension that renders core nodes itself
/// does: each list that starts with `*`, and the first item of each that
/// starts with `+` or `1)`.
struct Claims;

impl Extension for Claims {
    fn name(&self) -> &str {
        "claims"
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        let own = ctx.options.extensions().iter();
        let own = own
            .map(|extension| extension.name())
            .position(|name| name == "claims")
            .expect("this runs for it");
        let mut waiting = vec![ctx.root];
        while let Some(id) = waiting.pop() {
            let children = ctx.arena.children(id).to_vec();
            if matches!(ctx.arena.kind(id), Node::List(_)) {
                let text = &ctx.source[ctx.arena.span(children[0]).start..];
                if text.starts_with('*') {
                    ctx.arena.set_extension(id, own);
                    continue;
                }
                if text.starts_with('+')
                    || text.trim_start_matches(char::is_numeric).starts_with(')')
                {
                    ctx.arena.set_extension(children[0], own);
                }
            }
            waiting.extend(children);
        }
    }
}

/// Three of the conformance kit's packages, and an extension that
/// claims lists and items.
fn copying_options() -> Options {
    let mut options = Options::new();
    for manifest in [
        include_str!("../../../conformance/behavior/inline-spans/extension.toml"),
        include_str!("../../../conformance/behavior/block-containers/extension.toml"),
        include_str!("../../../conformance/behavior/wiki-links/extension.toml"),
    ] {
        let manifest = zmark_ext_loader::manifest::parse(manifest).expect("the manifest parses");
        options.extension(zmark_ext_loader::compile::compile(manifest));
    }
    options.extension(std::sync::Arc::new(Claims));
    options
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n
    }

    /// Fewer than `limit` of `tokens`, one after another.
    fn string(&mut self, tokens: &[&str], limit: usize) -> String {
        (0..self.below(limit))
            .map(|_| tokens[self.below(tokens.len())])
            .collect()
    }
}

fn record() -> String {
    let mut record = String::new();
    let mut add = |name: &str, case: usize, source: &str, options: &Options| {
        let document = parse_with(source, options);
        let checked = to_common_mark_with(&document, source, options);
        let unchecked = to_common_mark_unverified(&document, source, options);
        write!(record, "{name} {case} {source:?}\n  {checked:?}\n").expect("a string grows");
        let html = |text: &str| render_with(&parse_with(text, options), options);
        let read = html(source);
        // What `Claims` takes depends on the marker, which the writer
        // chooses, so those documents need not read back the same.
        let reads_back = |text: &str| name == "copied" || html(text) == read;
        assert!(reads_back(&checked), "{source:?} is written {checked:?}");
        if unchecked != checked {
            let mark = if reads_back(&unchecked) { "" } else { "WRONG " };
            writeln!(record, "  {mark}{unchecked:?}").expect("a string grows");
        }
        let alone = to_common_mark(&document);
        if alone != checked {
            // Extension nodes are lost here, so only a document without
            // any has to read back the same.
            let same = !options.extensions().is_empty() || reads_back(&alone);
            let mark = if same { "" } else { "WRONG " };
            writeln!(record, "  alone {mark}{alone:?}").expect("a string grows");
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
    let mut rng = Rng(0x6465_7461_696c);
    for case in 0..CASES {
        let mut source = String::new();
        for (index, part) in DETAIL_FRAMES[case % DETAIL_FRAMES.len()]
            .split("{}")
            .enumerate()
        {
            if index > 0 {
                source.push_str(&rng.string(DETAIL_TOKENS, 5));
            }
            source.push_str(part);
        }
        add("details", case, &source, &all);
    }
    let copying = copying_options();
    let mut rng = Rng(0x636f_7069_6564);
    for case in 0..CASES {
        let source = rng.string(COPIED_TOKENS, 13);
        add("copied", case, &source, &copying);
    }
    for (case, source) in CHOSEN.iter().enumerate() {
        add("chosen", case, source, &all);
    }
    for (case, source) in CHOSEN_COPIED.iter().enumerate() {
        add("chosen-copied", case, source, &copying);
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
