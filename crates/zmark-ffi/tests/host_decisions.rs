//! What a host extension's answers do to a document, one answer at a
//! time, and what its declarations allow at their limits. The loader's
//! adapter has the same tests over a sandboxed component
//! (`crates/zmark-ext-loader/src/tests/adapter.rs`), since both map the
//! same vocabulary.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use zmark_core::extension::{Extension, Incremental, OptionDecl, OptionValue, SLOT_MARK};
use zmark_ffi::safe::{
    AttrValue, ContinueConsume, ContinueDecision, CoreNode, HostError, HostExtension, HostHooks,
    KindDecl, NodeClaim, Options, OwnedDocument, SpanUnits, StartConsume, StartDecision,
    TriggerDecision, incremental_from_name,
};

/// `HostHooks` with `set` applied: the struct is not exhaustive.
fn hooks(set: impl FnOnce(&mut HostHooks)) -> HostHooks {
    let mut built = HostHooks::default();
    set(&mut built);
    built
}

fn kind(name: &str) -> KindDecl {
    KindDecl {
        kind: name.to_string(),
        container: true,
        inline_text: false,
        attrs: vec!["in".to_string()],
    }
}

fn options_with(kinds: Vec<KindDecl>, triggers: &[u8], hooks: HostHooks) -> Options {
    let host = HostExtension::from_hooks("host".to_string(), kinds, triggers.to_vec(), hooks)
        .expect("a valid extension");
    let mut options = Options::new();
    options.enable_host(Arc::new(host)).expect("a free name");
    options
}

/// Renders `source`, which must leave no problem.
fn render(source: &str, options: &Options) -> String {
    let document = OwnedDocument::parse(source, Some(options)).expect("parse");
    let html = document.render_html().expect("render");
    assert_eq!(document.problems(), [], "{source:?}");
    html
}

/// Hooks that take their answers from the first byte of a line. A block
/// starts with W over the whole line, C over two columns of it, R over
/// none of it, or H as HTML once it closes. Inside one, `.` and a blank
/// line close it, E and an indented line close it and are gone, K keeps
/// the whole line, 2 keeps two columns, and anything else is content.
fn scripted() -> Options {
    let html = Arc::new(Mutex::new(false));
    let opened = Arc::clone(&html);
    let starts = |line: &str| line.starts_with(['W', 'C', 'R', 'H']);
    let built = hooks(|built| {
        built.block_start_look = Some(Box::new(move |line: &str, _, _| Ok(starts(line))));
        built.block_start = Some(Box::new(move |line: &str, _, _, inside: Option<&str>| {
            // R sees its own line again inside the block it opened.
            if !starts(line) || (line.starts_with('R') && inside == Some("box")) {
                return Ok(None);
            }
            *opened.lock().unwrap() = line.starts_with('H');
            Ok(Some(StartDecision {
                consume: match line.as_bytes()[0] {
                    b'C' => StartConsume::Columns(2),
                    b'R' => StartConsume::Rest,
                    _ => StartConsume::WholeLine,
                },
                kind: "box".to_string(),
                attrs: vec![(
                    "in".into(),
                    AttrValue::Str(inside.unwrap_or("none").to_string()),
                )],
            }))
        }));
        built.block_continue = Some(Box::new(|line: &str, indented: bool, _, blank: bool| {
            Ok(if blank || line.starts_with('.') {
                None
            } else if indented || line.starts_with('E') {
                Some(ContinueDecision::CloseLine)
            } else {
                Some(ContinueDecision::Keep(match line.as_bytes()[0] {
                    b'K' => ContinueConsume::WholeLine,
                    b'2' => ContinueConsume::Columns(2),
                    _ => ContinueConsume::Rest,
                }))
            })
        }));
        built.block_close = Some(Box::new(move || {
            let closed = std::mem::take(&mut *html.lock().unwrap());
            Ok(closed.then(|| "<hr class=\"closed\" />".to_string()))
        }));
        built.render = Some(Box::new(
            |kind: &str, attrs: &[(String, String)], children: &str| {
                let (name, value) = &attrs[0];
                Ok(Some(format!("<{kind} {name}={value}>{children}</{kind}>")))
            },
        ));
    });
    options_with(vec![kind("box")], &[], built)
}

#[test]
fn each_block_start_takes_what_it_names_of_the_line() {
    let options = scripted();
    for (source, expected) in [
        ("Wab\nin\n", "<box in=none><p>in</p>\n</box>"),
        ("Cab\nin\n", "<box in=none><p>b\nin</p>\n</box>"),
        ("Rab\nin\n", "<box in=none><p>Rab\nin</p>\n</box>"),
        ("ab\nin\n", "<p>ab\nin</p>\n"),
    ] {
        assert_eq!(render(source, &options), expected, "{source:?}");
    }
}

#[test]
fn a_block_start_is_told_what_it_would_open_in() {
    let options = scripted();
    for (source, expected) in [
        (
            "para\nW\nin\n",
            "<p>para</p>\n<box in=paragraph><p>in</p>\n</box>",
        ),
        (
            "W\nW\nin\n",
            "<box in=none><box in=box><p>in</p>\n</box></box>",
        ),
        (
            "> W\n> in\n",
            "<blockquote>\n<box in=none><p>in</p>\n</box>\n</blockquote>\n",
        ),
    ] {
        assert_eq!(render(source, &options), expected, "{source:?}");
    }
}

#[test]
fn a_lazy_line_is_the_paragraphs_unless_the_look_claims_it() {
    let options = scripted();
    assert_eq!(
        render("> para\nlazy\n", &options),
        "<blockquote>\n<p>para\nlazy</p>\n</blockquote>\n"
    );
    assert_eq!(
        render("> para\nW\nin\n", &options),
        "<blockquote>\n<p>para</p>\n</blockquote>\n<box in=none><p>in</p>\n</box>"
    );
}

#[test]
fn each_continue_decision_does_what_it_names_to_the_line() {
    let options = scripted();
    for (source, expected) in [
        (
            "W\none\nKeep\ntwo\n2 three\n",
            "<box in=none><p>one</p>\n<p>two\nthree</p>\n</box>",
        ),
        (
            "W\none\nEnd\nafter\n",
            "<box in=none><p>one</p>\n</box>\n<p>after</p>\n",
        ),
        (
            "W\n# one\n.\nafter\n",
            "<box in=none><h1>one</h1>\n</box>\n<p>.\nafter</p>\n",
        ),
        (
            "W\none\n\nafter\n",
            "<box in=none><p>one</p>\n</box>\n<p>after</p>\n",
        ),
        // A line is indented from four columns on.
        (
            "W\none\n   two\n    three\nafter\n",
            "<box in=none><p>one\ntwo</p>\n</box>\n<p>after</p>\n",
        ),
        (
            "H\none\n\nW\ntwo\n",
            "<hr class=\"closed\" />\n<box in=none><p>two</p>\n</box>",
        ),
    ] {
        assert_eq!(render(source, &options), expected, "{source:?}");
    }
}

/// A start of any width that names a kind nobody declared is a mistake
/// the document's problems report, and opens nothing.
#[test]
fn a_start_with_an_undeclared_kind_latches() {
    for consume in [
        StartConsume::WholeLine,
        StartConsume::Columns(1),
        StartConsume::Rest,
    ] {
        let named = format!("{consume:?}");
        let consume = Mutex::new(Some(consume));
        let options = options_with(
            vec![kind("box")],
            &[],
            hooks(|built| {
                built.block_start = Some(Box::new(move |_, _, _, _| {
                    Ok(consume.lock().unwrap().take().map(|consume| StartDecision {
                        consume,
                        kind: "other".to_string(),
                        attrs: vec![],
                    }))
                }));
            }),
        );
        let document = OwnedDocument::parse("text\n", Some(&options)).unwrap();
        assert_eq!(document.render_html().unwrap(), "<p>text</p>\n", "{named}");
        let problems = document.problems();
        assert_eq!(problems.len(), 1, "{named}: {problems:?}");
        assert!(
            problems[0].message.contains("undeclared kind `other`"),
            "{named}: {problems:?}"
        );
    }
}

/// A claim marks the container it names and sets its attributes, which
/// the override then sees.
#[test]
fn a_claim_sets_its_attributes_on_the_container() {
    let options = options_with(
        vec![],
        &[],
        hooks(|built| {
            built.block_start = Some(Box::new(|line: &str, _, _, _| {
                Ok(line.starts_with("? ").then(|| StartDecision {
                    consume: StartConsume::Claim(2),
                    kind: String::new(),
                    attrs: vec![
                        ("rank".into(), AttrValue::Int(3)),
                        ("open".into(), AttrValue::Bool(true)),
                    ],
                }))
            }));
            built.render_override = Some(Box::new(
                |node: &CoreNode<'_>, children: &[String], out: &mut String| {
                    write!(out, "{:?} {}", node.attrs, children.concat())
                        .map(|()| true)
                        .map_err(|error| error.to_string())
                },
            ));
        }),
    );
    assert_eq!(
        render("- ? why\n", &options),
        "<ul>\n[(\"rank\", Int(3)), (\"open\", Bool(true))] why</ul>\n"
    );
}

/// A bracket marker may end the line, and its label start on the next.
#[test]
fn a_bracket_marker_may_be_the_last_of_its_line() {
    let options = options_with(
        vec![KindDecl {
            kind: "note".to_string(),
            container: true,
            inline_text: true,
            attrs: vec![],
        }],
        b"^",
        hooks(|built| {
            built.inline_trigger = Some(Box::new(|_, _, _| {
                Ok(Some(TriggerDecision::Bracket(NodeClaim {
                    kind: "note".to_string(),
                    attrs: vec![],
                    take: 2,
                })))
            }));
            built.render = Some(Box::new(|_, _, children: &str| {
                Ok(Some(format!("<note>{children}</note>")))
            }));
        }),
    );
    assert_eq!(
        render("a ^[\nb] c\n", &options),
        "<p>a <note>\nb</note> c</p>\n"
    );
}

/// After a failure no hook runs again in that parse or that render, and
/// the next ones start afresh.
#[test]
fn a_failure_ends_the_hooks_of_its_own_parse_or_render_only() {
    let calls = Arc::new(AtomicUsize::new(0));
    let renders = Arc::new(AtomicUsize::new(0));
    let (counted, rendered) = (Arc::clone(&calls), Arc::clone(&renders));
    let options = options_with(
        vec![],
        &[],
        hooks(|built| {
            built.post_process = Some(Box::new(move |text: &str| {
                counted.fetch_add(1, Ordering::Relaxed);
                if text == "bad" {
                    return Err("no".to_string());
                }
                Ok(Some(text.to_uppercase()))
            }));
            built.render_kinds = vec!["thematic_break".to_string()];
            built.render_kind = Some(Box::new(move |_, _, _: &[(String, String)]| {
                if rendered.fetch_add(1, Ordering::Relaxed) == 0 {
                    return Err("not yet".to_string());
                }
                Ok(Some("<own />\n".to_string()))
            }));
        }),
    );
    let html = |source: &str| {
        OwnedDocument::parse(source, Some(&options))
            .unwrap()
            .render_html()
            .unwrap()
    };
    // The pass takes the last text first, and ends at the failure.
    assert_eq!(
        html("one\n\nbad\n\ntwo\n"),
        "<p>one</p>\n<p>bad</p>\n<p>TWO</p>\n"
    );
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    assert_eq!(html("one\n"), "<p>ONE</p>\n");
    // The first render fails at its first break and leaves both alone.
    let document = OwnedDocument::parse("---\n\n---\n", Some(&options)).unwrap();
    assert_eq!(document.render_html().unwrap(), "<hr />\n<hr />\n");
    assert_eq!(renders.load(Ordering::Relaxed), 1);
    assert_eq!(document.render_html().unwrap(), "<own />\n<own />\n");
}

/// The same with the engine called directly, where no host call stands
/// between the registered extension and its renders.
#[test]
fn a_render_the_engine_runs_has_an_instance_of_its_own() {
    let first = Mutex::new(true);
    let host = HostExtension::from_hooks(
        "host".to_string(),
        vec![],
        vec![],
        hooks(|built| {
            built.render_kinds = vec!["thematic_break".to_string()];
            built.render_kind = Some(Box::new(move |_, _, _: &[(String, String)]| {
                if std::mem::take(&mut *first.lock().unwrap()) {
                    return Err("not yet".to_string());
                }
                Ok(Some("<own />\n".to_string()))
            }));
        }),
    )
    .unwrap();
    let mut options = zmark_core::extension::Options::new();
    options.extension(Arc::new(host));
    let document = zmark_core::parser::parse_with("---\n", &options);
    let html = || zmark_core::basic_html::render_with(&document, &options);
    assert_eq!(html(), "<hr />\n");
    assert_eq!(html(), "<own />\n");
}

/// A render inside a render's hook that fails leaves the outer one going.
#[test]
fn a_render_inside_a_render_fails_alone() {
    static OPTIONS: OnceLock<zmark_core::extension::Options> = OnceLock::new();
    let host = HostExtension::from_hooks(
        "host".to_string(),
        vec![],
        vec![],
        hooks(|built| {
            built.render_kinds = vec!["thematic_break".to_string(), "block_quote".to_string()];
            built.render_kind = Some(Box::new(|node, _, _: &[(String, String)]| {
                if node.kind == "block_quote" {
                    return Err("no".to_string());
                }
                let options = OPTIONS.get().expect("set before the first render");
                let inner = zmark_core::parser::parse_with("> a\n", options);
                Ok(Some(zmark_core::basic_html::render_with(&inner, options)))
            }));
        }),
    )
    .unwrap();
    let mut options = zmark_core::extension::Options::new();
    options.extension(Arc::new(host));
    let options = OPTIONS.get_or_init(|| options);
    let document = zmark_core::parser::parse_with("---\n\n---\n", options);
    assert_eq!(
        zmark_core::basic_html::render_with(&document, options),
        "<blockquote>\n<p>a</p>\n</blockquote>\n".repeat(2)
    );
}

/// A panic in a hook is a failure with the panic's message.
#[test]
fn a_panicking_hook_reports_what_it_said() {
    type Panics = fn();
    for (panics, message) in [
        ((|| panic!("a fixed text")) as Panics, "a fixed text"),
        (|| panic!("text number {}", 2), "text number 2"),
        (
            || std::panic::panic_any(7_u8),
            "the engine panicked without a message",
        ),
    ] {
        let options = options_with(
            vec![],
            &[],
            hooks(|built| {
                built.post_process = Some(Box::new(move |_: &str| {
                    panics();
                    Ok(None)
                }));
            }),
        );
        let document = OwnedDocument::parse("text\n", Some(&options)).unwrap();
        assert_eq!(document.render_html().unwrap(), "<p>text</p>\n");
        assert_eq!(
            document.problems()[0].message,
            format!("extension 'host': {message}")
        );
    }
}

/// `begin_parse` hands `init` the options' defaults.
#[test]
fn a_parse_without_values_starts_with_the_defaults() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&seen);
    let host = HostExtension::from_hooks(
        "host".to_string(),
        vec![],
        vec![],
        hooks(|built| {
            built.options = vec![OptionDecl {
                name: "tone".to_string(),
                default: OptionValue::String("calm".to_string()),
            }];
            built.init = Some(Box::new(move |values: &[(String, OptionValue)]| {
                record.lock().unwrap().extend(values.to_vec());
                Ok(())
            }));
        }),
    )
    .unwrap();
    host.begin_parse();
    assert_eq!(
        *seen.lock().unwrap(),
        [("tone".to_string(), OptionValue::String("calm".to_string()))]
    );
}

/// With nobody to fill slots, a render is not searched for them: what a
/// hook writes stays as it wrote it.
#[test]
fn a_host_without_a_slot_filler_leaves_marks_alone() {
    let options = options_with(
        vec![],
        &[],
        hooks(|built| {
            built.document_suffix = Some(Box::new(|| Ok(Some(format!("{SLOT_MARK}!")))));
        }),
    );
    assert_eq!(render("a\n", &options), format!("<p>a</p>\n{SLOT_MARK}!"));
}

/// Converting every node's span costs about one reading of the source.
#[test]
fn spans_in_other_units_take_linear_time() {
    let options = options_with(
        vec![],
        &[],
        hooks(|built| {
            built.span_units = SpanUnits::Utf16;
            built.render_kinds = vec!["code_span".to_string()];
            built.render_kind = Some(Box::new(|_, _, _: &[(String, String)]| Ok(None)));
        }),
    );
    let (small, big) = ("é `x`\n".repeat(400), "é `x`\n".repeat(4_000));
    zmark_testing::assert_linear(
        "spans in UTF-16 units",
        || drop(render(&small, &options)),
        || drop(render(&big, &options)),
    );
}

fn build(triggers: &[u8], hooks: HostHooks) -> Result<HostExtension, HostError> {
    HostExtension::from_hooks("host".to_string(), vec![], triggers.to_vec(), hooks)
}

/// What `build` says of a declaration it refuses.
fn refusal(triggers: &[u8], hooks: HostHooks) -> String {
    build(triggers, hooks)
        .expect_err("the declaration is refused")
        .to_string()
}

#[test]
fn the_most_triggers_and_one_more() {
    let bytes: Vec<u8> = (b'0'..=b'9').chain(b'a'..=b'z').collect();
    assert!(build(&bytes[..32], HostHooks::default()).is_ok());
    for count in [33, 34] {
        assert_eq!(
            refusal(&bytes[..count], HostHooks::default()),
            "host extension triggers: at most 32 trigger bytes"
        );
    }
    assert_eq!(
        refusal(b"%%", HostHooks::default()),
        "host extension triggers: each trigger byte is declared once"
    );
}

/// The core reads its own trigger bytes itself.
#[test]
fn the_cores_trigger_bytes_are_refused() {
    for &byte in b"\\`&<*_[!]" {
        assert_eq!(
            refusal(&[byte], HostHooks::default()),
            "host extension triggers: the core's own trigger bytes never reach the hook"
        );
    }
}

#[test]
fn the_most_render_kinds_and_one_more() {
    let with = |count: usize| {
        hooks(|built| {
            built.render_kinds = (0..count).map(|index| format!("kind-{index}")).collect();
        })
    };
    assert!(build(&[], with(64)).is_ok());
    for count in [65, 66] {
        assert_eq!(
            refusal(&[], with(count)),
            "host extension render kind \"\": at most 64 render kinds"
        );
    }
}

#[test]
fn the_most_options_and_one_more() {
    let with = |count: usize| {
        hooks(|built| {
            built.options = (0..count)
                .map(|index| OptionDecl {
                    name: format!("option-{index}"),
                    default: OptionValue::Bool(false),
                })
                .collect();
        })
    };
    assert!(build(&[], with(32)).is_ok());
    assert_eq!(
        refusal(&[], with(33)),
        "host extension option \"\": at most 32 options"
    );
}

#[test]
fn the_longest_front_matter_delimiter_and_one_more() {
    let with =
        |length: usize| hooks(|built| built.front_matter_delimiter = Some("+".repeat(length)));
    assert!(build(&[], with(16)).is_ok());
    assert_eq!(
        refusal(&[], with(17)),
        "host extension front matter delimiter: must be 1-16 bytes"
    );
}

/// A binding names the three classes a host may declare, and no other.
#[test]
fn incremental_classes_by_name() {
    for (name, class) in [
        ("full_parse", Incremental::FullParse),
        ("block_local", Incremental::BlockLocal),
        ("block_local_pass", Incremental::BlockLocalPass),
    ] {
        assert_eq!(incremental_from_name(name), Some(class));
        let host = build(&[], hooks(|built| built.incremental = class)).unwrap();
        assert_eq!(host.incremental(), class);
    }
    assert_eq!(incremental_from_name("whole_tree"), None);
}

#[test]
fn a_host_extension_prints_what_it_declares() {
    let host = HostExtension::from_hooks(
        "host".to_string(),
        vec![kind("box")],
        vec![b'%', b'^'],
        HostHooks::default(),
    )
    .unwrap();
    assert_eq!(
        format!("{host:?}"),
        "HostExtension { name: \"host\", kinds: 1, triggers: 2, .. }"
    );
}
