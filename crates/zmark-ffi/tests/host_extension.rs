//! The host extension surface, end to end: extensions built from
//! `HostHooks` run through a real parse and render, exactly as a
//! binding's callbacks will, and every failure path declines
//! instead of unwinding into the engine.

use std::fmt::Write as _;
use std::sync::Arc;

use zmark_core::extension::Extension;
use zmark_ffi::safe::{
    AttrValue, BracketClaim, ContinueConsume, ContinueDecision, HostError, HostExtension,
    HostHooks, KindDecl, NodeClaim, Options, OwnedDocument, SpanUnits, StartConsume, StartDecision,
    TriggerDecision,
};

fn extension(
    name: &str,
    kinds: Vec<KindDecl>,
    triggers: Vec<u8>,
    hooks: HostHooks,
) -> Arc<dyn Extension> {
    Arc::new(
        HostExtension::from_hooks(name.to_string(), kinds, triggers, hooks)
            .expect("valid extension"),
    )
}

// ---------------------------------------------------------------------------
// Blocks.
// ---------------------------------------------------------------------------

/// A fenced block: `:::note` opens, `:::` closes, the render hook
/// wraps the children. The close hook declines, so the node keeps its
/// children and the render hook owns the output.
#[test]
fn fenced_block_starts_continues_and_renders() {
    let hooks = {
        let mut built = HostHooks::default();
        built.block_start_look = Some(Box::new(|line: &str, _indented: bool, _column: u32| {
            Ok(line.starts_with(":::"))
        }));
        built.block_start = Some(Box::new(
            |line: &str, _indented: bool, _column: u32, _container: Option<&str>| {
                if line.trim_start_matches(":::").trim() == "note" {
                    Ok(Some(StartDecision {
                        consume: StartConsume::WholeLine,
                        kind: "note".to_string(),
                        attrs: vec![("class".into(), AttrValue::Str("tip".to_string()))],
                    }))
                } else {
                    Ok(None)
                }
            },
        ));
        built.block_continue = Some(Box::new(
            |line: &str, _indented: bool, _column: u32, _blank: bool| {
                if line.trim() == ":::" {
                    Ok(Some(ContinueDecision::CloseLine))
                } else {
                    Ok(Some(ContinueDecision::Keep(ContinueConsume::Rest)))
                }
            },
        ));
        built.render = Some(Box::new(
            |kind: &str, attrs: &[(String, String)], children: &str| {
                assert_eq!(kind, "note");
                assert_eq!(attrs, &[("class".to_string(), "tip".to_string())]);
                Ok(Some(format!("<aside class=\"tip\">{children}</aside>\n")))
            },
        ));
        built
    };
    let kinds = vec![KindDecl {
        kind: "note".to_string(),
        container: true,
        inline_text: false,
        attrs: vec!["class".to_string()],
    }];
    let mut options = Options::new();
    options
        .enable_host(extension("notes", kinds, vec![], hooks))
        .unwrap();
    let html = OwnedDocument::parse(":::note\nhello *world*\n:::\n", Some(&options))
        .unwrap()
        .render_html()
        .unwrap();
    assert_eq!(
        html, "<aside class=\"tip\"><p>hello <em>world</em></p>\n</aside>\n",
        "the render hook owns the block's output with its children inside"
    );
}

/// A block whose close hook returns HTML owns its whole output and
/// the children render nowhere — the raw-HTML realization.
#[test]
fn block_close_html_replaces_the_children() {
    let hooks = {
        let mut built = HostHooks::default();
        built.block_start = Some(Box::new(
            |line: &str, _indented: bool, _column: u32, _container: Option<&str>| {
                // Decline is Ok(None); only a genuine error is Err (it latches).
                Ok(line.starts_with("%%%").then(|| StartDecision {
                    consume: StartConsume::WholeLine,
                    kind: "sign".to_string(),
                    attrs: vec![],
                }))
            },
        ));
        built.block_close = Some(Box::new(|| Ok(Some("<hr class=\"sign\">\n".to_string()))));
        built.block_continue = Some(Box::new(
            |line: &str, _indented: bool, _column: u32, _blank: bool| {
                if line.starts_with("%%%") {
                    Ok(Some(ContinueDecision::CloseLine))
                } else {
                    Ok(Some(ContinueDecision::Keep(ContinueConsume::Rest)))
                }
            },
        ));
        built
    };
    let kinds = vec![KindDecl {
        kind: "sign".to_string(),
        container: true,
        inline_text: false,
        attrs: vec![],
    }];
    let mut options = Options::new();
    options
        .enable_host(extension("signs", kinds, vec![], hooks))
        .unwrap();
    let html = OwnedDocument::parse("%%%\nhidden\n%%%\n", Some(&options))
        .unwrap()
        .render_html()
        .unwrap();
    assert_eq!(
        html, "<hr class=\"sign\">\n",
        "the close hook's HTML is the whole output; the children render nowhere"
    );
}

/// The claim consume: the host claims the deepest plain container
/// (a list item), marks it, and the render override owns the node's
/// whole output — no built-in fallback.
#[test]
fn claim_marks_the_container_and_the_override_renders() {
    let hooks = {
        let mut built = HostHooks::default();
        built.block_start_look = Some(Box::new(|line: &str, _indented: bool, _column: u32| {
            Ok(line.starts_with("TODO: "))
        }));
        built.block_start = Some(Box::new(
            |line: &str, _indented: bool, _column: u32, _container: Option<&str>| {
                if line.starts_with("TODO: ") {
                    Ok(Some(StartDecision {
                        consume: StartConsume::Claim(6),
                        kind: String::new(),
                        attrs: vec![("data-todo".into(), AttrValue::Bool(true))],
                    }))
                } else {
                    Ok(None)
                }
            },
        ));
        built.render_override = Some(Box::new(|_node, children: &[String], out: &mut String| {
            let _ = write!(out, "<div class=\"todo\">{}</div>", children.concat());
            Ok(true)
        }));
        built
    };
    let mut options = Options::new();
    options
        .enable_host(extension("todos", vec![], vec![], hooks))
        .unwrap();
    let html = OwnedDocument::parse("- TODO: buy milk\n", Some(&options))
        .unwrap()
        .render_html()
        .unwrap();
    assert_eq!(
        html, "<ul>\n<div class=\"todo\">buy milk</div></ul>\n",
        "the claimed item renders only through the override; a tight \
         list's paragraphs render bare"
    );
}

/// An inline trigger tags the run at the cursor with a kind; a later
/// run of the same byte with the same kind closes against it, the way
/// paired delimiters pair, and the render hook renders the node with
/// its inline text children. An unclosed run stays literal text.
#[test]
fn trigger_tags_a_run_and_renders() {
    let hooks = {
        let mut built = HostHooks::default();
        built.inline_trigger = Some(Box::new(|_line: &str, _pos: u32, _line_id: u64| {
            Ok(Some(TriggerDecision::Delimiter("mark".to_string())))
        }));
        built.render = Some(Box::new(
            |kind: &str, _attrs: &[(String, String)], children: &str| {
                if kind == "mark" {
                    Ok(Some(format!("<mark>{children}</mark>")))
                } else {
                    Ok(None)
                }
            },
        ));
        built
    };
    let kinds = vec![KindDecl {
        kind: "mark".to_string(),
        container: false,
        inline_text: true,
        attrs: vec![],
    }];
    let mut options = Options::new();
    options
        .enable_host(extension("marks", kinds, vec![b'='], hooks))
        .unwrap();
    let html = OwnedDocument::parse("a ==bold== b\n", Some(&options))
        .unwrap()
        .render_html()
        .unwrap();
    assert_eq!(
        html, "<p>a <mark>bold</mark> b</p>\n",
        "the paired runs wrapped their content through the hook"
    );
    let html = OwnedDocument::parse("a ==x b\n", Some(&options))
        .unwrap()
        .render_html()
        .unwrap();
    assert_eq!(
        html, "<p>a ==x b</p>\n",
        "an unclosed run stays literal text"
    );
}

/// An inline bracket claims `[note]` (which matched no link) as a
/// note-ref node with the whole content kept as its children.
#[test]
fn bracket_claims_an_unmatched_group() {
    let hooks = {
        let mut built = HostHooks::default();
        built.inline_bracket = Some(Box::new(|content: &str| {
            if content == "note" {
                Ok(Some(BracketClaim {
                    kind: "note-ref".to_string(),
                    attrs: vec![],
                    end: u32::MAX,
                }))
            } else {
                Ok(None)
            }
        }));
        built.render = Some(Box::new(
            |kind: &str, _attrs: &[(String, String)], children: &str| {
                Ok((kind == "note-ref").then(|| format!("<a class=\"note-ref\">{children}</a>")))
            },
        ));
        built
    };
    let kinds = vec![KindDecl {
        kind: "note-ref".to_string(),
        container: false,
        inline_text: true,
        attrs: vec![],
    }];
    let mut options = Options::new();
    options
        .enable_host(extension("refs", kinds, vec![], hooks))
        .unwrap();
    let html = OwnedDocument::parse("see [note] here\n", Some(&options))
        .unwrap()
        .render_html()
        .unwrap();
    assert_eq!(
        html, "<p>see <a class=\"note-ref\">note</a> here</p>\n",
        "the unmatched bracket group rendered through the claim"
    );
}

/// Post-process rewrites text nodes; code spans and blocks are never
/// offered.
#[test]
fn post_process_rewrites_text_only() {
    let hooks = {
        let mut built = HostHooks::default();
        built.post_process = Some(Box::new(|text: &str| Ok(Some(text.replace("GMT", "UTC")))));
        built
    };
    let mut options = Options::new();
    options
        .enable_host(extension("zones", vec![], vec![], hooks))
        .unwrap();
    let html = OwnedDocument::parse(
        "Time GMT, see `GMT` code\n\n    GMT in code\n",
        Some(&options),
    )
    .unwrap()
    .render_html()
    .unwrap();
    assert_eq!(
        html, "<p>Time UTC, see <code>GMT</code> code</p>\n<pre><code>GMT in code\n</code></pre>\n",
        "text nodes are offered; code is not"
    );
}

/// Regression: a post-process hook that declines one text node (returns
/// `None`, "leave it unchanged") used to end the pass for the whole
/// document, so text nodes visited after it were never offered.
#[test]
fn post_process_goes_on_after_a_declined_text_node() {
    let hooks = {
        let mut built = HostHooks::default();
        built.post_process = Some(Box::new(|text: &str| {
            Ok(text.contains("GMT").then(|| text.replace("GMT", "UTC")))
        }));
        built
    };
    let mut options = Options::new();
    options
        .enable_host(extension("zones", vec![], vec![], hooks))
        .unwrap();
    let html = OwnedDocument::parse("At GMT.\n\nNo zone.\n\nAgain GMT.\n", Some(&options))
        .unwrap()
        .render_html()
        .unwrap();
    assert_eq!(
        html, "<p>At UTC.</p>\n<p>No zone.</p>\n<p>Again UTC.</p>\n",
        "every text node is offered, whatever the hook answered before"
    );
}

/// A callback failure latches: the extension declines for that parse,
/// the document renders plain, and the latched message surfaces
/// through `problems` exactly once (the first read drains it).
#[test]
fn hook_failure_latches_and_surfaces_once() {
    let hooks = {
        let mut built = HostHooks::default();
        built.post_process = Some(Box::new(|_text: &str| {
            Err("host callback exploded".to_string())
        }));
        built
    };
    let host =
        Arc::new(HostExtension::from_hooks("boom".to_string(), vec![], vec![], hooks).unwrap());
    let mut options = Options::new();
    options.enable_host(host.clone()).unwrap();
    let document = OwnedDocument::parse("hello GMT\n", Some(&options)).unwrap();
    let html = document.render_html().unwrap();
    assert_eq!(html, "<p>hello GMT</p>\n", "the failed hook declined");
    let problems = document.problems();
    assert_eq!(problems.len(), 1, "the latched message surfaces");
    assert_eq!(
        problems[0].message,
        "extension 'boom': host callback exploded"
    );
    assert_eq!(problems[0].start, 0, "host errors carry no span");
    assert_eq!(document.problems(), problems, "problems is a view");
    assert!(host.take_error().is_none(), "the drain took the latch");
}

/// The declared data is validated at construction, the way the loader
/// validates a tier-2 manifest.
#[test]
fn declared_data_is_validated() {
    let invalid_name =
        HostExtension::from_hooks("Bad Name".to_string(), vec![], vec![], HostHooks::default());
    assert!(matches!(invalid_name, Err(HostError::Name { .. })));

    let reserved =
        HostExtension::from_hooks("tables".to_string(), vec![], vec![], HostHooks::default());
    assert!(matches!(reserved, Err(HostError::Reserved { .. })));

    let bad_kind = HostExtension::from_hooks(
        "ok".to_string(),
        vec![KindDecl {
            kind: "Nope".to_string(),
            container: false,
            inline_text: false,
            attrs: vec![],
        }],
        vec![],
        HostHooks::default(),
    );
    assert!(matches!(bad_kind, Err(HostError::Kind { .. })));

    let bad_attr = HostExtension::from_hooks(
        "ok".to_string(),
        vec![KindDecl {
            kind: "fine".to_string(),
            container: false,
            inline_text: false,
            attrs: vec!["bad name".to_string()],
        }],
        vec![],
        HostHooks::default(),
    );
    assert!(matches!(bad_attr, Err(HostError::Attr { .. })));

    let many_triggers = HostExtension::from_hooks(
        "ok".to_string(),
        vec![],
        vec![b'a'; 33],
        HostHooks::default(),
    );
    assert!(matches!(many_triggers, Err(HostError::Triggers { .. })));
}

/// A second extension with a name already registered is rejected. A
/// built-in's name is rejected earlier, at construction — hosts may
/// never shadow a built-in.
#[test]
fn duplicate_names_are_rejected() {
    let builtin =
        HostExtension::from_hooks("tables".to_string(), vec![], vec![], HostHooks::default());
    assert!(
        matches!(builtin, Err(HostError::Reserved { .. })),
        "a host may not take a built-in's name"
    );

    let mut options = Options::new();
    options
        .enable_host(extension("dup", vec![], vec![], HostHooks::default()))
        .unwrap();
    let again = options.enable_host(extension("dup", vec![], vec![], HostHooks::default()));
    assert!(matches!(again, Err(HostError::Duplicate { .. })));
}

// ---------------------------------------------------------------------------
// The hooks for an application's own syntax and markup (decision 0061).
// ---------------------------------------------------------------------------

fn render(source: &str, options: &Options) -> String {
    OwnedDocument::parse(source, Some(options))
        .unwrap()
        .render_html()
        .unwrap()
}

/// A trigger claims `{{name}}` as one node; the render hook renders it
/// from the attribute the claim set.
#[test]
fn trigger_claims_a_whole_span_as_one_node() {
    let hooks = {
        let mut built = HostHooks::default();
        built.inline_trigger = Some(Box::new(|line: &str, pos: u32, _line_id: u64| {
            let rest = &line[pos as usize..];
            let Some(inner) = rest.strip_prefix("{{") else {
                return Ok(None);
            };
            let Some(end) = inner.find("}}") else {
                return Ok(None);
            };
            Ok(Some(TriggerDecision::Node(NodeClaim {
                kind: "variable".to_string(),
                attrs: vec![("name".into(), AttrValue::Str(inner[..end].to_string()))],
                take: u32::try_from(end + 4).unwrap(),
            })))
        }));
        built.render = Some(Box::new(
            |kind: &str, attrs: &[(String, String)], _children: &str| {
                assert_eq!(kind, "variable");
                Ok(Some(format!("<var>{}</var>", attrs[0].1)))
            },
        ));
        built
    };
    let kinds = vec![KindDecl {
        kind: "variable".to_string(),
        container: false,
        inline_text: false,
        attrs: vec!["name".to_string()],
    }];
    let mut options = Options::new();
    options
        .enable_host(extension("variables", kinds, vec![b'{'], hooks))
        .unwrap();
    assert_eq!(
        render("Hi {{user}}, {x} {{open\n", &options),
        "<p>Hi <var>user</var>, {x} {{open</p>\n"
    );
}

/// `^[` opens a bracket: the note's content, up to its `]` on a later
/// line, keeps its inline markup as the node's children.
fn note_hooks() -> HostHooks {
    let mut built = HostHooks::default();
    built.inline_trigger = Some(Box::new(|line: &str, pos: u32, _line_id: u64| {
        if line[pos as usize..].starts_with("^[") {
            Ok(Some(TriggerDecision::Bracket(NodeClaim {
                kind: "note".to_string(),
                attrs: vec![("class".into(), AttrValue::Str("inline".to_string()))],
                take: 2,
            })))
        } else {
            Ok(None)
        }
    }));
    built.render = Some(Box::new(
        |kind: &str, attrs: &[(String, String)], children: &str| {
            assert_eq!(kind, "note");
            Ok(Some(format!(
                "<aside class=\"{}\">{children}</aside>",
                attrs[0].1
            )))
        },
    ));
    built
}

fn note_kinds() -> Vec<KindDecl> {
    vec![KindDecl {
        kind: "note".to_string(),
        container: true,
        inline_text: true,
        attrs: vec!["class".to_string()],
    }]
}

#[test]
fn trigger_opens_a_bracket_across_lines() {
    let mut options = Options::new();
    options
        .enable_host(extension("notes", note_kinds(), vec![b'^'], note_hooks()))
        .unwrap();
    assert_eq!(
        render("Soft ^[line one\nline two *em* [^1]] here\n", &options),
        "<p>Soft <aside class=\"inline\">line one\nline two <em>em</em> [^1]</aside> here</p>\n"
    );
    // A marker never closed stays text.
    assert_eq!(render("a ^[b\n", &options), "<p>a ^[b</p>\n");
}

/// A bracket marker must end with `[` on the line; anything else
/// latches and leaves the text alone.
#[test]
fn trigger_bracket_markers_must_end_with_a_bracket() {
    for take in [1, 3, u32::MAX] {
        let hooks = {
            let mut built = HostHooks::default();
            built.inline_trigger = Some(Box::new(move |_line: &str, _pos: u32, _line_id: u64| {
                Ok(Some(TriggerDecision::Bracket(NodeClaim {
                    kind: "note".to_string(),
                    attrs: vec![],
                    take,
                })))
            }));
            built
        };
        let mut options = Options::new();
        options
            .enable_host(extension("notes", note_kinds(), vec![b'^'], hooks))
            .unwrap();
        let document = OwnedDocument::parse("a ^[b]\n", Some(&options)).unwrap();
        assert_eq!(
            document.render_html().unwrap(),
            "<p>a ^[b]</p>\n",
            "take {take}"
        );
        assert!(
            document
                .problems()
                .iter()
                .any(|problem| problem.message.contains("bracket marker")),
            "take {take}: {:?}",
            document.problems()
        );
    }
}

/// A trigger that declines leaves emphasis around its byte as plain
/// `CommonMark` has it (decision 0083): the closer after `^` sees `^`,
/// not the space before it.
#[test]
fn a_declined_trigger_keeps_plain_flanking() {
    let hooks = {
        let mut built = HostHooks::default();
        built.inline_trigger = Some(Box::new(|_line: &str, _pos: u32, _line_id: u64| Ok(None)));
        built
    };
    let mut options = Options::new();
    options
        .enable_host(extension("declines", vec![], vec![b'^', b'$'], hooks))
        .unwrap();
    for (source, expected) in [
        ("_a ^_ b\n", "<p><em>a ^</em> b</p>\n"),
        ("*a $* b\n", "<p><em>a $</em> b</p>\n"),
        ("a _b ^_ c\n", "<p>a <em>b ^</em> c</p>\n"),
    ] {
        assert_eq!(render(source, &options), expected, "{source:?}");
    }
}

/// A trigger claim for an undeclared kind latches like any other
/// undeclared kind.
#[test]
fn trigger_claims_need_a_declared_kind() {
    let hooks = {
        let mut built = HostHooks::default();
        built.inline_trigger = Some(Box::new(|_line: &str, _pos: u32, _line_id: u64| {
            Ok(Some(TriggerDecision::Node(NodeClaim {
                kind: "stranger".to_string(),
                attrs: vec![],
                take: 1,
            })))
        }));
        built
    };
    let mut options = Options::new();
    options
        .enable_host(extension("claims", vec![], vec![b'~'], hooks))
        .unwrap();
    let document = OwnedDocument::parse("a ~ b\n", Some(&options)).unwrap();
    assert_eq!(document.render_html().unwrap(), "<p>a ~ b</p>\n");
    assert!(
        document
            .problems()
            .iter()
            .any(|problem| problem.message.contains("undeclared kind `stranger`")),
        "{:?}",
        document.problems()
    );
}

/// `render_kind` sees a core node's data as attributes and its
/// children as kind and HTML pairs, renders the links it wants and
/// declines the rest.
#[test]
fn render_kind_renders_some_core_nodes_and_declines_others() {
    let hooks = {
        let mut built = HostHooks::default();
        built.render_kinds = vec!["link".to_string(), "paragraph".to_string()];
        built.render_kind = Some(Box::new(
            |node: &zmark_ffi::safe::CoreNode<'_>,
             _span: (usize, usize),
             children: &[(String, String)]| {
                let attr = |name: &str| {
                    node.attrs
                        .iter()
                        .find(|(key, _)| key == name)
                        .map(|(_, value)| value.clone())
                };
                match node.kind {
                    "link" => {
                        let Some(AttrValue::Str(url)) = attr("destination") else {
                            return Ok(None);
                        };
                        let Some(page) = url.strip_suffix(".md") else {
                            return Ok(None);
                        };
                        let text: String = children.iter().map(|(_, html)| html.as_str()).collect();
                        Ok(Some(format!("<a href=\"/p/{page}\">{text}</a>")))
                    }
                    "paragraph" => {
                        if children.len() == 1
                            && children[0].0 == "text"
                            && children[0].1.starts_with('/')
                        {
                            Ok(Some(format!(
                                "<div data-embed=\"{}\"></div>\n",
                                children[0].1
                            )))
                        } else {
                            Ok(None)
                        }
                    }
                    _ => Ok(None),
                }
            },
        ));
        built
    };
    let mut options = Options::new();
    options
        .enable_host(extension("site", vec![], vec![], hooks))
        .unwrap();
    assert_eq!(
        render(
            "[a](x.md) [b](https://example.com)\n\n/Folder/Doc\n",
            &options
        ),
        "<p><a href=\"/p/x\">a</a> <a href=\"https://example.com\">b</a></p>\n\
         <div data-embed=\"/Folder/Doc\"></div>\n"
    );
}

/// `begin_render` runs before a render and `document_suffix` after
/// it, so a host can collect what it renders and place it at the end.
#[test]
fn begin_render_and_document_suffix_bracket_every_render() {
    let notes = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let (reset, collect, finish) = (Arc::clone(&notes), Arc::clone(&notes), Arc::clone(&notes));
    let hooks = {
        let mut built = HostHooks::default();
        built.render_kinds = vec!["code_span".to_string()];
        built.render_kind = Some(Box::new(
            move |node: &zmark_ffi::safe::CoreNode<'_>,
                  _span: (usize, usize),
                  _children: &[(String, String)]| {
                let Some((_, AttrValue::Str(literal))) =
                    node.attrs.iter().find(|(key, _)| key == "literal")
                else {
                    return Ok(None);
                };
                let mut notes = collect.lock().unwrap();
                notes.push(literal.clone());
                Ok(Some(format!("<sup>{}</sup>", notes.len())))
            },
        ));
        built.begin_render = Some(Box::new(move || {
            reset.lock().unwrap().clear();
            Ok(())
        }));
        built.document_suffix = Some(Box::new(move || {
            let notes = finish.lock().unwrap();
            if notes.is_empty() {
                return Ok(None);
            }
            let mut out = String::from("<ol>\n");
            for note in notes.iter() {
                let _ = writeln!(out, "<li>{note}</li>");
            }
            out.push_str("</ol>\n");
            Ok(Some(out))
        }));
        built
    };
    let mut options = Options::new();
    options
        .enable_host(extension("endnotes", vec![], vec![], hooks))
        .unwrap();
    let expected = "<p>a<sup>1</sup> b<sup>2</sup></p>\n<ol>\n<li>x</li>\n<li>y</li>\n</ol>\n";
    assert_eq!(render("a`x` b`y`\n", &options), expected);
    // A second render starts afresh.
    assert_eq!(render("a`x` b`y`\n", &options), expected);
    assert_eq!(render("plain\n", &options), "<p>plain</p>\n");
}

/// The span `render_kind` gets counts the host's own units, however
/// far into a source with wide characters the node sits.
#[test]
fn render_kind_spans_count_the_hosts_units() {
    let line = "é 😀 `x` a\n\n";
    let source = line.repeat(40) + "`last`\n";
    for units in [SpanUnits::Bytes, SpanUnits::Utf16, SpanUnits::Chars] {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        let hooks = {
            let mut built = HostHooks::default();
            built.span_units = units;
            built.render_kinds = vec!["code_span".to_string()];
            built.render_kind = Some(Box::new(
                move |node: &zmark_ffi::safe::CoreNode<'_>,
                      span: (usize, usize),
                      _children: &[(String, String)]| {
                    record
                        .lock()
                        .unwrap()
                        .push(((node.span.start, node.span.end), span));
                    Ok(None)
                },
            ));
            built
        };
        let mut options = Options::new();
        options
            .enable_host(extension("spans", vec![], vec![], hooks))
            .unwrap();
        render(&source, &options);
        let in_units = |bytes: usize| -> usize {
            let before = &source[..bytes];
            match units {
                SpanUnits::Utf16 => before.encode_utf16().count(),
                SpanUnits::Chars => before.chars().count(),
                _ => bytes,
            }
        };
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 41, "{units:?}");
        for &((start, end), span) in seen.iter() {
            assert!(source[start..end].starts_with('`'), "{units:?}");
            assert_eq!(span, (in_units(start), in_units(end)), "{units:?}");
        }
    }
}

/// Slots a render hook leaves are filled once the render is over, so
/// a hook can write what only the whole document tells it.
#[test]
fn fill_slot_fills_what_render_hooks_leave() {
    let count = Arc::new(std::sync::Mutex::new(0usize));
    let (reset, bump, total) = (Arc::clone(&count), Arc::clone(&count), Arc::clone(&count));
    let hooks = {
        let mut built = HostHooks::default();
        built.render_kinds = vec!["code_span".to_string()];
        built.render_kind = Some(Box::new(
            move |_node: &zmark_ffi::safe::CoreNode<'_>,
                  _span: (usize, usize),
                  _children: &[(String, String)]| {
                let mut count = bump.lock().unwrap();
                *count += 1;
                Ok(Some(format!("{}/\0of\0", *count)))
            },
        ));
        built.begin_render = Some(Box::new(move || {
            *reset.lock().unwrap() = 0;
            Ok(())
        }));
        built.fill_slot = Some(Box::new(move |key: &str| {
            Ok((key == "of").then(|| total.lock().unwrap().to_string()))
        }));
        built
    };
    let mut options = Options::new();
    options
        .enable_host(extension("count", vec![], vec![], hooks))
        .unwrap();
    assert_eq!(
        render("`a` `b`\n\n`c`\n", &options),
        "<p>1/3 2/3</p>\n<p>3/3</p>\n"
    );
    assert_eq!(render("`a`\n", &options), "<p>1/1</p>\n");
}

/// A failing `fill_slot` latches like any hook: the slot renders as
/// nothing and the error surfaces as a problem.
#[test]
fn a_failing_fill_slot_latches() {
    let hooks = {
        let mut built = HostHooks::default();
        built.render_kinds = vec!["code_span".to_string()];
        built.render_kind = Some(Box::new(
            |_node: &zmark_ffi::safe::CoreNode<'_>,
             _span: (usize, usize),
             _children: &[(String, String)]| Ok(Some("[\0k\0]".to_string())),
        ));
        built.fill_slot = Some(Box::new(|_key: &str| Err("no luck".to_string())));
        built
    };
    let mut options = Options::new();
    options
        .enable_host(extension("broken", vec![], vec![], hooks))
        .unwrap();
    let document = OwnedDocument::parse("`a`\n", Some(&options)).unwrap();
    assert_eq!(document.render_html().unwrap(), "<p>[]</p>\n");
    assert!(
        document
            .problems()
            .iter()
            .any(|problem| problem.message.contains("no luck")),
        "{:?}",
        document.problems()
    );
}

/// A hook may parse and render another document from inside a render:
/// transclusion, with options of the embedded document's own.
#[test]
fn a_hook_renders_another_document() {
    let hooks = {
        let mut built = HostHooks::default();
        built.render_kinds = vec!["paragraph".to_string()];
        built.render_kind = Some(Box::new(
            |node: &zmark_ffi::safe::CoreNode<'_>,
             _span: (usize, usize),
             _children: &[(String, String)]| {
                if node.source_text() != Some("/embed") {
                    return Ok(None);
                }
                let mut inner = Options::new();
                inner.enable_builtin("strikethrough").unwrap();
                let document = OwnedDocument::parse("~~gone~~ *kept*\n", Some(&inner))
                    .map_err(|error| format!("{error:?}"))?;
                let html = document
                    .render_html()
                    .map_err(|error| format!("{error:?}"))?;
                Ok(Some(format!("<section>{html}</section>\n")))
            },
        ));
        built
    };
    let mut options = Options::new();
    options
        .enable_host(extension("embed", vec![], vec![], hooks))
        .unwrap();
    assert_eq!(
        render("~~a~~\n\n/embed\n", &options),
        "<p>~~a~~</p>\n<section><p><del>gone</del> <em>kept</em></p>\n</section>\n"
    );
}

/// A host extension can claim a front matter delimiter, which the core
/// handles exactly as the built-in front matter.
#[test]
fn a_host_extension_claims_a_front_matter_delimiter() {
    let hooks = {
        let mut built = HostHooks::default();
        built.front_matter_delimiter = Some("+++".to_string());
        built
    };
    let mut options = Options::new();
    options
        .enable_host(extension("toml-front", vec![], vec![], hooks))
        .unwrap();
    assert_eq!(render("+++\na = 1\n+++\n# T\n", &options), "<h1>T</h1>\n");
}

#[test]
fn render_kinds_and_front_matter_are_validated() {
    let validate =
        |hooks: HostHooks| HostExtension::from_hooks("ok".to_string(), vec![], vec![], hooks);
    for bad in ["Link", "document", ""] {
        let hooks = {
            let mut built = HostHooks::default();
            built.render_kinds = vec![bad.to_string()];
            built
        };
        assert!(
            matches!(validate(hooks), Err(HostError::RenderKind { .. })),
            "{bad:?}"
        );
    }
    let twice = {
        let mut built = HostHooks::default();
        built.render_kinds = vec!["link".to_string(), "link".to_string()];
        built
    };
    assert!(matches!(validate(twice), Err(HostError::RenderKind { .. })));
    for bad in ["", "- -", "a\n", "12345678901234567"] {
        let hooks = {
            let mut built = HostHooks::default();
            built.front_matter_delimiter = Some(bad.to_string());
            built
        };
        assert!(
            matches!(validate(hooks), Err(HostError::FrontMatter { .. })),
            "{bad:?}"
        );
    }
    let fine = {
        let mut built = HostHooks::default();
        built.render_kinds = vec!["footnote_reference".to_string(), "inline_html".to_string()];
        built.front_matter_delimiter = Some("---".to_string());
        built
    };
    assert!(validate(fine).is_ok());
}
