//! One `Options` with host extensions serving several documents at
//! once: every document gets its own errors, and no line id names two
//! lines (decision 0093).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use zmark_ffi::safe::{HostExtension, HostHooks, KindDecl, Options, OwnedDocument};

const ROUNDS: usize = 300;

fn enable(options: &mut Options, name: &str, triggers: &[u8], hooks: HostHooks) {
    let extension = HostExtension::from_hooks(
        name.to_owned(),
        Vec::<KindDecl>::new(),
        triggers.to_vec(),
        hooks,
    )
    .expect("valid data");
    options
        .enable_host(Arc::new(extension))
        .expect("a new name");
}

fn messages(document: &OwnedDocument) -> Vec<String> {
    let mut messages: Vec<String> = document
        .problems()
        .into_iter()
        .map(|problem| problem.message)
        .collect();
    messages.sort();
    messages
}

/// A post-process hook that fails on text naming a failure, and answers
/// everything else, and a highlighter that does the same.
fn failing_options() -> Options {
    let mut options = Options::new();
    let mut hooks = HostHooks::default();
    hooks.post_process = Some(Box::new(|text: &str| {
        if text.starts_with("fail") {
            Err(format!("refused: {text}"))
        } else {
            Ok(Some(text.replace("GMT", "UTC")))
        }
    }));
    enable(&mut options, "clock", b"", hooks);
    options.set_highlighter(Box::new(|code: &str, _language: &str| {
        if code.starts_with("fail") {
            Err(format!("cannot color {}", code.trim_end()))
        } else {
            Ok(None)
        }
    }));
    options
}

#[test]
fn documents_on_several_threads_each_report_their_own_errors() {
    let options = failing_options();
    std::thread::scope(|scope| {
        for tag in ["alice", "bob"] {
            let options = &options;
            scope.spawn(move || {
                let source = format!("fail {tag}\n\n```x\nfail {tag}\n```\n\n```x\nfine\n```\n");
                for _ in 0..ROUNDS {
                    let document = OwnedDocument::parse(&source, Some(options)).unwrap();
                    assert_eq!(
                        messages(&document),
                        [format!("extension 'clock': refused: fail {tag}")]
                    );
                    document.render_html().unwrap();
                    assert_eq!(
                        messages(&document),
                        [
                            format!("extension 'clock': refused: fail {tag}"),
                            format!("highlighter: cannot color fail {tag}"),
                        ]
                    );
                }
            });
            scope.spawn(move || {
                for _ in 0..ROUNDS {
                    let document =
                        OwnedDocument::parse("At GMT.\n\n```x\nfine\n```\n", Some(options))
                            .unwrap();
                    let html = document.render_html().unwrap();
                    assert!(html.starts_with("<p>At UTC.</p>\n"), "{html}");
                    assert_eq!(messages(&document), Vec::<String>::new());
                }
            });
        }
    });
}

/// The lines every trigger call saw, by the id it came with.
type Lines = Arc<Mutex<HashMap<u64, String>>>;

/// An `@` hook that records its line under its id, and fails when
/// another line had it.
fn recording(lines: &Lines) -> HostHooks {
    let lines = Arc::clone(lines);
    let mut hooks = HostHooks::default();
    hooks.inline_trigger = Some(Box::new(move |line: &str, _pos: u32, id: u64| {
        let mut lines = lines.lock().unwrap();
        let known = lines.entry(id).or_insert_with(|| line.to_owned());
        if known == line {
            Ok(None)
        } else {
            Err(format!("line {id} is both {known:?} and {line:?}"))
        }
    }));
    hooks
}

#[test]
fn a_line_id_names_one_line_whatever_parses_meanwhile() {
    let lines = Lines::default();
    let mut options = Options::new();
    enable(&mut options, "mention", b"@", recording(&lines));
    std::thread::scope(|scope| {
        for tag in ["alice", "bob", "carol"] {
            let options = &options;
            scope.spawn(move || {
                let source = format!("{tag} @a @b @c @d\n\nsecond {tag} @a @b @c @d\n");
                for _ in 0..ROUNDS {
                    let document = OwnedDocument::parse(&source, Some(options)).unwrap();
                    assert_eq!(messages(&document), Vec::<String>::new());
                }
            });
        }
    });
}

/// The same line gets the same id at each of its triggers, and the same
/// text in another parse a new one.
#[test]
fn a_line_keeps_its_id_and_the_next_parse_gets_new_ones() {
    let ids = Arc::new(Mutex::new(Vec::new()));
    let mut hooks = HostHooks::default();
    let seen = Arc::clone(&ids);
    hooks.inline_trigger = Some(Box::new(move |_line: &str, _pos: u32, id: u64| {
        seen.lock().unwrap().push(id);
        Ok(None)
    }));
    let mut options = Options::new();
    enable(&mut options, "mention", b"@", hooks);
    for _ in 0..2 {
        OwnedDocument::parse("one @a @b\ntwo @c @d\n", Some(&options)).unwrap();
    }
    assert_eq!(*ids.lock().unwrap(), [1, 1, 2, 2, 3, 3, 4, 4]);
}
