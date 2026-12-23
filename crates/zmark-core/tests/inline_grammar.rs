//! Raw HTML, autolinks, inline links and link reference definitions
//! against the specification's own grammar. The grammar is written here a second time, as patterns that
//! read like the specification's definitions and try every way to
//! match, and every short string over a small alphabet goes through
//! both. The engine's scanners are hand-written loops, where a bound
//! off by one shows on one string in thousands.

use std::collections::BTreeSet;

use zmark_core::Document;
use zmark_core::basic_html::render;
use zmark_core::node::Node;
use zmark_core::parser::{decode_label, parse_document};

/// A pattern over bytes.
enum Pattern {
    /// One byte the test accepts.
    Byte(fn(u8) -> bool),
    /// These bytes exactly.
    Text(&'static str),
    /// One pattern after another.
    Seq(Vec<Pattern>),
    /// Any one of the patterns.
    Any(Vec<Pattern>),
    /// Between so many and so many of the pattern, one after another.
    Times(Box<Pattern>, usize, usize),
    /// Anything up to and including the first of these bytes.
    Through(&'static str),
}

use Pattern::{Any, Byte, Seq, Text, Through, Times};

fn optional(pattern: Pattern) -> Pattern {
    Times(Box::new(pattern), 0, 1)
}

fn many(pattern: Pattern) -> Pattern {
    Times(Box::new(pattern), 0, usize::MAX)
}

fn some(pattern: Pattern) -> Pattern {
    Times(Box::new(pattern), 1, usize::MAX)
}

impl Pattern {
    /// Every place a match that starts at `at` can end.
    fn ends(&self, text: &[u8], at: usize) -> BTreeSet<usize> {
        match self {
            Byte(accepts) => text
                .get(at)
                .filter(|&&byte| accepts(byte))
                .map(|_| at + 1)
                .into_iter()
                .collect(),
            Text(expected) => text[at..]
                .starts_with(expected.as_bytes())
                .then_some(at + expected.len())
                .into_iter()
                .collect(),
            Seq(parts) => {
                let mut ends = BTreeSet::from([at]);
                for part in parts {
                    ends = ends.iter().flat_map(|&end| part.ends(text, end)).collect();
                }
                ends
            }
            Any(patterns) => patterns
                .iter()
                .flat_map(|pattern| pattern.ends(text, at))
                .collect(),
            Times(pattern, least, most) => {
                let mut all = BTreeSet::new();
                let mut ends = BTreeSet::from([at]);
                let mut count = 0;
                loop {
                    if count >= *least {
                        // Once a step adds no new end, none will.
                        let before = all.len();
                        all.extend(&ends);
                        if all.len() == before {
                            break;
                        }
                    }
                    if ends.is_empty() || count == *most {
                        break;
                    }
                    ends = ends
                        .iter()
                        .flat_map(|&end| pattern.ends(text, end))
                        .collect();
                    count += 1;
                }
                all
            }
            Through(closer) => (at..text.len())
                .find(|&end| text[end..].starts_with(closer.as_bytes()))
                .map(|end| end + closer.len())
                .into_iter()
                .collect(),
        }
    }

    /// Where a match that starts at `at` ends. Only the short comments
    /// `<!-->` and `<!--->` leave a choice, and they win it.
    fn end(&self, text: &[u8], at: usize) -> Option<usize> {
        self.ends(text, at).into_iter().next()
    }
}

fn space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\x0B' | b'\x0C' | b'\r')
}

/// "Raw HTML": an open tag, a closing tag, a comment, a processing
/// instruction, a declaration or a CDATA section.
fn raw_html() -> Pattern {
    let tag_name = || {
        Seq(vec![
            Byte(|b| b.is_ascii_alphabetic()),
            many(Byte(|b| b.is_ascii_alphanumeric() || b == b'-')),
        ])
    };
    let attribute = Seq(vec![
        some(Byte(space)),
        Byte(|b| b.is_ascii_alphabetic() || matches!(b, b'_' | b':')),
        many(Byte(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-')
        })),
        optional(Seq(vec![
            many(Byte(space)),
            Text("="),
            many(Byte(space)),
            Any(vec![
                some(Byte(|b| {
                    !space(b) && !matches!(b, b'"' | b'\'' | b'=' | b'<' | b'>' | b'`')
                })),
                Seq(vec![Text("'"), Through("'")]),
                Seq(vec![Text("\""), Through("\"")]),
            ]),
        ])),
    ]);
    Any(vec![
        Seq(vec![
            Text("<"),
            tag_name(),
            many(attribute),
            many(Byte(space)),
            optional(Text("/")),
            Text(">"),
        ]),
        Seq(vec![Text("</"), tag_name(), many(Byte(space)), Text(">")]),
        Text("<!-->"),
        Text("<!--->"),
        Seq(vec![Text("<!--"), Through("-->")]),
        Seq(vec![Text("<?"), Through("?>")]),
        Seq(vec![
            Text("<!"),
            Byte(|b| b.is_ascii_alphabetic()),
            Through(">"),
        ]),
        Seq(vec![Text("<![CDATA["), Through("]]>")]),
    ])
}

/// "Autolinks": the address, without the angle brackets.
fn uri_autolink() -> Pattern {
    Seq(vec![
        Text("<"),
        Byte(|b| b.is_ascii_alphabetic()),
        Times(
            Box::new(Byte(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-')
            })),
            1,
            31,
        ),
        Text(":"),
        many(Byte(|b| b > b' ' && !matches!(b, b'<' | b'>'))),
        Text(">"),
    ])
}

fn email_autolink() -> Pattern {
    let alphanumeric = || Byte(|b| b.is_ascii_alphanumeric());
    let label = || {
        Seq(vec![
            alphanumeric(),
            optional(Seq(vec![
                Times(
                    Box::new(Byte(|b| b.is_ascii_alphanumeric() || b == b'-')),
                    0,
                    61,
                ),
                alphanumeric(),
            ])),
        ])
    };
    Seq(vec![
        Text("<"),
        some(Byte(|b| {
            b.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(&b)
        })),
        Text("@"),
        label(),
        many(Seq(vec![Text("."), label()])),
        Text(">"),
    ])
}

/// The paragraph the specification makes of `text`, which must hold
/// nothing special but raw HTML and autolinks.
struct Expected {
    raw: Pattern,
    uri: Pattern,
    email: Pattern,
}

impl Expected {
    fn new() -> Self {
        Self {
            raw: raw_html(),
            uri: uri_autolink(),
            email: email_autolink(),
        }
    }

    fn html(&self, text: &str) -> String {
        let bytes = text.as_bytes();
        let mut out = String::from("<p>");
        let mut at = 0;
        while at < bytes.len() {
            if let Some(end) = self.raw.end(bytes, at) {
                out.push_str(&text[at..end]);
                at = end;
                continue;
            }
            let (end, scheme) = match self.uri.end(bytes, at) {
                Some(end) => (Some(end), ""),
                None => (self.email.end(bytes, at), "mailto:"),
            };
            if let Some(end) = end {
                let address = &text[at + 1..end - 1];
                out.push_str(&format!("<a href=\"{scheme}{address}\">{address}</a>"));
                at = end;
                continue;
            }
            match bytes[at] {
                b'<' => out.push_str("&lt;"),
                b'>' => out.push_str("&gt;"),
                b'"' => out.push_str("&quot;"),
                byte => out.push(char::from(byte)),
            }
            at += 1;
        }
        out.push_str("</p>\n");
        out
    }

    /// Checks `prefix`, then every string of up to `longest` bytes of
    /// `alphabet`, in the middle of a line.
    fn check_all(&self, prefix: &str, alphabet: &str, longest: usize) {
        for_each_string(alphabet, longest, |tail| {
            self.check(&format!("x{prefix}{tail}y"));
        });
    }

    fn check(&self, text: &str) {
        assert_eq!(
            render(&parse_document(text)),
            self.html(text),
            "the input is {text:?}"
        );
    }
}

/// Calls `check` with every string of up to `longest` bytes of
/// `alphabet`.
fn for_each_string(alphabet: &str, longest: usize, mut check: impl FnMut(&str)) {
    let letters = alphabet.as_bytes();
    let mut digits: Vec<usize> = Vec::new();
    let mut text = String::new();
    loop {
        text.clear();
        text.extend(digits.iter().map(|&digit| char::from(letters[digit])));
        check(&text);
        // Counts up; a carry out of the last place adds a place.
        let mut place = 0;
        loop {
            if place == digits.len() {
                digits.push(0);
                break;
            }
            digits[place] += 1;
            if digits[place] < letters.len() {
                break;
            }
            digits[place] = 0;
            place += 1;
        }
        if digits.len() > longest {
            return;
        }
    }
}

#[test]
fn comments_follow_the_grammar() {
    let expected = Expected::new();
    expected.check_all("<!--", "->a<!", 6);
    expected.check_all("<!-- a -", "->", 5);
    expected.check_all("<!-- a - <!--", "->a", 5);
}

#[test]
fn processing_instructions_declarations_and_cdata_follow_the_grammar() {
    let expected = Expected::new();
    expected.check_all("<?", "?>a<", 6);
    expected.check_all("<!", "A>-<[", 5);
    expected.check_all("<!A> <!", "B>1", 5);
    expected.check_all("<![CDATA[", "]>[a<", 5);
    expected.check_all("<![CDATA[ ]] <![CDATA[", "]>a", 5);
    // An opener that is no CDATA section leaves the next one alone.
    expected.check_all("<![CDAT[x]]> <![CDATA[", "]>", 4);
}

#[test]
fn tags_follow_the_grammar() {
    let expected = Expected::new();
    expected.check_all("<", "a1/-> ", 5);
    expected.check_all("<a", " b=/>'", 6);
    expected.check_all("<a b=", " c'\"=>", 5);
    // One `_` alone is no emphasis.
    expected.check_all("<a _", ":.-1=>", 4);
    expected.check_all("<a b", ":.-1=>", 4);
    expected.check_all("<a ", ":.-1b>", 4);
}

#[test]
fn uri_autolinks_follow_the_grammar() {
    let expected = Expected::new();
    expected.check_all("<", "a1:>+.-", 5);
    expected.check_all("<ab:", " <>:c", 5);
    for length in 1..36 {
        let scheme = "s".repeat(length);
        expected.check(&format!("x<{scheme}:/>y"));
        expected.check(&format!("x<{scheme}+:>y"));
    }
}

#[test]
fn email_autolinks_follow_the_grammar() {
    let expected = Expected::new();
    expected.check_all("<", "a@>.-", 6);
    expected.check_all("<a@", "b1-.>", 6);
    for length in 58..68 {
        let label = "d".repeat(length);
        for ending in ["", "-", "--", "-d", ".d", "-.d", "--.d"] {
            expected.check(&format!("x<a@{label}{ending}>y"));
            expected.check(&format!("x<a@c.{label}{ending}>y"));
        }
    }
}

/// A link's destination and title, with their backslash escapes
/// resolved.
type Target = (String, Option<String>);

/// The character references the tests use, and what they stand for.
const REFERENCES: [(&str, char); 2] = [("&amp;", '&'), ("&#92;", '\\')];

/// `text` in the units the specification reads it in: a backslash and
/// the ASCII punctuation it escapes, a character reference, or one byte.
fn units(text: &str) -> Vec<&str> {
    let mut units = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let bytes = rest.as_bytes();
        let reference = REFERENCES.iter().find(|(name, _)| rest.starts_with(name));
        let len = if bytes[0] == b'\\' && bytes.get(1).is_some_and(u8::is_ascii_punctuation) {
            2
        } else {
            reference.map_or(1, |(name, _)| name.len())
        };
        let (unit, after) = rest.split_at(len);
        units.push(unit);
        rest = after;
    }
    units
}

/// What `units` say: each escape is its character, and each reference
/// the character it stands for.
fn unescaped(units: &[&str]) -> String {
    let meaning = |unit: &&str| match REFERENCES.iter().find(|(name, _)| name == unit) {
        Some((_, character)) => *character,
        None => unit.chars().last().expect("a unit holds a character"),
    };
    units.iter().map(meaning).collect()
}

/// Every link destination `units` can start with, and the unit after it.
fn destinations(units: &[&str]) -> Vec<(String, usize)> {
    let mut found = Vec::new();
    if units.first() == Some(&"<") {
        let end = units[1..]
            .iter()
            .position(|unit| matches!(*unit, "<" | ">" | "\n"));
        if let Some(end) = end.map(|end| end + 1).filter(|&end| units[end] == ">") {
            found.push((unescaped(&units[1..end]), end + 1));
        }
        return found;
    }
    let mut depth = 0;
    for (at, unit) in units.iter().enumerate() {
        match *unit {
            " " | "\n" => break,
            "(" => depth += 1,
            ")" if depth == 0 => break,
            ")" => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            found.push((unescaped(&units[..=at]), at + 1));
        }
    }
    found
}

/// The link title `units` start with, and the unit after it.
fn title(units: &[&str]) -> Option<(String, usize)> {
    let closer = match *units.first()? {
        "(" => ")",
        quote @ ("\"" | "'") => quote,
        _ => return None,
    };
    let end = 1 + units[1..]
        .iter()
        .position(|unit| *unit == closer || (closer == ")" && *unit == "("))?;
    (units[end] == closer).then(|| (unescaped(&units[1..end]), end + 1))
}

/// The one way `units` hold an optional destination and an optional
/// title up to `closer`, `None` for the end of the text.
fn target(units: &[&str], closer: Option<&str>) -> Option<Target> {
    let spaces = |at: usize| units[at..].iter().take_while(|unit| **unit == " ").count();
    let closes = |at: usize| units.get(at + spaces(at)).copied() == closer;
    let start = spaces(0);
    if closer.is_some() && closes(0) {
        return Some((String::new(), None));
    }
    let mut found = Vec::new();
    for (destination, end) in destinations(&units[start..]) {
        let after = start + end;
        if closes(after) {
            found.push((destination.clone(), None));
        }
        let gap = spaces(after);
        if gap > 0 {
            if let Some((title, end)) = title(&units[after + gap..]) {
                if closes(after + gap + end) {
                    found.push((destination, Some(title)));
                }
            }
        }
    }
    assert!(found.len() <= 1, "two ways to read {units:?}: {found:?}");
    found.pop()
}

/// The target of the link the last block starts with, `None` when it
/// starts with something else.
fn first_link(doc: &Document<'_>) -> Option<Target> {
    let block = *doc.arena.children(doc.root).last()?;
    let first = *doc.arena.children(block).first()?;
    let Node::Link(link) = doc.arena.kind(first) else {
        return None;
    };
    let title = link.title.clone().map(|title| title.into_owned());
    Some((link.url.clone().into_owned(), title))
}

/// What a target starts with, the characters that follow it in every
/// order (`&` for `&amp;` and `#` for `&#92;`), and how many of them.
const TARGETS: [(&str, &str, usize); 9] = [
    ("", "a <>()\\", 6),
    ("", "a \"'()", 6),
    ("<", "a <>\\)", 5),
    ("a \"", "a \"\\)", 6),
    ("a '", "a '\")", 5),
    ("a (", "a ()\\", 6),
    ("", "a&#\\*)", 5),
    ("<", "&#\\*>)", 5),
    ("a \"", "&#\\*\")", 5),
];

/// Calls `check` with every target of [`TARGETS`].
fn for_each_target(mut check: impl FnMut(&str)) {
    for (prefix, alphabet, longest) in TARGETS {
        for_each_string(alphabet, longest, |tail| {
            let tail = tail.replace('#', "&#92;").replace('&', "&amp;");
            check(&format!("{prefix}{}", tail.replace("&amp;#92;", "&#92;")));
        });
    }
}

#[test]
fn inline_links_follow_the_grammar() {
    for_each_target(|tail| {
        let text = format!("[t]({tail}");
        assert_eq!(
            first_link(&parse_document(&text)),
            target(&units(tail), Some(")")),
            "the input is {text:?}"
        );
    });
}

#[test]
fn definitions_follow_the_grammar() {
    for_each_target(|tail| {
        let text = format!("[t]:{tail}\n\n[t]");
        assert_eq!(
            first_link(&parse_document(&text)),
            target(&units(tail), None),
            "the input is {text:?}"
        );
    });
}

#[test]
fn labels_follow_the_grammar() {
    for_each_string("a[]\\ ", 6, |label| {
        let bracketed = format!("{label}]");
        let units = units(&bracketed);
        let end = units.iter().position(|unit| matches!(*unit, "[" | "]"));
        let holds_text = units[..units.len() - 1].iter().any(|unit| *unit != " ");
        let valid = end == Some(units.len() - 1) && units.last() == Some(&"]") && holds_text;
        let text = format!("[{label}]: /u\n\n[{label}]");
        assert_eq!(
            first_link(&parse_document(&text)).is_some(),
            valid,
            "the input is {text:?}"
        );
    });
}

#[test]
fn a_label_holds_at_most_a_thousand_bytes() {
    for (length, valid) in [(999, true), (1000, true), (1001, false)] {
        for label in ["a".repeat(length), "a".repeat(length - 2) + "\\*"] {
            // As a definition's label, and as a reference's.
            let text = format!("[{label}]: /u\n\n[{label}]");
            assert_eq!(first_link(&parse_document(&text)).is_some(), valid);
            let text = format!("[{label}]: /u\n\n[t][{label}]");
            assert_eq!(first_link(&parse_document(&text)).is_some(), valid);
        }
    }
}

#[test]
fn labels_decode_like_destinations() {
    for_each_string("ab&#\\*;", 5, |text| {
        let text = text.replace('#', "&#92;").replace('b', "&amp;");
        assert_eq!(decode_label(&text), unescaped(&units(&text)));
    });
    assert_eq!(decode_label("\\\u{e9}&\u{e9}\\"), "\\\u{e9}&\u{e9}\\");
}
