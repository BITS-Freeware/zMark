//! What an inline trigger sees and what it can scan, against answers
//! worked out from the paragraph's text alone: every short text over a
//! small alphabet, every trigger in it.

use std::sync::{Arc, Mutex};

use zmark_core::extension::{Extension, InlineTriggerCtx, Options};
use zmark_core::node::Node;
use zmark_core::parser::parse_with;

/// Calls `check` with every string of up to `longest` characters of
/// `alphabet`.
fn for_each_string(alphabet: &str, longest: u32, mut check: impl FnMut(&str)) {
    let letters: Vec<char> = alphabet.chars().collect();
    for length in 0..=longest {
        for mut number in 0..letters.len().pow(length) {
            let mut text = String::new();
            for _ in 0..length {
                text.push(letters[number % letters.len()]);
                number /= letters.len();
            }
            check(&text);
        }
    }
}

/// An extension that hands every trigger to a closure.
struct Hook<F> {
    triggers: &'static [u8],
    hook: F,
}

impl<F: Fn(&mut InlineTriggerCtx<'_, '_, '_, '_>) + Send + Sync> Extension for Hook<F> {
    fn name(&self) -> &str {
        "hook"
    }

    fn inline_triggers(&self) -> &[u8] {
        self.triggers
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        (self.hook)(ctx);
    }
}

fn with_hook(
    triggers: &'static [u8],
    hook: impl Fn(&mut InlineTriggerCtx<'_, '_, '_, '_>) + Send + Sync + 'static,
) -> Options {
    let mut options = Options::new();
    options.extension(Arc::new(Hook { triggers, hook }));
    options
}

/// What a hook wrote down, to be read after the parse.
type Log<T> = Arc<Mutex<Vec<T>>>;

/// What one trigger sees of its line.
#[derive(Debug, PartialEq)]
struct Seen {
    line: String,
    column: usize,
    prefix: String,
    rest: String,
    preceding: Option<u8>,
}

#[test]
fn a_trigger_sees_its_own_line() {
    let seen: Log<(Seen, u64)> = Arc::default();
    let log = seen.clone();
    let options = with_hook(b"~", move |ctx| {
        let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap();
        let line = ctx.line();
        let view = Seen {
            line: line.text.to_owned(),
            column: line.column,
            prefix: text(ctx.line_prefix()),
            rest: text(ctx.rest_of_line()),
            preceding: ctx.preceding(),
        };
        log.lock().unwrap().push((view, line.serial));
    });
    for_each_string("~a\né", 6, |tail| {
        // Each line starts with a letter, so the text is one paragraph
        // whose lines are the source's.
        let body = format!("x{}", tail.replace('\n', "\nx"));
        let source = format!("~first\n\n{body}");
        seen.lock().unwrap().clear();
        let _ = parse_with(&source, &options);
        let seen = std::mem::take(&mut *seen.lock().unwrap());

        let mut expected = Vec::new();
        for (number, line) in std::iter::once("~first")
            .chain(body.split('\n'))
            .enumerate()
        {
            for (column, _) in line.match_indices('~') {
                let view = Seen {
                    line: line.to_owned(),
                    column,
                    prefix: line[..column].to_owned(),
                    rest: line[column..].to_owned(),
                    preceding: match (column, number) {
                        (0, 0 | 1) => None,
                        (0, _) => Some(b'\n'),
                        _ => Some(line.as_bytes()[column - 1]),
                    },
                };
                expected.push((view, number));
            }
        }
        assert_eq!(seen.len(), expected.len(), "the source is {source:?}");
        for ((one, serial), (view, number)) in seen.iter().zip(&expected) {
            assert_eq!(one, view, "the source is {source:?}");
            // A serial names a line: equal for two triggers when, and
            // only when, they are on the same one.
            for ((_, other), (_, line)) in seen.iter().zip(&expected) {
                assert_eq!(serial == other, number == line, "the source is {source:?}");
            }
        }
    });
}

/// The literal span that opens at `at` in `text` with a run of `open`
/// bytes: where its content ends, and where the closing run does.
fn literal_span(
    text: &str,
    at: usize,
    open: usize,
    escapes: bool,
    space_guard: bool,
) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let byte = bytes[at];
    let content = at + open;
    if open == 0 || open > 32 || content > bytes.len() {
        return None;
    }
    if bytes[at..content].iter().any(|&b| b != byte) {
        return None;
    }
    let mut from = content;
    while from < bytes.len() {
        if escapes && bytes[from] == b'\\' {
            from += 2;
        } else if bytes[from] != byte {
            from += 1;
        } else {
            let run = bytes[from..].iter().take_while(|&&b| b == byte).count();
            let after_space = bytes[from - 1].is_ascii_whitespace();
            if run == open && from > content && !(space_guard && after_space) {
                return Some((from, from + run));
            }
            from += run;
        }
    }
    None
}

#[test]
fn a_literal_span_is_the_one_the_rules_give() {
    let wrong: Log<String> = Arc::default();
    let log = wrong.clone();
    let options = with_hook(b"~+", move |ctx| {
        // The paragraph is one line, so the line is its whole text.
        let line = ctx.line();
        // Every way to ask, one after another: a scan that failed is
        // remembered, and must be for that way of asking alone.
        for open in [1, 2, 3, 4, 0] {
            for flags in 0..4 {
                let (escapes, space_guard) = (flags & 1 != 0, flags & 2 != 0);
                let found = ctx.literal_span(open, escapes, space_guard);
                let expected = literal_span(line.text, line.column, open, escapes, space_guard);
                let found = found.map(|span| (span.content, span.len));
                let expected = expected.map(|(content, end)| {
                    let start = line.column;
                    (&line.text[start + open..content], end - start)
                });
                if found != expected {
                    log.lock().unwrap().push(format!(
                        "{:?} at {}: open {open}, escapes {escapes}, guard {space_guard}: \
                         {found:?}, not {expected:?}",
                        line.text, line.column
                    ));
                }
            }
        }
    });
    for_each_string("~+a \\", 6, |tail| {
        let _ = parse_with(&format!("x{tail}x"), &options);
        assert_eq!(*wrong.lock().unwrap(), Vec::<String>::new());
    });
}

#[test]
fn a_literal_span_opens_with_at_most_32_bytes() {
    let found: Log<(usize, Option<usize>)> = Arc::default();
    let log = found.clone();
    let options = with_hook(b"~", move |ctx| {
        // The first trigger alone: the run starts there.
        if ctx.preceding() == Some(b'x') {
            for open in [31, 32, 33, usize::MAX] {
                let span = ctx.literal_span(open, false, false);
                log.lock().unwrap().push((open, span.map(|span| span.len)));
            }
        }
    });
    let run = "~".repeat(32);
    let _ = parse_with(&format!("x{run}a{run}"), &options);
    assert_eq!(
        *found.lock().unwrap(),
        [(31, None), (32, Some(65)), (33, None), (usize::MAX, None)]
    );
}

#[test]
fn a_bracket_opens_only_over_text_that_ends_with_one() {
    // The marker is `~`, the bytes after it, and a `[`; whether the
    // bracket opened is known from the text alone.
    let answers: Log<(String, usize, bool)> = Arc::default();
    for take in 0..6 {
        let log = answers.clone();
        let options = with_hook(b"~", move |ctx| {
            let rest = String::from_utf8(ctx.rest_of_line().to_vec()).unwrap();
            let opened = ctx.open_bracket(take, "note", Vec::new());
            log.lock().unwrap().push((rest, take, opened));
        });
        for_each_string("~[a", 4, |tail| {
            let _ = parse_with(&format!("x~{tail}"), &options);
        });
    }
    let answers = answers.lock().unwrap();
    assert!(
        answers
            .iter()
            .any(|(rest, take, opened)| *opened && rest.len() == *take)
    );
    for (rest, take, opened) in answers.iter() {
        let marker = rest.as_bytes().get(..*take);
        let expected = marker.is_some_and(|marker| marker.ends_with(b"["));
        assert_eq!(*opened, expected, "{rest:?}, {take} bytes");
    }
}

#[test]
fn a_run_of_one_covers_its_byte() {
    let options = with_hook(b"~", |ctx| {
        let run = ctx.scan_one();
        assert_eq!(run.length, 1);
        ctx.push_quote(&run, "<", ">", "'");
    });
    let source = "ab ~cd~ e";
    let doc = parse_with(source, &options);
    let paragraph = doc.arena.children(doc.root)[0];
    let mut quotes = Vec::new();
    for &child in doc.arena.children(paragraph) {
        if let Node::Text(text) = doc.arena.kind(child) {
            if text != "ab " && text != "cd" && text != " e" {
                let span = doc.arena.span(child);
                quotes.push((text.to_string(), span.start, span.end));
            }
        }
    }
    assert_eq!(quotes, [("<".to_owned(), 3, 4), (">".to_owned(), 6, 7)]);
}

#[test]
fn a_link_that_rewinds_into_a_character_covers_all_of_it() {
    // `&nGt;` stands for two characters of three bytes, more than the
    // reference's own five, so six bytes taken back end inside the `é`.
    let options = with_hook(b"~", |ctx| ctx.emit_link(6, 1, "/u".to_owned()));
    let source = "aé&nGt;~";
    let doc = parse_with(source, &options);
    let paragraph = doc.arena.children(doc.root)[0];
    let link = *doc.arena.children(paragraph).last().unwrap();
    assert!(matches!(doc.arena.kind(link), Node::Link(_)));
    let text = doc.arena.children(link)[0];
    let Node::Text(text) = doc.arena.kind(text) else {
        panic!("the link holds text");
    };
    assert_eq!(text, "é&nGt;~");
}

/// The views are of the cursor's line also after the hook took bytes,
/// up to and with the end of the line it is on.
#[test]
fn the_views_follow_what_the_hook_takes() {
    let seen: Log<(usize, String, usize, String)> = Arc::default();
    let log = seen.clone();
    let options = with_hook(b"~", move |ctx| {
        let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap();
        for _ in 0..2 {
            let line = ctx.line();
            log.lock().unwrap().push((
                ctx.position(),
                line.text.to_owned(),
                line.column,
                text(ctx.rest_of_line()),
            ));
            ctx.emit_text(ctx.rest_of_line().len(), String::new());
        }
    });
    let _ = parse_with("ab~cd\nef", &options);
    let line = || "ab~cd".to_owned();
    assert_eq!(
        *seen.lock().unwrap(),
        [
            (2, line(), 2, "~cd".to_owned()),
            (5, line(), 5, String::new())
        ]
    );
}

/// A run scanned where the trigger is already taken is empty, and leaves
/// the text around it as it is.
#[test]
fn an_empty_run_joins_no_text() {
    let options = with_hook(b"~", |ctx| {
        ctx.emit_text(1, "~".to_owned());
        let run = ctx.scan_run();
        assert_eq!((run.length, run.can_open, run.can_close), (0, false, false));
        ctx.push_delim(&run, "run");
    });
    let document = parse_with("a~b", &options);
    let paragraph = document.arena.children(document.root)[0];
    let texts: Vec<(&str, usize, usize)> = document
        .arena
        .children(paragraph)
        .iter()
        .map(|&id| match document.arena.kind(id) {
            Node::Text(text) => {
                let span = document.arena.span(id);
                (text.as_ref(), span.start, span.end)
            }
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(texts, [("a~", 0, 2), ("", 2, 2), ("b", 2, 3)]);
}
