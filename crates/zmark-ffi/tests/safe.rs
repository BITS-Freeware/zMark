//! The `safe` module's contract: the same behavior the C ABI pins, from
//! ordinary safe Rust — no raw pointers anywhere in this file. Whatever
//! a binding (the WebAssembly layer, a tool, a test harness) gets from
//! `zmark_ffi::safe` is pinned here.

use zmark_ffi::safe::{Options, OwnedDocument, ProblemReport, render_html};

#[test]
fn plain_parse_renders_byte_for_byte() {
    let options = Options::new();
    let document = OwnedDocument::parse("# hi\n", Some(&options)).expect("parse cannot fail");
    assert_eq!(
        document.render_html().expect("render cannot fail"),
        "<h1>hi</h1>\n"
    );
}

#[test]
fn empty_source_parses_and_renders_empty() {
    let options = Options::new();
    let document = OwnedDocument::parse("", Some(&options)).expect("parse cannot fail");
    assert_eq!(document.render_html().expect("render cannot fail"), "");
    assert_eq!(document.problems(), Vec::new());
}

#[test]
fn the_gfm_bundle_enables_strikethrough() {
    let mut options = Options::new();
    options.enable_builtin("gfm").expect("gfm is a valid name");
    let document = OwnedDocument::parse("~~gone~~\n", Some(&options)).expect("parse cannot fail");
    assert_eq!(
        document.render_html().expect("render cannot fail"),
        "<p><del>gone</del></p>\n"
    );
}

#[test]
fn an_unknown_name_is_rejected_with_the_valid_names() {
    let mut options = Options::new();
    let error = options
        .enable_builtin("nope")
        .expect_err("nope is not a name");
    assert_eq!(error.name, "nope");
    assert!(error.to_string().contains("valid names"), "{}", error);
}

#[test]
fn enabling_a_bundle_twice_registers_nothing_twice() {
    // A bundle enabled twice must not double-register its members: the
    // engine would run every hook twice.
    let mut options = Options::new();
    options.enable_builtin("gfm").expect("gfm is a valid name");
    options.enable_builtin("gfm").expect("gfm is a valid name");
    options
        .enable_builtin("strikethrough")
        .expect("strikethrough is a valid name");
    let document = OwnedDocument::parse("~~x~~\n", Some(&options)).expect("parse cannot fail");
    assert_eq!(
        document.render_html().expect("render cannot fail"),
        "<p><del>x</del></p>\n"
    );
}

#[test]
fn problems_carry_spans_inside_the_source() {
    let mut options = Options::new();
    options
        .enable_builtin("footnotes")
        .expect("footnotes is a valid name");
    let source = "text [missing][nope] end\n";
    let document = OwnedDocument::parse(source, Some(&options)).expect("parse cannot fail");
    let problems: Vec<ProblemReport> = document.problems();
    assert!(!problems.is_empty(), "the broken reference is a problem");
    for problem in &problems {
        assert!(problem.start < problem.end, "{problem:?}");
        assert!(problem.end <= source.len(), "{problem:?}");
    }
    assert!(
        problems
            .iter()
            .any(|problem| problem.message.contains("nope")),
        "a problem names the missing reference"
    );
}

#[test]
fn the_document_outlives_its_options() {
    // The registration is cloned into the document at parse time, so
    // dropping the options value afterwards changes nothing.
    let mut options = Options::new();
    options
        .enable_builtin("strikethrough")
        .expect("strikethrough is a valid name");
    let document = OwnedDocument::parse("~~x~~\n", Some(&options)).expect("parse cannot fail");
    drop(options);
    assert_eq!(
        document.render_html().expect("render cannot fail"),
        "<p><del>x</del></p>\n"
    );
}

#[test]
fn a_document_can_be_moved_after_parsing() {
    // The erased borrows point into the input's heap allocation, which
    // moving the Box does not move. This pins that: parse inside a
    // closure, move the value out, render it far from where it was
    // created.
    let document = {
        let options = Options::new();
        OwnedDocument::parse("moved\n", Some(&options)).expect("parse cannot fail")
    };
    assert_eq!(
        document.render_html().expect("render cannot fail"),
        "<p>moved</p>\n"
    );
}

#[test]
fn the_one_shot_path_needs_no_options() {
    assert_eq!(
        render_html("# one\n", None).expect("render cannot fail"),
        "<h1>one</h1>\n"
    );
}

#[test]
fn the_one_shot_path_takes_options() {
    let mut options = Options::new();
    options
        .enable_builtin("tasklist")
        .expect("tasklist is a valid name");
    assert_eq!(
        render_html("- [x] done\n", Some(&options)).expect("render cannot fail"),
        "<ul>\n<li><input type=\"checkbox\" checked=\"\" disabled=\"\" /> done</li>\n</ul>\n"
    );
}

#[test]
fn a_nul_byte_is_ordinary_content() {
    let document = OwnedDocument::parse("a\0b\n", None).expect("parse cannot fail");
    assert_eq!(
        document.render_html().expect("render cannot fail"),
        "<p>a\u{FFFD}b</p>\n"
    );
}

#[test]
fn version_matches_the_crate() {
    assert_eq!(zmark_ffi::safe::version(), env!("CARGO_PKG_VERSION"));
}

#[test]
fn highlighting_off_renders_plain_code() {
    let mut options = Options::new();
    options.enable_builtin("gfm").expect("gfm is a valid name");
    let document = OwnedDocument::parse("```rust\nlet x = 1;\n```\n", Some(&options))
        .expect("parse cannot fail");
    assert_eq!(
        document.render_html().expect("render cannot fail"),
        "<pre><code class=\"language-rust\">let x = 1;\n</code></pre>\n"
    );
}

// Without the feature the call reports through the error path instead.
#[cfg(feature = "highlight")]
#[test]
fn highlighting_on_wraps_tokens_in_class_spans() {
    let mut options = Options::new();
    // The call answers with the same options, for the next one.
    options
        .enable_highlighting()
        .enable_builtin("gfm")
        .expect("gfm is a valid name");
    assert!(options_len(&options) > 1);
    let document = OwnedDocument::parse("```rust\nlet x = 1;\n```\n", Some(&options))
        .expect("parse cannot fail");
    let html = document.render_html().expect("render cannot fail");
    assert!(
        html.contains("<span class=\"storage\">let</span>"),
        "the keyword token gets its class: {html}"
    );
    assert!(
        html.contains("<span class=\"numeric\">1</span>"),
        "the numeric token gets its class: {html}"
    );
    // The wrapper and the escaping are unchanged.
    assert!(html.starts_with("<pre><code class=\"language-rust\">"));
    assert!(html.ends_with("</code></pre>\n"));
}

#[test]
fn highlighting_on_unknown_language_stays_plain() {
    let mut options = Options::new();
    options.enable_highlighting();
    let document = OwnedDocument::parse("```notalanguage\n<a>&b\n```\n", Some(&options))
        .expect("parse cannot fail");
    assert_eq!(
        document.render_html().expect("render cannot fail"),
        "<pre><code class=\"language-notalanguage\">&lt;a&gt;&amp;b\n</code></pre>\n"
    );
}

// ---------------------------------------------------------------------------
// The raw HTML policy and the limits (decision 0054).
// ---------------------------------------------------------------------------

use zmark_ffi::safe::{InputTooLarge, ParseError, RawHtml};

#[test]
fn the_raw_html_policy_applies_by_value_and_by_name() {
    let source = "<b>x</b>\n";
    let mut options = Options::new();
    assert_eq!(options.raw_html(), RawHtml::Allow);
    assert_eq!(
        render_html(source, Some(&options)).unwrap(),
        "<p><b>x</b></p>\n"
    );
    options.set_raw_html(RawHtml::Escape);
    assert_eq!(
        render_html(source, Some(&options)).unwrap(),
        "<p>&lt;b&gt;x&lt;/b&gt;</p>\n"
    );
    options
        .set_raw_html_named("omit")
        .expect("omit is a policy");
    assert_eq!(options.raw_html(), RawHtml::Omit);
    assert_eq!(
        render_html(source, Some(&options)).unwrap(),
        "<p><!-- raw HTML omitted -->x<!-- raw HTML omitted --></p>\n"
    );
    let error = options.set_raw_html_named("strip").unwrap_err();
    assert_eq!(
        error.to_string(),
        "unknown raw HTML policy `strip`; valid policies: allow, escape, omit"
    );
    assert_eq!(
        options.raw_html(),
        RawHtml::Omit,
        "a bad name changes nothing"
    );
}

#[test]
fn the_safe_preset_omits_and_limits() {
    let options = Options::safe();
    assert_eq!(options.raw_html(), RawHtml::Omit);
    assert_eq!(options.max_nesting(), Some(100));
    assert_eq!(options.max_input_bytes(), None);
}

#[test]
fn the_nesting_limit_reaches_the_parse() {
    let mut options = Options::new();
    assert_eq!(options.max_nesting(), None);
    options.set_max_nesting(1);
    assert_eq!(
        render_html("> > x\n", Some(&options)).unwrap(),
        "<blockquote>\n<p>&gt; x</p>\n</blockquote>\n"
    );
}

#[test]
fn parse_update_and_render_refuse_input_over_the_limit() {
    let mut options = Options::new();
    options.set_max_input_bytes(4);
    assert_eq!(options.max_input_bytes(), Some(4));
    let too_large = |result: Result<String, ParseError>| match result {
        Err(ParseError::TooLarge(InputTooLarge { len, limit, .. })) => (len, limit),
        other => panic!("expected the size limit, got {other:?}"),
    };
    assert_eq!(too_large(render_html("hello", Some(&options))), (5, 4));
    let Err(error) = OwnedDocument::parse("hello", Some(&options)) else {
        panic!("the parse must refuse the source");
    };
    assert_eq!(
        error.to_string(),
        "the input is 5 bytes, over the limit of 4 bytes"
    );
    let document = OwnedDocument::parse("hey\n", Some(&options)).expect("four bytes fit");
    let Err(ParseError::TooLarge(_)) = document.update("hello") else {
        panic!("the update must refuse the new source");
    };
    let updated = document.update("hi\n").expect("three bytes fit");
    assert_eq!(
        updated.into_document().render_html().unwrap(),
        "<p>hi</p>\n"
    );
}

/// A conformance package's two files, as a binding reads them.
fn conformance_package(name: &str) -> (String, String) {
    let dir = format!(
        "{}/../../conformance/behavior/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    (
        std::fs::read_to_string(format!("{dir}/extension.toml")).unwrap(),
        std::fs::read_to_string(format!("{dir}/spec.md")).unwrap(),
    )
}

#[test]
fn a_package_from_memory_registers_once() {
    let (manifest, spec) = conformance_package("wiki-links");
    let mut options = zmark_ffi::safe::Options::new();
    options.enable_package(&manifest, &spec).unwrap();
    let html = zmark_ffi::safe::render_html("[[Page]]\n", Some(&options)).unwrap();
    assert_eq!(
        html,
        "<p><a href=\"Page\" class=\"wikilink\">Page</a></p>\n"
    );
    let error = options.enable_package(&manifest, &spec).unwrap_err();
    assert_eq!(
        error.message,
        "extension: the name \"wiki-links\" is already registered"
    );
}

#[test]
fn a_package_whose_kind_is_taken_is_refused() {
    let (manifest, spec) = conformance_package("inline-spans");
    let renamed = manifest.replace("name = \"inline-spans\"", "name = \"spans-two\"");
    let mut options = zmark_ffi::safe::Options::new();
    options.enable_package(&manifest, &spec).unwrap();
    let error = options.enable_package(&renamed, &spec).unwrap_err();
    assert!(
        error
            .message
            .starts_with("kinds: \"mark\" is already declared"),
        "{}",
        error.message
    );
    assert_eq!(options_len(&options), 1, "nothing was registered");
}

#[test]
fn a_package_that_conflicts_with_a_registered_extension_is_refused() {
    let (manifest, spec) = conformance_package("replacements");
    let conflicting = manifest.replace("[extension]\n", "[extension]\nconflicts = [\"tables\"]\n");
    let mut options = zmark_ffi::safe::Options::new();
    options.enable_builtin("tables").unwrap();
    let error = options.enable_package(&conflicting, &spec).unwrap_err();
    assert_eq!(
        error.message,
        "extension \"replacements\" conflicts with the registered extension \"tables\""
    );
}

#[test]
fn extension_options_round_trip_through_the_safe_surface() {
    use zmark_ffi::safe::{HostExtension, HostHooks, OptionDecl, OptionValue};
    let hooks = {
        let mut built = HostHooks::default();
        built.options = vec![OptionDecl {
            name: "ratio".to_string(),
            default: OptionValue::Number(0.5),
        }];
        built
    };
    let mut options = zmark_ffi::safe::Options::new();
    options
        .enable_host(std::sync::Arc::new(
            HostExtension::from_hooks("ratios".to_string(), vec![], vec![], hooks).unwrap(),
        ))
        .unwrap();
    assert_eq!(
        options.extension_option("ratios", "ratio"),
        Some(OptionValue::Number(0.5))
    );
    options
        .set_extension_option("ratios", "ratio", OptionValue::Number(2.0))
        .unwrap();
    assert_eq!(
        options.extension_option("ratios", "ratio"),
        Some(OptionValue::Number(2.0))
    );
    assert!(
        options
            .set_extension_option("ratios", "ratio", OptionValue::Bool(true))
            .is_err()
    );
}

#[test]
fn host_option_declarations_follow_the_manifest_rules() {
    use zmark_ffi::safe::{HostError, HostExtension, HostHooks, OptionDecl, OptionValue};
    let build = |names: &[&str]| {
        let hooks = {
            let mut built = HostHooks::default();
            built.options = names
                .iter()
                .map(|name| OptionDecl {
                    name: (*name).to_string(),
                    default: OptionValue::Bool(true),
                })
                .collect();
            built
        };
        HostExtension::from_hooks("opts".to_string(), vec![], vec![], hooks).map(|_| ())
    };
    assert!(build(&["ok_name", "other-name"]).is_ok());
    assert!(matches!(build(&["Bad"]), Err(HostError::Option { .. })));
    assert!(matches!(
        build(&["twice", "twice"]),
        Err(HostError::Option { .. })
    ));
    let many: Vec<String> = (0..33).map(|i| format!("o{i}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    assert!(matches!(build(&many), Err(HostError::Option { .. })));
}

/// The number of registered extensions, read through the debug form.
fn options_len(options: &zmark_ffi::safe::Options) -> usize {
    let text = format!("{options:?}");
    text.matches('"').count() / 2
}

/// `utf16_offsets` maps byte offsets to UTF-16 code units: one unit
/// per ASCII byte, one for a two- or three-byte character, two for a
/// four-byte character outside the BMP; offsets come back in the
/// order given.
#[test]
fn utf16_offsets_count_code_units() {
    let source = "aé€😀b";
    // Byte offsets of each character boundary: a=0, é=1, €=3, 😀=6, b=10, end=11.
    assert_eq!(
        zmark_ffi::safe::utf16_offsets(source, &[0, 1, 3, 6, 10, 11]),
        vec![0, 1, 2, 3, 5, 6]
    );
    assert_eq!(zmark_ffi::safe::utf16_offsets(source, &[11, 0]), vec![6, 0]);
    assert_eq!(zmark_ffi::safe::utf16_offsets("", &[]), Vec::<usize>::new());
}

#[test]
fn an_in_place_update_matches_a_copying_one() {
    let mut options = Options::new();
    options.set_max_input_bytes(64);
    let mut document =
        OwnedDocument::parse("# One\n\ntext[^n]\n\n[^n]: note\n", Some(&options)).unwrap();
    let copying = OwnedDocument::parse(document.source(), Some(&options)).unwrap();
    let new_source = "# One\n\nmore text[^n]\n\n[^n]: note\n";
    let updated = copying.update(new_source).unwrap();
    let spans = document.update_in_place(new_source).unwrap();
    assert_eq!(spans, updated.spans);
    let pairs: Vec<(usize, usize)> = spans.iter().map(|span| (span.start, span.end)).collect();
    assert_eq!(updated.spans(), pairs);
    assert!(pairs.iter().any(|(start, end)| end - start > 1));
    assert_eq!(document.source(), new_source);
    assert_eq!(
        document.render_html().unwrap(),
        updated.owned.render_html().unwrap()
    );
    assert_eq!(document.problems(), updated.owned.problems());
    // Refused input changes nothing.
    let Err(ParseError::TooLarge(_)) = document.update_in_place(&"x".repeat(65)) else {
        panic!("the update must refuse the new source");
    };
    assert_eq!(document.source(), new_source);
    assert_eq!(
        document.render_html().unwrap(),
        updated.owned.render_html().unwrap()
    );
}

/// Documents of every shape and size, the large one past the length
/// the one-call path converts in its options' session.
fn stream() -> Vec<String> {
    let mut sources: Vec<String> = [
        "Thanks! This fixes *most* of it, but `parse()` fails on [x](https://example.com).\n",
        "# Title\n\n| a | b |\n|---|---|\n| 1 | ~~2~~ |\n\n- [ ] task\n- [x] done\n",
        "```rust\nfn main() {}\n```\n\n> quote with www.example.com\n",
        "[ref]\n\n[ref]: /url \"title\"\n",
        "",
        "plain\n",
    ]
    .iter()
    .map(|source| (*source).to_string())
    .collect();
    sources.push("Paragraph with *emphasis*, `code`, and a [link](/u).\n\n".repeat(2_000));
    sources.push("after the large one\n".to_string());
    sources
}

#[test]
fn the_one_shot_path_renders_each_document_as_a_fresh_parse_does() {
    let mut options = Options::new();
    options.enable_builtin("gfm").expect("gfm is a valid name");
    for _ in 0..2 {
        for source in stream() {
            let fresh = OwnedDocument::parse(&source, Some(&options))
                .expect("parse cannot fail")
                .render_html()
                .expect("render cannot fail");
            assert_eq!(
                render_html(&source, Some(&options)).expect("render cannot fail"),
                fresh
            );
        }
    }
}

#[test]
fn the_one_shot_path_shares_its_options_between_threads() {
    let mut options = Options::new();
    options.enable_builtin("gfm").expect("gfm is a valid name");
    let options = std::sync::Arc::new(options);
    let expected: Vec<String> = stream()
        .iter()
        .map(|source| render_html(source, Some(&options)).expect("render cannot fail"))
        .collect();
    let threads: Vec<_> = (0..4)
        .map(|offset| {
            let options = std::sync::Arc::clone(&options);
            let expected = expected.clone();
            std::thread::spawn(move || {
                let sources = stream();
                for round in 0..50 {
                    let index = (round + offset) % sources.len();
                    assert_eq!(
                        render_html(&sources[index], Some(&options)).expect("render cannot fail"),
                        expected[index]
                    );
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().expect("no thread panicked");
    }
}

/// What an error and the options say of themselves when printed.
#[test]
fn errors_and_options_print_what_they_hold() {
    let mut options = Options::new();
    let refused = options.enable_package("not a manifest", "").unwrap_err();
    assert_ne!(refused.message, "");
    assert_eq!(refused.to_string(), refused.message);
    let printed = format!("{options:?}");
    assert!(printed.contains("session: SessionSlot"), "{printed}");
}
