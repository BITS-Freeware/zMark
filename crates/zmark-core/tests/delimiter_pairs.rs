//! How delimiter runs pair, against the rules written a second time in
//! the plainest way: no run is remembered as searched, no stretch as
//! walked. The runs are emphasis, two kinds an extension adds, and its
//! quotes, in every short text over a few small alphabets.

use std::sync::Arc;

use zmark_core::arena::{Arena, NodeId};
use zmark_core::extension::{Extension, InlineTriggerCtx, Options};
use zmark_core::node::Node;
use zmark_core::parser::parse_with;

/// Calls `check` with every sequence of up to `longest` of `pieces`.
fn for_each_text(pieces: &[&str], longest: u32, mut check: impl FnMut(&str)) {
    for length in 1..=longest {
        for mut number in 0..pieces.len().pow(length) {
            let mut text = String::new();
            for _ in 0..length {
                text.push_str(pieces[number % pieces.len()]);
                number /= pieces.len();
            }
            check(&text);
        }
    }
}

/// `~` pairs in runs of one or two, `^` and `=` byte by byte, and the
/// flanking rules look past the first two. `'` and `"` are quotes.
struct Pairs;

impl Extension for Pairs {
    fn name(&self) -> &str {
        "pairs"
    }

    fn inline_triggers(&self) -> &[u8] {
        b"~^='\""
    }

    fn inline_skip_bytes(&self) -> &[u8] {
        b"~^"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        match ctx.byte() {
            b'~' => {
                let run = ctx.scan_run();
                if run.length <= 2 {
                    ctx.push_delim(&run, "tilde");
                }
            }
            b'^' => {
                let run = ctx.scan_one();
                ctx.push_delim(&run, "caret");
            }
            b'=' => {
                let run = ctx.scan_one();
                ctx.push_delim(&run, "equals");
            }
            _ => {
                let run = ctx.scan_one();
                ctx.push_quote(&run, "<", ">", "|");
            }
        }
    }
}

/// The paragraph's tree on one line.
fn parsed(text: &str, options: &Options) -> String {
    fn walk(arena: &Arena<'_>, id: NodeId, out: &mut String) {
        let tag = match arena.kind(id) {
            Node::Text(text) => return out.push_str(text.as_ref()),
            Node::Paragraph => "p",
            Node::Emphasis => "em",
            Node::Strong => "strong",
            Node::Extension(ext) => &ext.kind,
            other => panic!("{other:?}"),
        };
        out.push_str(&format!("{{{tag} "));
        for &child in arena.children(id) {
            walk(arena, child, out);
        }
        out.push('}');
    }
    let document = parse_with(text, options);
    let mut out = String::new();
    for &block in document.arena.children(document.root) {
        walk(&document.arena, block, &mut out);
    }
    out
}

/// A piece of the paragraph while its runs pair.
enum Piece {
    /// What is settled, already on one line.
    Done(String),
    Run {
        ch: char,
        /// The run's length in the source, which the rule of three reads.
        length: usize,
        /// What is left of it.
        left: usize,
        opens: bool,
        closes: bool,
        /// What a quote stands as.
        quote: &'static str,
    },
}

impl Piece {
    fn text(&self) -> String {
        match self {
            Piece::Done(text) => text.clone(),
            Piece::Run { quote, .. } if !quote.is_empty() => (*quote).to_string(),
            Piece::Run { ch, left, .. } => ch.to_string().repeat(*left),
        }
    }

    fn settle(&mut self) {
        *self = Piece::Done(self.text());
    }
}

/// Splits `text` into its runs, with the flanking rules applied.
fn split(text: &str) -> Vec<Piece> {
    let chars: Vec<char> = text.chars().collect();
    let skipped = |c: &&char| **c == '~' || **c == '^';
    let space = |c: char| matches!(c, ' ' | '\u{a0}' | '\u{2003}');
    let punctuation = |c: char| c.is_ascii_punctuation() || "«€😀".contains(c);
    let mut pieces = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let ch = chars[at];
        let start = at;
        at += 1;
        if !"*_~^='\"".contains(ch) {
            pieces.push(Piece::Done(ch.to_string()));
            continue;
        }
        while "*_~".contains(ch) && chars.get(at) == Some(&ch) {
            at += 1;
        }
        let before = chars[..start].iter().rev().find(|c| !skipped(c));
        let after = chars[at..].iter().find(|c| !skipped(c));
        let (before, after) = (*before.unwrap_or(&' '), *after.unwrap_or(&' '));
        let left_flanking =
            !space(after) && (!punctuation(after) || space(before) || punctuation(before));
        let right_flanking =
            !space(before) && (!punctuation(before) || space(after) || punctuation(after));
        let (opens, closes) = match ch {
            '_' => (
                left_flanking && (!right_flanking || punctuation(before)),
                right_flanking && (!left_flanking || punctuation(after)),
            ),
            // A run of one byte scans as a quote does.
            '\'' | '"' | '^' | '=' => (
                left_flanking
                    && (!right_flanking || before == '(' || before == '[')
                    && before != ')'
                    && before != ']',
                right_flanking,
            ),
            _ => (left_flanking, right_flanking),
        };
        let length = at - start;
        if ch == '~' && length > 2 {
            pieces.push(Piece::Done("~".repeat(length)));
            continue;
        }
        pieces.push(Piece::Run {
            ch,
            length,
            left: length,
            opens,
            closes,
            quote: if "'\"".contains(ch) { "|" } else { "" },
        });
    }
    pieces
}

/// The opener for the run at `closer`, the nearest one that fits.
fn opener_of(pieces: &[Piece], closer: usize) -> Option<usize> {
    let Piece::Run {
        ch,
        length,
        opens: closer_opens,
        ..
    } = pieces[closer]
    else {
        return None;
    };
    (0..closer).rev().find(|&at| match pieces[at] {
        Piece::Run {
            ch: other,
            length: opener_length,
            opens,
            closes,
            ..
        } => {
            let both_ways = closer_opens || closes;
            let of_three = (length + opener_length) % 3 == 0 && length % 3 != 0;
            other == ch && opens && !(both_ways && of_three)
        }
        Piece::Done(_) => false,
    })
}

fn expected(text: &str) -> String {
    let mut pieces = split(text.trim_end_matches(' '));
    let mut at = 0;
    while at < pieces.len() {
        let Piece::Run {
            ch,
            left,
            opens,
            closes: true,
            ..
        } = pieces[at]
        else {
            at += 1;
            continue;
        };
        let found = opener_of(&pieces, at);
        if let '\'' | '"' = ch {
            if let Piece::Run { quote, .. } = &mut pieces[at] {
                *quote = ">";
            }
            if let Some(opener) = found {
                if let Piece::Run { quote, .. } = &mut pieces[opener] {
                    *quote = "<";
                }
                pieces[opener].settle();
            }
            if found.is_some() || !opens {
                pieces[at].settle();
            }
            at += 1;
            continue;
        }
        let Some(opener) = found else {
            if !opens {
                pieces[at].settle();
            }
            at += 1;
            continue;
        };
        let Piece::Run {
            left: opener_left, ..
        } = pieces[opener]
        else {
            unreachable!("an opener is a run");
        };
        let (tag, used) = match ch {
            '~' if left != opener_left => {
                // Runs of two lengths do not pair, nor does anything
                // between them.
                pieces[opener..=at].iter_mut().for_each(Piece::settle);
                at += 1;
                continue;
            }
            '~' => ("tilde", left),
            '^' => ("caret", 1),
            '=' => ("equals", 1),
            _ if left >= 2 && opener_left >= 2 => ("strong", 2),
            _ => ("em", 1),
        };
        let inside: String = pieces[opener + 1..at].iter().map(Piece::text).collect();
        for run in [opener, at] {
            if let Piece::Run { left, .. } = &mut pieces[run] {
                *left -= used;
            }
        }
        // The node goes between what is left of the two runs; one with
        // nothing left is gone.
        let node = Piece::Done(format!("{{{tag} {inside}}}"));
        pieces.splice(opener + 1..at, [node]);
        at = opener + 2;
        if left == used {
            pieces.remove(at);
        }
        if opener_left == used {
            pieces.remove(opener);
            at -= 1;
        }
    }
    let inside: String = pieces.iter().map(Piece::text).collect();
    format!("{{p {inside}}}")
}

/// Compares every text of up to `longest` of `pieces`, behind a word so
/// that it is a paragraph.
fn check(pieces: &[&str], longest: u32) {
    let mut options = Options::new();
    options.extension(Arc::new(Pairs));
    for_each_text(pieces, longest, |text| {
        // Not a link.
        if text.contains("](") {
            return;
        }
        let text = format!("x {text}");
        assert_eq!(parsed(&text, &options), expected(&text), "{text:?}");
    });
}

#[test]
fn emphasis_pairs_as_the_rules_say() {
    check(&["a", " ", "*", "_"], 8);
    check(&["a", " ", ".", "*"], 8);
}

#[test]
fn an_extensions_runs_pair_with_their_own_kind() {
    check(&["a", " ", "~", "*"], 8);
    check(&["a", " ", "~", "^", "*"], 7);
    check(&["a", ".", "~", "_"], 8);
    check(&["a", " ", "=", "*"], 8);
}

#[test]
fn quotes_pair_and_let_emphasis_cross_them() {
    check(&["a", " ", "'", "*"], 8);
    check(&["a", " ", "'", "\"", "~"], 6);
    check(&["a", " ", "'", "\"", "_"], 7);
    check(&["a", " ", "'", ".", "(", ")", "[", "]"], 5);
}

/// Characters of two, three, and four bytes: a letter, a space, and a
/// punctuation mark or symbol of each length there is one of.
#[test]
fn every_character_flanks_as_its_class_says() {
    let characters = ["é", "\u{a0}", "«", "語", "\u{2003}", "€", "\u{1d41a}", "😀"];
    for run in ["*", "_", "~", "'"] {
        for character in characters {
            check(&["a", ".", run, character], 5);
        }
        check(&[&characters[..], &[run]].concat(), 4);
    }
}

/// The flanking rules remember a long stretch they looked past, and
/// give the answer a walk over it gives.
#[test]
fn long_stretches_are_looked_past_like_short_ones() {
    let long = "^".repeat(17);
    check(&["a", " ", "*", "~", "^", &long], 5);
    let long = "~".repeat(17);
    check(&["a", ".", "*", "'", "^", &long], 5);
}
