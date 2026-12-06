//! Every output format and the host highlighter through the safe
//! surface (decision 0060): each format must be byte for byte what the
//! exporter crates — and so the CLI — produce, after a parse and after
//! an update, and a host highlighter must reach fenced code.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use zmark_core::parser::parse_with;
use zmark_ffi::safe::{Format, Options, OwnedDocument, ProblemReport, render};

const SOURCE: &str = "# Title\n\nSome *text* with ~~strike~~ and a [link](https://example.com).\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn main() {}\n```\n\n- [ ] task\n- [x] done\n";

fn gfm() -> Options {
    let mut options = Options::new();
    options.enable_builtin("gfm").expect("gfm is a built-in");
    options
}

/// The exporter crates' output for `source` under the core options the
/// safe options wrap: what `zmark render --format` prints.
fn expected(source: &str, format: Format, pretty: bool) -> String {
    let mut core = zmark_core::extension::Options::new();
    for extension in zmark_ext::by_name("gfm").expect("gfm is a built-in") {
        core.extension(extension);
    }
    let document = parse_with(source, &core);
    match format {
        Format::Html => zmark_core::basic_html::render_with(&document, &core),
        Format::Json => zmark_json::to_json(&document, source, pretty),
        Format::Mdast => zmark_mdast::to_json(&zmark_mdast::to_mdast(source, &document), pretty),
        Format::CommonMark => zmark_writer::to_common_mark_with(&document, source, &core),
        other => panic!("{other:?} needs its exporter here"),
    }
}

#[test]
fn every_format_matches_the_exporters() {
    let options = gfm();
    let document = OwnedDocument::parse(SOURCE, Some(&options)).expect("parse");
    for format in Format::ALL {
        for pretty in [false, true] {
            let actual = document.render(format, pretty).expect("render");
            assert_eq!(
                actual,
                expected(SOURCE, format, pretty),
                "{format:?} pretty={pretty}"
            );
            let one_shot = render(SOURCE, Some(&options), format, pretty).expect("render");
            assert_eq!(one_shot, actual, "one-shot {format:?} pretty={pretty}");
        }
    }
    assert_eq!(
        document.render_html().expect("render"),
        document.render(Format::Html, false).expect("render")
    );
}

#[test]
fn pretty_changes_only_the_json_formats() {
    let document = OwnedDocument::parse(SOURCE, Some(&gfm())).expect("parse");
    for format in Format::ALL {
        let compact = document.render(format, false).expect("render");
        let pretty = document.render(format, true).expect("render");
        match format {
            Format::Json | Format::Mdast => {
                assert_ne!(compact, pretty, "{format:?}");
                assert!(pretty.contains("\n  "), "{format:?} is indented");
            }
            Format::Html | Format::CommonMark => assert_eq!(compact, pretty, "{format:?}"),
            other => panic!("{other:?} needs a case here"),
        }
    }
}

#[test]
fn an_updated_document_renders_like_a_fresh_parse() {
    let options = gfm();
    let first = OwnedDocument::parse(SOURCE, Some(&options)).expect("parse");
    let edited = SOURCE.replace("Some *text*", "More **text**");
    let updated = first.update(&edited).expect("update").into_document();
    let fresh = OwnedDocument::parse(&edited, Some(&options)).expect("parse");
    for format in Format::ALL {
        assert_eq!(
            updated.render(format, false).expect("render"),
            fresh.render(format, false).expect("render"),
            "{format:?}"
        );
    }
}

#[test]
fn a_chained_update_outlives_the_documents_before_it() {
    // Each update mounts blocks of the document before it. Text nodes
    // borrow their source, so the newest document must not point into
    // an older source once the older documents are gone.
    let options = gfm();
    let sources: Vec<String> = (0..4)
        .map(|step| SOURCE.replacen("Some", &format!("Some{step}"), 1))
        .collect();
    let mut document = OwnedDocument::parse(&sources[0], Some(&options)).expect("parse");
    for source in &sources[1..] {
        let updated = document.update(source).expect("update").into_document();
        drop(document);
        // Reuse the freed memory, so a dangling borrow would read it.
        let reuse: Vec<String> = (0..256).map(|_| "Z".repeat(source.len())).collect();
        std::hint::black_box(&reuse);
        document = updated;
    }
    let fresh = OwnedDocument::parse(&sources[3], Some(&options)).expect("parse");
    for format in Format::ALL {
        assert_eq!(
            document.render(format, false).expect("render"),
            fresh.render(format, false).expect("render"),
            "{format:?}"
        );
    }
}

#[test]
fn format_names_and_tags_round_trip() {
    for (tag, format) in (0..).zip(Format::ALL) {
        assert_eq!(Format::from_tag(tag), Some(format));
        assert_eq!(Format::from_name(format.name()), Some(format));
    }
    assert_eq!(Format::from_tag(4), None);
    assert_eq!(Format::from_tag(-1), None);
    assert_eq!(Format::from_name("HTML"), None);
    assert_eq!(
        Format::ALL.map(Format::name),
        ["html", "json", "mdast", "commonmark"]
    );
}

#[test]
fn a_plain_document_renders_every_format() {
    let source = "plain *text*\n";
    let document = OwnedDocument::parse(source, None).expect("parse");
    assert_eq!(
        document.render(Format::CommonMark, false).expect("render"),
        "plain *text*\n"
    );
    assert!(
        document
            .render(Format::Json, false)
            .expect("render")
            .starts_with('{')
    );
    assert!(
        document
            .render(Format::Mdast, false)
            .expect("render")
            .starts_with("{\"type\":\"root\"")
    );
}

#[test]
fn a_host_highlighter_highlights_fenced_code() {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let mut options = Options::new();
    options.set_highlighter(Box::new(move |code: &str, language: &str| {
        seen.fetch_add(1, Ordering::SeqCst);
        Ok((language == "rust").then(|| format!("<b>{}</b>", code.trim_end())))
    }));
    let html = render(
        "```rust\nfn main() {}\n```\n\n```text\nplain <x>\n```\n\n    indented\n",
        Some(&options),
        Format::Html,
        false,
    )
    .expect("render");
    assert_eq!(
        html,
        "<pre><code class=\"language-rust\"><b>fn main() {}</b></code></pre>\n\
         <pre><code class=\"language-text\">plain &lt;x&gt;\n</code></pre>\n\
         <pre><code>indented\n</code></pre>\n"
    );
    // Only fenced blocks with a language reach the highlighter.
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn a_block_over_the_highlight_budget_never_reaches_the_host() {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let mut options = Options::new();
    assert_eq!(options.max_highlight_bytes(), None);
    options.set_highlighter(Box::new(move |code: &str, _language: &str| {
        seen.fetch_add(1, Ordering::SeqCst);
        Ok(Some(format!("<b>{}</b>", code.trim_end())))
    }));
    options.set_max_highlight_bytes(3);
    assert_eq!(options.max_highlight_bytes(), Some(3));
    let html = render(
        "```js
ab
```

```js
abc
```
",
        Some(&options),
        Format::Html,
        false,
    )
    .expect("render");
    assert_eq!(
        html,
        "<pre><code class=\"language-js\"><b>ab</b></code></pre>\n\
         <pre><code class=\"language-js\">abc\n</code></pre>\n"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn a_failing_highlighter_renders_plain_code_and_reports_the_error() {
    let mut options = Options::new();
    options.set_highlighter(Box::new(|_code: &str, _language: &str| {
        Err("the host highlighter threw".to_string())
    }));
    let document = OwnedDocument::parse("```js\nlet a = 1;\n```\n", Some(&options)).expect("parse");
    assert_eq!(
        document.render_html().expect("render"),
        "<pre><code class=\"language-js\">let a = 1;\n</code></pre>\n"
    );
    let problems = document.problems();
    assert_eq!(problems.len(), 1);
    assert_eq!(
        problems[0].message,
        "highlighter: the host highlighter threw"
    );
    // The other formats never call the highlighter.
    let plain = OwnedDocument::parse("```js\nlet a = 1;\n```\n", Some(&options)).expect("parse");
    plain.render(Format::Json, false).expect("render");
    plain.render(Format::CommonMark, false).expect("render");
    assert_eq!(plain.problems(), Vec::<ProblemReport>::new());
}

#[test]
fn a_host_highlighter_replaces_the_previous_one() {
    let mut options = Options::new();
    options.enable_highlighting();
    options.set_highlighter(Box::new(|_code: &str, _language: &str| {
        Ok(Some("first".to_string()))
    }));
    options.set_highlighter(Box::new(|_code: &str, _language: &str| {
        Ok(Some("second".to_string()))
    }));
    let html = render("```c\nx\n```\n", Some(&options), Format::Html, false).expect("render");
    assert_eq!(
        html,
        "<pre><code class=\"language-c\">second</code></pre>\n"
    );
}

#[test]
fn a_document_keeps_its_highlighter_after_the_options_drop() {
    let mut options = Options::new();
    options.set_highlighter(Box::new(|_code: &str, _language: &str| {
        Ok(Some("kept".to_string()))
    }));
    let document = OwnedDocument::parse("```c\nx\n```\n", Some(&options)).expect("parse");
    drop(options);
    assert_eq!(
        document.render_html().expect("render"),
        "<pre><code class=\"language-c\">kept</code></pre>\n"
    );
}
