//! The reparse windows, pinned. Every update must equal a full parse
//! (the differential corpus and the property battery check that); this
//! suite checks the other half of the crate's promise, that an update
//! reparses no more than it has to. A guard that falls back to a full
//! parse, or a window that grows by a block, still produces the right
//! document, so only the changed-span report shows it.
//!
//! The cases are generated deterministically: documents built from
//! blocks of every kind (with LF and CRLF endings), each edited
//! once at a random place, under plain CommonMark, GFM and every
//! built-in extension (footnotes' document pass included). Each case's
//! changed spans are recorded in `tests/windows.golden`, whose first
//! line is a hash of every case's inputs, so a change to the generator
//! shows up as such. When the planner changes on purpose, review the
//! differences and rewrite the record with `ZMARK_WINDOWS_BLESS=1`:
//! a window may narrow, and it must never widen without a reason.
//! `ZMARK_WINDOWS_SHOW="core 12"` prints that case's sources.

use std::fmt::Write as _;

use zmark_core::debug::print as dump_tree;
use zmark_core::extension::Options;
use zmark_core::parser::parse_with;
use zmark_core::span::Span;
use zmark_incremental::Editor;

/// Cases per option set.
const CASES: usize = 700;

/// The generator's seed, fixed so the record stays valid.
const SEED: u64 = 0x5749_4e44_4f57; // "WINDOW"

/// Deterministic xorshift64* generator.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Blocks of every kind the planner treats differently, as lines.
const BLOCKS: &[&[&str]] = &[
    &["alpha beta", "gamma *delta*"],
    &["one line"],
    &["# Heading"],
    &["## Second"],
    &["Setext", "==="],
    &["Under", "---"],
    &["***"],
    &["- item", "- item two"],
    &["- item", "  - nested"],
    &["1. first", "2. second"],
    &["> quote", "lazy line"],
    &["> > deeper"],
    &["    indented code", "    more"],
    &["```", "fenced", "```"],
    &["~~~ rust", "let x;", "~~~"],
    &["```", "unclosed"],
    &["<div>", "html", "</div>"],
    &["<!-- note", "-->"],
    &["<pre>", "x", "</pre>"],
    &["[ref]: /url \"title\""],
    &["[ref] and [other]"],
    &["| a | b |", "|---|:-:|", "| c | d |"],
    &["- [ ] task", "- [x] done"],
    &["[^n]: footnote"],
    &["text[^n]"],
    &["Term", ": definition"],
    &["$$", "x + y", "$$"],
    &["+++", "title = \"t\"", "+++"],
    &["  indented para"],
    &[" > spaced quote"],
    &["   # spaced heading"],
    &["\t\ttabbed code"],
];

/// Text an edit inserts.
const INSERTS: &[&str] = &[
    "x", " ", "\n", "\n\n", "*", "`", "> ", "- ", "# ", "```\n", "<div>\n", "|", "\r\n", "[ref]",
    "word ",
];

fn document(rng: &mut Rng) -> String {
    let crlf = rng.below(5) == 0;
    let ending = if crlf { "\r\n" } else { "\n" };
    let blocks = 3 + rng.below(12);
    let mut out = String::new();
    // Sometimes a byte order mark, or blank lines, before the first
    // block.
    match rng.below(10) {
        0 => out.push('\u{feff}'),
        1 => out.push_str(ending),
        2 => {
            out.push_str(" \t");
            out.push_str(ending);
        }
        _ => {}
    }
    for index in 0..blocks {
        if index > 0 {
            // Mostly a blank line between blocks; sometimes none, or a
            // line of spaces, or two.
            match rng.below(8) {
                0 => {}
                1 => {
                    out.push_str(if rng.below(2) == 0 { "  " } else { "\t" });
                    out.push_str(ending);
                }
                2 => {
                    out.push_str(ending);
                    out.push_str(ending);
                }
                _ => out.push_str(ending),
            }
        }
        for line in BLOCKS[rng.below(BLOCKS.len())] {
            out.push_str(line);
            out.push_str(ending);
        }
    }
    if rng.below(6) == 0 {
        out.truncate(out.len() - ending.len());
    }
    out
}

/// One edit at a random place: a deletion, an insertion, or both.
fn edit(rng: &mut Rng, old: &str) -> String {
    let mut at = rng.below(old.len() + 1);
    while !old.is_char_boundary(at) {
        at -= 1;
    }
    let mut delete = match rng.below(3) {
        0 => 0,
        _ => rng.below(12).min(old.len() - at),
    };
    while !old.is_char_boundary(at + delete) {
        delete += 1;
    }
    let insert = match rng.below(3) {
        0 => "",
        _ => INSERTS[rng.below(INSERTS.len())],
    };
    format!("{}{}{}", &old[..at], insert, &old[at + delete..])
}

fn options(name: &str) -> Options {
    let mut options = Options::new();
    if name != "core" {
        for extension in zmark_ext::by_name(name).expect("a built-in name") {
            options.extension(extension);
        }
    }
    options
}

/// FNV-1a over the inputs, so the record notices a generator change.
fn hash(state: &mut u64, bytes: &[u8]) {
    for &byte in bytes {
        *state ^= u64::from(byte);
        *state = state.wrapping_mul(0x0100_0000_01b3);
    }
    *state ^= 0xff;
    *state = state.wrapping_mul(0x0100_0000_01b3);
}

fn spans_text(spans: &[Span], new: &str) -> String {
    if spans.len() == 1 && spans[0].start == 0 && spans[0].end == new.len() && !new.is_empty() {
        return "whole".to_owned();
    }
    if spans.is_empty() {
        return "none".to_owned();
    }
    spans
        .iter()
        .map(|span| format!("{}-{}", span.start, span.end))
        .collect::<Vec<_>>()
        .join(",")
}

#[test]
fn reparse_windows_match_the_record() {
    let mut record = String::new();
    let mut inputs = 0xcbf2_9ce4_8422_2325u64;
    let mut wholes = 0usize;
    for name in ["core", "gfm", "all"] {
        let options = options(name);
        let editor = Editor::new(options.clone());
        let mut rng = Rng(SEED ^ name.len() as u64);
        for case in 0..CASES {
            let old = document(&mut rng);
            let new = edit(&mut rng, &old);
            hash(&mut inputs, old.as_bytes());
            hash(&mut inputs, new.as_bytes());
            let previous = parse_with(&old, &options);
            let (document, spans) = editor.update(&previous, &old, &new);
            let full = parse_with(&new, &options);
            assert_eq!(
                dump_tree(&document.arena, document.root),
                dump_tree(&full.arena, full.root),
                "{name} case {case}: the update differs from a full parse\n\
                 old: {old:?}\nnew: {new:?}"
            );
            // The in-place update reparses the same window and reports
            // the same spans.
            let (owned, owned_spans) = editor.update_owned(parse_with(&old, &options), &old, &new);
            assert_eq!(
                dump_tree(&owned.arena, owned.root),
                dump_tree(&full.arena, full.root),
                "{name} case {case}: the in-place update differs from a full parse\n\
                 old: {old:?}\nnew: {new:?}"
            );
            assert_eq!(owned_spans, spans, "{name} case {case}: in-place spans");
            let text = spans_text(&spans, &new);
            if text == "whole" {
                wholes += 1;
            }
            if std::env::var("ZMARK_WINDOWS_SHOW")
                .is_ok_and(|show| show == format!("{name} {case}"))
            {
                eprintln!("{name} {case} {text}\nold: {old:?}\nnew: {new:?}");
            }
            writeln!(record, "{name} {case} {text}").expect("writing to a string");
        }
    }
    let record = format!("inputs {inputs:016x}\n{record}");
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/windows.golden");
    if std::env::var_os("ZMARK_WINDOWS_BLESS").is_some() {
        std::fs::write(path, &record).expect("write the record");
        eprintln!(
            "wrote {path}: {wholes} of {} cases reparse everything",
            3 * CASES
        );
        return;
    }
    let expected = std::fs::read_to_string(path)
        .expect("read tests/windows.golden (write it with ZMARK_WINDOWS_BLESS=1)")
        .replace("\r\n", "\n");
    let mut expected_lines = expected.lines();
    let mut actual_lines = record.lines();
    assert_eq!(
        actual_lines.next(),
        expected_lines.next(),
        "the generated cases changed; rewrite the record with ZMARK_WINDOWS_BLESS=1"
    );
    let differences: Vec<String> = actual_lines
        .zip(expected_lines)
        .filter(|(actual, expected)| actual != expected)
        .map(|(actual, expected)| format!("recorded {expected}, now {actual}"))
        .collect();
    assert!(
        differences.is_empty(),
        "{} reparse windows changed:\n{}",
        differences.len(),
        differences
            .iter()
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// Deleting the last block leaves an empty window at the start of its
/// line, not a full parse: the new source ends exactly where the
/// prefix does.
#[test]
fn deleting_the_last_block_reports_an_empty_window() {
    // kills: lib.rs `new_source.len() < prefix_end` with `<=`
    let old = "a\n\nb\n";
    let new = "a\n\n";
    let options = Options::new();
    let previous = parse_with(old, &options);
    let (document, spans) = Editor::new(options.clone()).update(&previous, old, new);
    let full = parse_with(new, &options);
    assert_eq!(
        dump_tree(&document.arena, document.root),
        dump_tree(&full.arena, full.root)
    );
    assert_eq!(spans, vec![Span::new(3, 3)]);
}
