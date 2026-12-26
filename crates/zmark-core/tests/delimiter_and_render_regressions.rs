//! Regression tests for delimiter bottoms and fused/tree rendering in `zmark-core`:
//! - `ext_openers_bottom` kind separation, `closer_can_open` slot, and
//!   custom quote separation (`uses_ext_bottom`).
//! - Universal pre-`render_fused` guard for `CodeHighlighter` and
//!   stateful `begin_render` / `document_suffix` / non-leaf render hooks.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    CodeHighlighter, CoreNode, ExtNode, Extension, InlineTriggerCtx, KindDecl, Name, Options,
    OverrideChildren, RenderedChild, TreeCtx,
};
use zmark_core::parser::parse_with;
use zmark_core::{Session, to_html};

/// Two distinct extensions sharing delimiter byte `^` under different kinds:
/// `^` followed by `!` is kind `"bang_ext"`, while plain `^` is `"plain_ext"`.
struct DualCaretExt;

impl Extension for DualCaretExt {
    fn name(&self) -> &str {
        "dual_caret"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![
            KindDecl {
                kind: "plain_ext".to_owned(),
                container: true,
                inline_text: true,
                attrs: Vec::new(),
            },
            KindDecl {
                kind: "bang_ext".to_owned(),
                container: true,
                inline_text: true,
                attrs: Vec::new(),
            },
        ]
    }

    fn inline_triggers(&self) -> &[u8] {
        b"^"
    }

    fn inline_skip_bytes(&self) -> &[u8] {
        b"^"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        let is_bang = ctx.rest_of_line().get(1) == Some(&b'!');
        let kind = if is_bang { "bang_ext" } else { "plain_ext" };
        let run = ctx.scan_run();
        if run.can_open || run.can_close {
            ctx.push_delim(&run, Name::from_static(kind));
        }
    }

    fn render(&self, node: &ExtNode, children: &[RenderedChild<'_>], out: &mut String) {
        let tag = if node.kind == "bang_ext" { "b" } else { "i" };
        out.push('<');
        out.push_str(tag);
        out.push('>');
        for child in children {
            out.push_str(&child.html);
        }
        out.push_str("</");
        out.push_str(tag);
        out.push('>');
    }
}

#[test]
fn distinct_extension_kinds_sharing_delimiter_byte_do_not_poison_bottom() {
    let mut options = Options::new();
    options.extension(Arc::new(DualCaretExt));
    // First `^` opens `plain_ext`. Middle `^!` is a `bang_ext` closer with no
    // `bang_ext` opener; it must NOT advance the bottom for `plain_ext` so the
    // final `^` still pairs with the first `^`.
    let src = "^a b^! c^\n";
    let html = to_html(src, &options).unwrap();
    let tree_html = render_with(&parse_with(src, &options), &options);
    assert_eq!(html, tree_html);
    assert_eq!(html, "<p><i>a b^! c</i></p>\n");
}

/// Custom quote extension using `"` (built-in slot 0) alongside a non-`"`/`'`
/// custom quote using `^`.
struct CustomQuotesExt;

impl Extension for CustomQuotesExt {
    fn name(&self) -> &str {
        "custom_quotes"
    }

    fn inline_triggers(&self) -> &[u8] {
        b"\"^"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        match ctx.byte() {
            b'"' => {
                let run = ctx.scan_one();
                ctx.push_quote(&run, "\u{201C}", "\u{201D}", "\"");
            }
            b'^' => {
                let run = ctx.scan_one();
                ctx.push_quote(&run, "\u{00AB}", "\u{00BB}", "\u{00BB}");
            }
            _ => {}
        }
    }
}

#[test]
fn custom_non_ascii_quote_does_not_alias_double_quote_bottom() {
    let mut options = Options::new();
    options.extension(Arc::new(CustomQuotesExt));
    // `"` opens at start. `b^` is an unmatched closing custom `^` quote;
    // previously this overwrote `openers_bottom[0]` (the `"` slot!), preventing
    // the closing `"` from finding the opening `"`.
    let src = "\"a b^ c\"\n";
    let html = to_html(src, &options).unwrap();
    let tree_html = render_with(&parse_with(src, &options), &options);
    assert_eq!(html, tree_html);
    assert_eq!(html, "<p>\u{201C}a b\u{00BB} c\u{201D}</p>\n");
}

/// Extension with `inline_from_scan() == true`, a non-leaf `render_kind` hook
/// (`block_quote`), and observable `begin_parse` / `post_process` /
/// `begin_render` / `document_suffix` counters + ordered trace.
struct StatefulRenderExt {
    parse_calls: Arc<AtomicUsize>,
    post_calls: Arc<AtomicUsize>,
    begin_calls: Arc<AtomicUsize>,
    suffix_calls: Arc<AtomicUsize>,
    quote_calls: Arc<AtomicUsize>,
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl Extension for StatefulRenderExt {
    fn name(&self) -> &str {
        "stateful_render"
    }

    fn inline_from_scan(&self) -> bool {
        true
    }

    fn begin_parse(&self) {
        self.parse_calls.fetch_add(1, Ordering::SeqCst);
        self.trace.lock().unwrap().push("begin_parse");
    }

    fn post_process(&self, _ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        self.post_calls.fetch_add(1, Ordering::SeqCst);
        self.trace.lock().unwrap().push("post_process");
    }

    fn begin_render(&self) {
        self.begin_calls.fetch_add(1, Ordering::SeqCst);
        self.trace.lock().unwrap().push("begin_render");
    }

    fn document_suffix(&self, out: &mut String) {
        let n = self.suffix_calls.fetch_add(1, Ordering::SeqCst) + 1;
        self.trace.lock().unwrap().push("document_suffix");
        out.push_str(&format!("<!--suffix-{n}-->\n"));
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["blockquote".to_owned()]
    }

    fn render_kind(
        &self,
        _node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        self.quote_calls.fetch_add(1, Ordering::SeqCst);
        self.trace.lock().unwrap().push("render_kind");
        out.push_str("<blockquote>\n");
        while children.render_next(out) {}
        out.push_str("</blockquote>\n");
        true
    }
}

/// A counting & stateful highlighter whose output encodes its invocation count,
/// plus a mode where call #1 declines (`None`).
struct CountingHighlighter {
    calls: Arc<AtomicUsize>,
    trace: Arc<Mutex<Vec<&'static str>>>,
    stateful_output: bool,
    decline_first: bool,
}

impl CodeHighlighter for CountingHighlighter {
    fn highlight(&self, _code: &str, language: &str) -> Option<String> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        self.trace.lock().unwrap().push("highlight");
        if self.decline_first && n == 1 {
            return None;
        }
        if self.stateful_output {
            Some(format!(
                "<span data-lang=\"{language}\" data-call=\"{n}\">ok</span>"
            ))
        } else {
            Some(format!("<span data-lang=\"{language}\">ok</span>"))
        }
    }
}

fn ref_overflow_doc_with_code_and_quote() -> String {
    // 10 KiB destination * 15 references = 150 KiB > 100 KiB expansion floor.
    let mut src = String::new();
    src.push_str("[r]: /");
    for _ in 0..10_000 {
        src.push('a');
    }
    src.push_str("\n\n");
    src.push_str("> quoted\n\n");
    src.push_str("```rust\nfn main() {}\n```\n\n");
    for _ in 0..15 {
        src.push_str("[r] ");
    }
    src.push('\n');
    src
}

#[test]
fn stateful_render_hooks_and_highlighter_invoke_once_under_ref_budget_overflow() {
    let src = ref_overflow_doc_with_code_and_quote();
    let parse_calls = Arc::new(AtomicUsize::new(0));
    let post_calls = Arc::new(AtomicUsize::new(0));
    let begin_calls = Arc::new(AtomicUsize::new(0));
    let suffix_calls = Arc::new(AtomicUsize::new(0));
    let quote_calls = Arc::new(AtomicUsize::new(0));
    let hl_calls = Arc::new(AtomicUsize::new(0));
    let trace = Arc::new(Mutex::new(Vec::new()));

    let mut options = Options::new();
    options.extension(Arc::new(StatefulRenderExt {
        parse_calls: Arc::clone(&parse_calls),
        post_calls: Arc::clone(&post_calls),
        begin_calls: Arc::clone(&begin_calls),
        suffix_calls: Arc::clone(&suffix_calls),
        quote_calls: Arc::clone(&quote_calls),
        trace: Arc::clone(&trace),
    }));
    options.highlighter(Arc::new(CountingHighlighter {
        calls: Arc::clone(&hl_calls),
        trace: Arc::clone(&trace),
        stateful_output: true,
        decline_first: false,
    }));

    let one_call = to_html(&src, &options).unwrap();
    assert_eq!(
        parse_calls.load(Ordering::SeqCst),
        1,
        "begin_parse ran twice"
    );
    assert_eq!(
        post_calls.load(Ordering::SeqCst),
        1,
        "post_process ran twice"
    );
    assert_eq!(
        begin_calls.load(Ordering::SeqCst),
        1,
        "begin_render ran twice"
    );
    assert_eq!(
        suffix_calls.load(Ordering::SeqCst),
        1,
        "document_suffix ran twice"
    );
    assert_eq!(
        quote_calls.load(Ordering::SeqCst),
        1,
        "render_kind ran twice"
    );
    assert_eq!(hl_calls.load(Ordering::SeqCst), 1, "highlighter ran twice");
    assert_eq!(
        *trace.lock().unwrap(),
        vec![
            "begin_parse",
            "post_process",
            "begin_render",
            "render_kind",
            "highlight",
            "document_suffix",
        ]
    );
    assert!(one_call.contains("data-call=\"1\""));
    assert!(one_call.contains("<!--suffix-1-->"));

    // Ordinary document with link def + nonleaf render_kind MUST NOT replay
    // begin_parse or post_process.
    let reset = || {
        parse_calls.store(0, Ordering::SeqCst);
        post_calls.store(0, Ordering::SeqCst);
        begin_calls.store(0, Ordering::SeqCst);
        suffix_calls.store(0, Ordering::SeqCst);
        quote_calls.store(0, Ordering::SeqCst);
        hl_calls.store(0, Ordering::SeqCst);
        trace.lock().unwrap().clear();
    };
    reset();
    let mut session = Session::new();
    let small_html = session
        .to_html("[r]: /u\n\n> [r]\n", &options)
        .unwrap()
        .to_owned();
    assert_eq!(parse_calls.load(Ordering::SeqCst), 1);
    assert_eq!(post_calls.load(Ordering::SeqCst), 1);
    assert_eq!(quote_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        *trace.lock().unwrap(),
        vec![
            "begin_parse",
            "post_process",
            "begin_render",
            "render_kind",
            "document_suffix",
        ]
    );
    assert!(small_html.contains("<a href=\"/u\">r</a>"));

    // Session::to_html on ref-overflow doc + subsequent recovery in same session.
    reset();
    let sess_html = session.to_html(&src, &options).unwrap().to_owned();
    assert_eq!(parse_calls.load(Ordering::SeqCst), 1);
    assert_eq!(post_calls.load(Ordering::SeqCst), 1);
    assert_eq!(begin_calls.load(Ordering::SeqCst), 1);
    assert_eq!(suffix_calls.load(Ordering::SeqCst), 1);
    assert_eq!(quote_calls.load(Ordering::SeqCst), 1);
    assert_eq!(hl_calls.load(Ordering::SeqCst), 1);
    assert_eq!(sess_html, one_call);

    // Compare against fresh parse_with + render_with.
    reset();
    let tree_html = render_with(&parse_with(&src, &options), &options);
    assert_eq!(parse_calls.load(Ordering::SeqCst), 1);
    assert_eq!(post_calls.load(Ordering::SeqCst), 1);
    assert_eq!(one_call, tree_html);
}

#[test]
fn failing_or_declining_highlighter_and_budget_under_ref_budget_overflow() {
    let mut src = ref_overflow_doc_with_code_and_quote();
    // Append an over-budget code block (> 20 bytes) that must never reach the highlighter.
    src.push_str("\n```rust\nfn very_long_over_budget_function_name() {}\n```\n");

    let parse_calls = Arc::new(AtomicUsize::new(0));
    let post_calls = Arc::new(AtomicUsize::new(0));
    let begin_calls = Arc::new(AtomicUsize::new(0));
    let suffix_calls = Arc::new(AtomicUsize::new(0));
    let quote_calls = Arc::new(AtomicUsize::new(0));
    let hl_calls = Arc::new(AtomicUsize::new(0));
    let trace = Arc::new(Mutex::new(Vec::new()));

    let mut options = Options::new();
    options.extension(Arc::new(StatefulRenderExt {
        parse_calls: Arc::clone(&parse_calls),
        post_calls: Arc::clone(&post_calls),
        begin_calls: Arc::clone(&begin_calls),
        suffix_calls: Arc::clone(&suffix_calls),
        quote_calls: Arc::clone(&quote_calls),
        trace: Arc::clone(&trace),
    }));
    options.highlighter(Arc::new(CountingHighlighter {
        calls: Arc::clone(&hl_calls),
        trace: Arc::clone(&trace),
        stateful_output: true,
        decline_first: true,
    }));
    options.max_highlight_bytes(20);

    let mut session = Session::new();
    let one_call = session.to_html(&src, &options).unwrap().to_owned();
    assert_eq!(parse_calls.load(Ordering::SeqCst), 1);
    assert_eq!(post_calls.load(Ordering::SeqCst), 1);
    assert_eq!(hl_calls.load(Ordering::SeqCst), 1);
    assert!(one_call.contains("<pre><code class=\"language-rust\">fn main() {}\n</code></pre>"));
    assert!(
        one_call.contains(
            "<pre><code class=\"language-rust\">fn very_long_over_budget_function_name() {}\n</code></pre>"
        )
    );

    // Same-session recovery: next render highlights normally (call #2 succeeds).
    let recovered = session
        .to_html("```rust\nlet x = 1;\n```\n", &options)
        .unwrap()
        .to_owned();
    assert_eq!(hl_calls.load(Ordering::SeqCst), 2);
    assert!(recovered.contains("data-call=\"2\""));
}

#[test]
fn scan_enabled_marked_leaf_never_replays_parse_callbacks() {
    struct CountingMarkedExt {
        parse_calls: Arc<AtomicUsize>,
        post_calls: Arc<AtomicUsize>,
    }

    impl Extension for CountingMarkedExt {
        fn name(&self) -> &str {
            "counting_marked"
        }

        fn inline_from_scan(&self) -> bool {
            true
        }

        fn text_marks(&self) -> &[u8] {
            b"@"
        }

        fn begin_parse(&self) {
            self.parse_calls.fetch_add(1, Ordering::SeqCst);
        }

        fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
            self.post_calls.fetch_add(1, Ordering::SeqCst);
            let leaves: Vec<_> = match ctx.marked_leaves() {
                Some(marked) => marked.to_vec(),
                None => ctx.arena.children(ctx.root).to_vec(),
            };
            for leaf in leaves {
                let kids = ctx.arena.children(leaf).to_vec();
                for kid in kids {
                    if let zmark_core::node::Node::Text(text) = ctx.arena.kind_mut(kid) {
                        if text.contains('@') {
                            *text = text.replace('@', " [at] ").into();
                        }
                    }
                }
            }
        }
    }

    let parse_calls = Arc::new(AtomicUsize::new(0));
    let post_calls = Arc::new(AtomicUsize::new(0));
    let mut options = Options::new();
    options.extension(Arc::new(CountingMarkedExt {
        parse_calls: Arc::clone(&parse_calls),
        post_calls: Arc::clone(&post_calls),
    }));

    let mut session = Session::new();
    for src in ["[r]: /u\n\na@b [r]\n", "[r]: /u\n\nfirst [r]\n\na@b [r]\n"] {
        parse_calls.store(0, Ordering::SeqCst);
        post_calls.store(0, Ordering::SeqCst);
        let one_call = session.to_html(src, &options).unwrap().to_owned();
        assert_eq!(
            parse_calls.load(Ordering::SeqCst),
            1,
            "begin_parse replayed on marked leaf for {src:?}"
        );
        assert_eq!(
            post_calls.load(Ordering::SeqCst),
            1,
            "post_process replayed on marked leaf for {src:?}"
        );
        let tree = render_with(&parse_with(src, &options), &options);
        assert_eq!(one_call, tree, "HTML mismatch on marked leaf for {src:?}");
    }
}
