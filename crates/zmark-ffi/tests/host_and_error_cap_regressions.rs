//! Regression tests for host contracts, render error caps, and mdast labels in `zmark-ffi`:
//! - `Document::raw_def_label` preserved through incremental `update` and
//!   `update_in_place` in `mdast` export.
//! - Dual-capped render errors (`64` entries AND `16 KiB` total bytes
//!   including sentinel) with parse errors kept separate.
//! - Host `block_close` HTML drops orphaned children so post-pass
//!   extensions (like footnotes) emit zero phantom problems.
//! - Contractual UTF-8 byte `claim(4)` on `"✓ rest"` without `kind`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(all(feature = "incremental", feature = "exporters"))]
use zmark_ffi::safe::Format;
use zmark_ffi::safe::{
    ContinueConsume, ContinueDecision, HostExtension, HostHooks, KindDecl, Options, OwnedDocument,
    StartConsume, StartDecision, render_html,
};

#[cfg(all(feature = "incremental", feature = "exporters"))]
#[test]
fn mdast_definition_labels_preserved_through_incremental_updates() {
    let old_src = "> [a\n> b]: /u\n\nparagraph one\n\ntail\n";
    let new_src = "> [a\n> b]: /u\n\nparagraph two\n\ntail\n";

    let mut doc = OwnedDocument::parse(old_src, None).unwrap();
    let updated = doc.update(new_src).unwrap().owned;
    let mdast_upd = updated.render(Format::Mdast, false).unwrap();
    assert!(
        mdast_upd.contains(r#""label":"a\nb""#),
        "update mdast lost clean label: {mdast_upd}"
    );

    let _ = doc.update_in_place(new_src).unwrap();
    let mdast_own = doc.render(Format::Mdast, false).unwrap();
    assert!(
        mdast_own.contains(r#""label":"a\nb""#),
        "update_in_place mdast lost clean label: {mdast_own}"
    );
}

#[test]
fn owned_document_caps_distinct_render_errors_by_count_and_bytes() {
    let counter = Arc::new(AtomicUsize::new(0));
    let counter_clone = Arc::clone(&counter);

    let mut hooks = HostHooks::default();
    hooks.begin_render = Some(Box::new(move || {
        let n = counter_clone.fetch_add(1, Ordering::SeqCst);
        let pad = "x".repeat(4096);
        Err(format!("render failure #{n}: {pad}"))
    }));
    // Also latch a parse-time error so we verify parse errors stay intact and
    // separate from render-error truncation.
    hooks.init = Some(Box::new(|_| Err("parse init failure".to_owned())));

    let host =
        HostExtension::from_hooks("err-host".to_owned(), Vec::new(), Vec::new(), hooks).unwrap();
    let mut options = Options::new();
    options.enable_host(Arc::new(host)).unwrap();

    let doc = OwnedDocument::parse("hello world\n", Some(&options)).unwrap();
    let parse_problems = doc.problems();
    assert!(
        parse_problems
            .iter()
            .any(|p| p.message.contains("parse init failure")),
        "expected parse init failure: {parse_problems:?}"
    );

    for _ in 0..200 {
        let _ = doc.render_html().unwrap();
    }

    let problems = doc.problems();
    assert!(
        problems
            .iter()
            .any(|p| p.message.contains("parse init failure")),
        "parse error must survive render error truncation"
    );

    let render_problems: Vec<_> = problems
        .iter()
        .filter(|p| !p.message.contains("parse init failure"))
        .collect();
    assert!(
        render_problems.len() <= 64,
        "render errors exceeded 64-entry cap (including sentinel): {}",
        render_problems.len()
    );
    let total_bytes: usize = render_problems.iter().map(|p| p.message.len()).sum();
    assert!(
        total_bytes <= 16 * 1024,
        "render error bytes exceeded 16 KiB cap (including sentinel): {total_bytes}"
    );
    assert_eq!(
        render_problems.last().map(|p| p.message.as_str()),
        Some("additional render errors omitted"),
        "missing deterministic truncation sentinel"
    );

    // 500 additional failing renders must stay flat at the exact same capped
    // count and byte footprint (zero unbounded growth).
    let count_at_200 = render_problems.len();
    let bytes_at_200 = total_bytes;
    for _ in 0..500 {
        let _ = doc.render_html().unwrap();
    }
    let after_700: Vec<_> = doc
        .problems()
        .into_iter()
        .filter(|p| !p.message.contains("parse init failure"))
        .collect();
    assert_eq!(after_700.len(), count_at_200);
    assert_eq!(
        after_700.iter().map(|p| p.message.len()).sum::<usize>(),
        bytes_at_200
    );
}

#[test]
fn host_block_close_html_releases_orphaned_children() {
    let kinds = vec![KindDecl {
        kind: "opaque-box".to_owned(),
        container: true,
        inline_text: false,
        attrs: Vec::new(),
    }];
    let mut hooks = HostHooks::default();
    hooks.block_start_look = Some(Box::new(|line, indented, _| {
        Ok(!indented && line.starts_with("@@start"))
    }));
    hooks.block_start = Some(Box::new(|line, indented, _, _| {
        if !indented && line.starts_with("@@start") {
            Ok(Some(StartDecision {
                consume: StartConsume::WholeLine,
                kind: "opaque-box".to_owned(),
                attrs: Vec::new(),
            }))
        } else {
            Ok(None)
        }
    }));
    hooks.block_continue = Some(Box::new(|line, indented, _, _| {
        if !indented && line.starts_with("@@end") {
            Ok(Some(ContinueDecision::CloseLine))
        } else {
            Ok(Some(ContinueDecision::Keep(ContinueConsume::Rest)))
        }
    }));
    hooks.block_close = Some(Box::new(|| {
        Ok(Some("<div class=\"opaque\"></div>".to_owned()))
    }));

    let host =
        HostExtension::from_hooks("opaque-box".to_owned(), kinds, Vec::new(), hooks).unwrap();
    let mut options = Options::new();
    options.enable_host(Arc::new(host)).unwrap();
    options.enable_builtin("footnotes").unwrap();

    // `[^missing]` sits inside the opaque container; because `block_close`
    // replaces the block with raw HTML, the children must be dropped before
    // `footnotes`' post_process runs so zero phantom footnote problems appear.
    let src = "@@start\n[^missing]\n@@end\n";
    let doc = OwnedDocument::parse(src, Some(&options)).unwrap();
    let html = doc.render_html().unwrap();
    assert_eq!(html, "<div class=\"opaque\"></div>\n");
    assert!(
        doc.problems().is_empty(),
        "orphaned children caused phantom problems: {:?}",
        doc.problems()
    );
}

#[test]
fn claim_utf8_bytes_on_checkmark_without_kind() {
    let mut hooks = HostHooks::default();
    hooks.block_start = Some(Box::new(|line, indented, _, _| {
        if !indented && line.starts_with("✓ ") {
            // "✓" is 3 UTF-8 bytes + " " is 1 byte = 4 UTF-8 bytes (ADR 0035).
            Ok(Some(StartDecision {
                consume: StartConsume::Claim(4),
                kind: String::new(),
                attrs: Vec::new(),
            }))
        } else {
            Ok(None)
        }
    }));
    hooks.render_override = Some(Box::new(|_node, children, out| {
        out.push_str("<li class=\"checked\">");
        for child in children {
            out.push_str(child);
        }
        out.push_str("</li>\n");
        Ok(true)
    }));

    let host =
        HostExtension::from_hooks("check-claim".to_owned(), Vec::new(), Vec::new(), hooks).unwrap();
    let mut options = Options::new();
    options.enable_host(Arc::new(host)).unwrap();

    let doc = OwnedDocument::parse("- ✓ rest\n", Some(&options)).unwrap();
    let html = doc.render_html().unwrap();
    assert_eq!(html, "<ul>\n<li class=\"checked\">rest</li>\n</ul>\n");
}

#[test]
fn short_render_errors_hit_64_entry_cap_with_sentinel() {
    let counter = Arc::new(AtomicUsize::new(0));
    let counter_clone = Arc::clone(&counter);
    let mut hooks = HostHooks::default();
    hooks.begin_render = Some(Box::new(move || {
        let n = counter_clone.fetch_add(1, Ordering::SeqCst);
        Err(format!("err #{n}"))
    }));
    let host =
        HostExtension::from_hooks("short-err".to_owned(), Vec::new(), Vec::new(), hooks).unwrap();
    let mut options = Options::new();
    options.enable_host(Arc::new(host)).unwrap();

    let doc = OwnedDocument::parse("hi\n", Some(&options)).unwrap();
    for _ in 0..200 {
        let _ = doc.render_html().unwrap();
    }
    let problems = doc.problems();
    assert_eq!(problems.len(), 64, "short errors must cap at 64 entries");
    assert_eq!(
        problems.last().map(|p| p.message.as_str()),
        Some("additional render errors omitted")
    );
}

#[test]
fn ffi_failing_highlighter_latches_once_honors_budget_and_recovers() {
    let mut src = String::new();
    src.push_str("[r]: /");
    for _ in 0..10_000 {
        src.push('a');
    }
    src.push_str("\n\n- [x] task\n\n```boom\nok\n```\n\n```boom\nvery_long_over_budget_code_block_body\n```\n\n");
    for _ in 0..15 {
        src.push_str("[r] ");
    }
    src.push('\n');

    let calls = Arc::new(AtomicUsize::new(0));
    let calls_clone = Arc::clone(&calls);
    let mut options = Options::new();
    options.enable_builtin("gfm").unwrap();
    options.set_max_highlight_bytes(16);
    options.set_highlighter(Box::new(move |_code, lang| {
        let n = calls_clone.fetch_add(1, Ordering::SeqCst) + 1;
        if lang == "boom" {
            Err(format!("boom #{n}"))
        } else {
            Ok(Some(format!("<b>ok-{n}</b>")))
        }
    }));

    // One-call HTML under >100 KiB ref overflow invokes failing highlighter
    // strictly once (skipping the over-budget block).
    let html_one = render_html(&src, Some(&options)).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(html_one.contains("<pre><code class=\"language-boom\">ok\n</code></pre>"));

    // OwnedDocument latches the error once and recovers on a subsequent clean block.
    calls.store(0, Ordering::SeqCst);
    let doc = OwnedDocument::parse(&src, Some(&options)).unwrap();
    let html_doc = doc.render_html().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(html_doc, html_one);
    let hl_problems: Vec<_> = doc
        .problems()
        .into_iter()
        .filter(|p| p.message.contains("boom"))
        .collect();
    assert_eq!(
        hl_problems.len(),
        1,
        "expected 1 latched highlighter error: {hl_problems:?}"
    );

    // Same Options recovers cleanly on a subsequent non-failing block.
    let ok_html = render_html("```rust\nx\n```\n", Some(&options)).unwrap();
    assert!(ok_html.contains("<b>ok-2</b>"));
}

#[cfg(feature = "packages")]
#[test]
fn declarative_container_closes_when_nested_footnote_fails_continuation() {
    let manifest = r#"
[extension]
name = "note-fn"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "note"
container = true
inline_text = false

[[block_container]]
kind = "note"
marker = ":::"
name = "note"
html = "<div class=\"note\">\n{children}</div>\n"
"#;
    let mut options = Options::new();
    options.enable_package(manifest, "# Spec\n").unwrap();
    options.enable_builtin("footnotes").unwrap();

    // Footnote definition holding a fenced code block: unindented `:::` fails
    // footnote continuation, so `:::note` MUST close and `after` renders outside.
    let src_fence = ":::note\n[^1]: ~~~\n    inner\n:::\nafter\n";
    let html_fence = render_html(src_fence, Some(&options)).unwrap();
    assert!(
        html_fence.ends_with("</div>\n<p>after</p>\n"),
        "outer container stayed open across failed footnote+fence continuation: {html_fence}"
    );

    // Same with an HTML literal block inside the footnote definition.
    let src_html = ":::note\n[^1]: <div>\n    inner\n:::\nafter\n";
    let html_lit = render_html(src_html, Some(&options)).unwrap();
    assert!(
        html_lit.ends_with("</div>\n<p>after</p>\n"),
        "outer container stayed open across failed footnote+html continuation: {html_lit}"
    );
}
