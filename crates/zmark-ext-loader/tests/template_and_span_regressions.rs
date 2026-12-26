//! Regression tests for declarative templates, container nesting, and inline spans:
//! - Unified OWASP-restricted template grammar & single-quote
//!   attribute escaping across `manifest.rs`, `decl_inline.rs`, and `decl_block.rs`.
//! - Parser-acceptance nesting in `decl_block.rs` (fenced code, HTML
//!   blocks, quotes, literal closers).
//! - Exact consumed opener/closer runs & spans in `decl_inline.rs`
//!   `unwrap_violations`.

use std::sync::Arc;
use zmark_core::basic_html::render_with;
use zmark_core::extension::Options;
use zmark_core::node::Node;
use zmark_core::parser::parse_with;
use zmark_core::span::Span;
use zmark_ext_loader::compile::compile;
use zmark_ext_loader::manifest::parse as parse_manifest;

fn load_decl(toml: &str) -> Result<Arc<dyn zmark_core::extension::Extension>, String> {
    let manifest = parse_manifest(toml).map_err(|e| e.to_string())?;
    Ok(compile(manifest))
}

#[test]
fn manifest_rejects_unsafe_template_contexts() {
    let bad_manifests = [
        // Rendered-HTML `{children}` inside attribute on inline_span.
        r#"
[extension]
name = "bad-inline-attr"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "tag"
container = true
inline_text = true

[[inline_span]]
kind = "tag"
open = "=="
close = "=="
html = '<span title="{children}">{children}</span>'
"#,
        // Rendered-HTML `{children}` inside attribute on block_container.
        r#"
[extension]
name = "bad-block-children-attr"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "box"
container = true

[[block_container]]
kind = "box"
marker = ":::"
name = "note"
html = '<div data-c="{children}"></div>'
"#,
        // Rendered-HTML `{info}` inside attribute on block_container.
        r#"
[extension]
name = "bad-block-info-attr"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "box"
container = true

[[block_container]]
kind = "box"
marker = ":::"
name = "note"
info_html = '<span data-info="{info}"></span>'
html = '<div>{info}{children}</div>'
"#,
        // Unquoted attribute value substitution.
        r#"
[extension]
name = "bad-unquoted"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "tag"
container = true
inline_text = true
attrs = ["v"]

[[inline_span]]
kind = "tag"
open = "=="
close = "=="
html = '<span data-v={v}>{children}</span>'
"#,
        // Event handler attribute substitution.
        r#"
[extension]
name = "bad-onclick"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "tag"
container = true
inline_text = true
attrs = ["v"]

[[inline_span]]
kind = "tag"
open = "=="
close = "=="
html = '<span onclick="{v}">{children}</span>'
"#,
        // Style attribute substitution.
        r#"
[extension]
name = "bad-style"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "tag"
container = true
inline_text = true
attrs = ["v"]

[[inline_span]]
kind = "tag"
open = "=="
close = "=="
html = '<span style="{v}">{children}</span>'
"#,
        // Plain-text `{v}` inside URL attribute `href`.
        r#"
[extension]
name = "bad-href-attr"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "tag"
container = true
inline_text = true
attrs = ["v"]

[[inline_span]]
kind = "tag"
open = "=="
close = "=="
html = '<a href="{v}">{children}</a>'
"#,
        // Substitution inside HTML comment.
        r#"
[extension]
name = "bad-comment"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "tag"
container = true
inline_text = true
attrs = ["v"]

[[inline_span]]
kind = "tag"
open = "=="
close = "=="
html = '<!-- {v} --><span>{children}</span>'
"#,
        // Substitution inside raw-text `<script>` element.
        r#"
[extension]
name = "bad-script"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "tag"
container = true
inline_text = true
attrs = ["v"]

[[inline_span]]
kind = "tag"
open = "=="
close = "=="
html = '<script>{v}</script><span>{children}</span>'
"#,
        // Stray slash in start tag (must terminate and reject, never hang).
        r#"
[extension]
name = "bad-stray-slash"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "tag"
container = true
inline_text = true

[[inline_span]]
kind = "tag"
open = "=="
close = "=="
html = '<span / >{children}</span>'
"#,
        // Placeholder occupying complete tag name.
        r#"
[extension]
name = "bad-tag-placeholder"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "tag"
container = true
inline_text = true
attrs = ["v"]

[[inline_span]]
kind = "tag"
open = "=="
close = "=="
html = '<{v}>{children}</{v}>'
"#,
        // Self-closing mixed-case raw-text `<TITLE/>`.
        r#"
[extension]
name = "bad-title-selfclose"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "tag"
container = true
inline_text = true
attrs = ["v"]

[[inline_span]]
kind = "tag"
open = "=="
close = "=="
html = '<TITLE/>{v}<span>{children}</span>'
"#,
        // Plain-text substitution in `srcset`.
        r#"
[extension]
name = "bad-srcset"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "tag"
container = true
inline_text = true
attrs = ["v"]

[[inline_span]]
kind = "tag"
open = "=="
close = "=="
html = '<img srcset="{v}" /><span>{children}</span>'
"#,
        // Unterminated start tag with quoted substitution.
        r#"
[extension]
name = "bad-unterminated-tag"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "tag"
container = true
inline_text = true
attrs = ["v"]

[[inline_span]]
kind = "tag"
open = "=="
close = "=="
html = '<span title="{v}"'
"#,
        // Comment with tag-like fragment before single-quoted attribute.
        r#"
[extension]
name = "bad-comment-tag-desync"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "wiki"
attrs = ["target", "children"]

[[wiki_link]]
kind = "wiki"
prefix = "[["
suffix = "]]"
html = "<!-- <x --><a href='{target}' data-l='{children}'>{children}</a>"
"#,
        // URL substitution with unchecked literal prefix (`javascript:{target}`).
        r#"
[extension]
name = "bad-url-prefix"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "wiki"
attrs = ["target", "children"]

[[wiki_link]]
kind = "wiki"
prefix = "[["
suffix = "]]"
html = '<a href="javascript:{target}">{children}</a>'
"#,
        // URL substitution padded with ASCII whitespace (must be whole-value exact).
        r#"
[extension]
name = "bad-url-ascii-ws"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "wiki"
attrs = ["target", "children"]

[[wiki_link]]
kind = "wiki"
prefix = "[["
suffix = "]]"
html = '<a href=" {target} ">{children}</a>'
"#,
        // URL substitution padded with Unicode NBSP U+00A0 (must be rejected).
        r#"
[extension]
name = "bad-url-nbsp"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "wiki"
attrs = ["target", "children"]

[[wiki_link]]
kind = "wiki"
prefix = "[["
suffix = "]]"
html = "<a href=\"\u00A0{target}\u00A0\">{children}</a>"
"#,
    ];

    for (idx, toml) in bad_manifests.iter().enumerate() {
        let res = parse_manifest(toml);
        assert!(
            res.is_err(),
            "bad manifest #{idx} unexpectedly loaded without error"
        );
    }
}

#[test]
fn single_quoted_attr_escapes_apostrophe_without_touching_body() {
    let toml = r#"
[extension]
name = "sq-attr"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "tag"
container = true
inline_text = true
attrs = ["v"]

[[kinds]]
kind = "attrs"

[[inline_span]]
kind = "tag"
open = "=="
close = "=="
html = "<span data-v='{v}'>{children}</span>"

[[attribute_list]]
kind = "attrs"
prefix = "{"
suffix = "}"
targets = ["inline_span"]
"#;
    let ext = load_decl(toml).expect("valid manifest with single-quoted attr");
    let mut options = Options::new();
    options.extension(ext);

    let src = "==it's safe=={v=\"x' onclick='alert(1)\"}\n";
    let html = render_with(&parse_with(src, &options), &options);
    assert_eq!(
        html,
        "<p><span data-v='x&#39; onclick=&#39;alert(1)'>it's safe</span></p>\n"
    );
}

#[test]
fn wiki_link_single_quoted_attr_escapes_target_and_children() {
    let toml = r#"
[extension]
name = "sq-wiki"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "wiki"
attrs = ["target", "children"]

[[wiki_link]]
kind = "wiki"
prefix = "[["
suffix = "]]"
html = "<a href='{target}' data-label='{children}'>{children}</a>"
"#;
    let ext = load_decl(toml).expect("valid wiki manifest");
    let mut options = Options::new();
    options.extension(ext);

    let src = "[[a'b|it's 'quoted']]\n";
    let html = render_with(&parse_with(src, &options), &options);
    // Exact full attribute value: apostrophe in target must be `&#x27;`
    // (never corrupted into `&%23x27;`), and apostrophe in attr label `&#39;`
    // while body text keeps raw apostrophes.
    assert_eq!(
        html,
        "<p><a href='a&#x27;b' data-label='it&#39;s &#39;quoted&#39;'>it's 'quoted'</a></p>\n"
    );

    // Also verify double-quoted template and `#` / `?` encoding alongside `'`.
    let dq_toml = r#"
[extension]
name = "dq-wiki"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "wiki"
attrs = ["target", "children"]

[[wiki_link]]
kind = "wiki"
prefix = "[["
suffix = "]]"
html = '<a href="{target}" data-label="{children}">{children}</a>'
"#;
    let dq_ext = load_decl(dq_toml).expect("valid double-quoted wiki manifest");
    let mut dq_options = Options::new();
    dq_options.extension(dq_ext);
    let dq_html = render_with(&parse_with("[[a#b?c'd|x'y]]\n", &dq_options), &dq_options);
    assert_eq!(
        dq_html,
        "<p><a href=\"a%23b%3Fc&#x27;d\" data-label=\"x&#39;y\">x'y</a></p>\n"
    );
}

#[test]
fn block_container_nesting_respects_fenced_code_html_and_quotes() {
    let toml = r#"
[extension]
name = "note-box"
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
    let ext = load_decl(toml).expect("valid block container manifest");
    let mut options = Options::new();
    options.extension(ext);

    // 1. Both inner `:::note` and inner `:::` inside a fenced code block.
    let src_fence_both = ":::note\n```\n:::note\n:::\n```\n:::\nafter\n";
    let doc_fence_both = parse_with(src_fence_both, &options);
    let html_fence_both = render_with(&doc_fence_both, &options);
    assert_eq!(
        html_fence_both,
        "<div class=\"note\">\n<pre><code>:::note\n:::\n</code></pre>\n</div>\n<p>after</p>\n",
        "AST:\n{}",
        zmark_core::debug::print(&doc_fence_both.arena, doc_fence_both.root)
    );

    // 2. Literal `:::` inside fenced code block without any inner `:::note`.
    let src_fence_close = ":::note\n```\n:::\n```\n:::\nafter\n";
    let html_fence_close = render_with(&parse_with(src_fence_close, &options), &options);
    assert_eq!(
        html_fence_close,
        "<div class=\"note\">\n<pre><code>:::\n</code></pre>\n</div>\n<p>after</p>\n"
    );

    // 3. Both inner `:::note` and inner `:::` inside an HTML block.
    let src_html = ":::note\n<div>\n:::note\n:::\n</div>\n\n:::\nafter\n";
    let html_in_div = render_with(&parse_with(src_html, &options), &options);
    assert_eq!(
        html_in_div,
        "<div class=\"note\">\n<div>\n:::note\n:::\n</div>\n</div>\n<p>after</p>\n"
    );

    // 4. Inner `:::note` inside a blockquote whose `>` stops before `:::`.
    let src_quote = ":::note\n> :::note\n> inner\n:::\nafter\n";
    let html_quote = render_with(&parse_with(src_quote, &options), &options);
    assert!(
        html_quote.ends_with("</div>\n<p>after</p>\n"),
        "outer container failed to close after quoted inner container: {html_quote}"
    );
}

#[test]
fn multiline_off_unwrap_preserves_exact_delimiter_runs_and_spans() {
    let toml = r#"
[extension]
name = "hl-no-ml"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "hl"
container = true
inline_text = true

[[inline_span]]
kind = "hl"
open = "=="
close = "=="
multiline = false
html = "<mark>{children}</mark>"
"#;
    let ext = load_decl(toml).expect("valid inline span manifest");
    let mut options = Options::new();
    options.extension(ext);

    // Long 4-byte delimiter runs crossing a soft break.
    let src = "====a\nb====\n";
    let doc = parse_with(src, &options);
    let html = render_with(&doc, &options);
    assert_eq!(html, "<p>====a\nb====</p>\n");

    let para = doc.arena.children(doc.root)[0];
    let kids = doc.arena.children(para);
    let first = kids[0];
    let last = *kids.last().unwrap();
    assert_eq!(doc.arena.kind(first), &Node::Text("====".into()));
    assert_eq!(doc.arena.span(first), Span::new(0, 4));
    assert_eq!(doc.arena.kind(last), &Node::Text("====".into()));
    assert_eq!(doc.arena.span(last), Span::new(7, 11));

    // Escaped characters + both hard break forms (`  \n` and `\\\n`) inside long runs.
    let src_hard = "===\\*a  \nb\\*===\n";
    let html_hard = render_with(&parse_with(src_hard, &options), &options);
    assert_eq!(html_hard, "<p>===*a<br />\nb*===</p>\n");

    let src_hard_sp = "====a  \nb====\n";
    let doc_hard_sp = parse_with(src_hard_sp, &options);
    assert_eq!(
        render_with(&doc_hard_sp, &options),
        "<p>====a<br />\nb====</p>\n"
    );
    let para_sp = doc_hard_sp.arena.children(doc_hard_sp.root)[0];
    let kids_sp = doc_hard_sp.arena.children(para_sp);
    assert_eq!(doc_hard_sp.arena.span(kids_sp[0]), Span::new(0, 4));
    assert_eq!(
        doc_hard_sp.arena.span(*kids_sp.last().unwrap()),
        Span::new(9, 13)
    );

    let src_hard_bs = "====a\\\nb====\n";
    let doc_hard_bs = parse_with(src_hard_bs, &options);
    assert_eq!(
        render_with(&doc_hard_bs, &options),
        "<p>====a<br />\nb====</p>\n"
    );
    let para_bs = doc_hard_bs.arena.children(doc_hard_bs.root)[0];
    let kids_bs = doc_hard_bs.arena.children(para_bs);
    assert_eq!(doc_hard_bs.arena.span(kids_bs[0]), Span::new(0, 4));
    assert_eq!(
        doc_hard_bs.arena.span(*kids_bs.last().unwrap()),
        Span::new(8, 12)
    );

    // Synthetic empty spans on a multiline=false extension node preserve
    // `Span::empty` rather than fabricating out-of-provenance offsets.
    {
        use std::sync::Arc;
        use zmark_core::extension::{ExtNode, Extension, Name, TreeCtx};

        struct SyntheticSpanInjector;
        impl Extension for SyntheticSpanInjector {
            fn name(&self) -> &'static str {
                "synthetic-span-injector"
            }
            fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
                let para = ctx.arena.children(ctx.root)[0];
                let a = ctx.arena.alloc(Node::Text("a".into()), Span::empty(0));
                let br = ctx.arena.alloc(Node::SoftBreak, Span::empty(0));
                let b = ctx.arena.alloc(Node::Text("b".into()), Span::empty(0));
                let ext_node = ctx.arena.alloc(
                    Node::Extension(Box::new(ExtNode {
                        kind: Name::from_static("hl"),
                        attrs: Vec::new(),
                    })),
                    Span::empty(0),
                );
                ctx.arena.set_children(ext_node, vec![a, br, b]);
                ctx.arena.set_children(para, vec![ext_node]);
            }
        }

        let mut syn_opts = Options::new();
        syn_opts.extension(Arc::new(SyntheticSpanInjector));
        syn_opts.extension(load_decl(toml).expect("valid inline span manifest"));
        let syn_doc = parse_with("placeholder\n", &syn_opts);
        assert_eq!(render_with(&syn_doc, &syn_opts), "<p>==a\nb==</p>\n");
        let syn_para = syn_doc.arena.children(syn_doc.root)[0];
        let syn_kids = syn_doc.arena.children(syn_para);
        assert_eq!(syn_doc.arena.span(syn_kids[0]), Span::empty(0));
        assert_eq!(
            syn_doc.arena.span(*syn_kids.last().unwrap()),
            Span::empty(0)
        );

        // Unsupported asymmetric (`==`/`++`, `==`/`=+`) and mixed-byte (`=+`/`=+`)
        // rules must NEVER be unwrapped by `unwrap_violations` — neither when
        // alone in a manifest (early-return guard) nor when paired with a
        // supported symmetric `multiline = false` rule in the same manifest
        // (rule-lookup guard).
        for (name, open, close) in [
            ("syn-asym-plus", "==", "++"),
            ("syn-asym-eqplus", "==", "=+"),
            ("syn-mixed-eqplus", "=+", "=+"),
        ] {
            for with_supported_sibling in [false, true] {
                let sibling = if with_supported_sibling {
                    "\n[[kinds]]\nkind = \"other\"\ncontainer = true\ninline_text = true\n\n[[inline_span]]\nkind = \"other\"\nopen = \"^^\"\nclose = \"^^\"\nmultiline = false\nhtml = \"<sup>{children}</sup>\"\n"
                } else {
                    ""
                };
                let unsup_toml = format!(
                    r#"[extension]
name = "{name}-{with_supported_sibling}"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "hl"
container = true
inline_text = true

[[inline_span]]
kind = "hl"
open = "{open}"
close = "{close}"
multiline = false
html = "<mark>{{children}}</mark>"
{sibling}"#
                );
                let mut opts = Options::new();
                opts.extension(Arc::new(SyntheticSpanInjector));
                opts.extension(load_decl(&unsup_toml).expect("valid unsupported span manifest"));
                let doc = parse_with("placeholder\n", &opts);
                let para = doc.arena.children(doc.root)[0];
                let kids = doc.arena.children(para);
                assert_eq!(
                    kids.len(),
                    1,
                    "injected unsupported node ({name}, sibling={with_supported_sibling}) must remain intact instead of unwrapping"
                );
                assert!(
                    matches!(doc.arena.kind(kids[0]), Node::Extension(ext) if ext.kind.as_str() == "hl"),
                    "injected unsupported node ({name}, sibling={with_supported_sibling}) must remain Node::Extension(\"hl\")"
                );
                assert_eq!(
                    render_with(&doc, &opts),
                    "<p><mark>a\nb</mark></p>\n",
                    "injected unsupported node ({name}, sibling={with_supported_sibling}) must not fabricate delimiters"
                );
            }
        }
    }

    // Asymmetric declarations (`open = "=="`, `close = "++"` and `close = "=+"`):
    // accepted by the 1.0 manifest schema for compatibility, never register
    // triggers, stay literal on `====a\nb====` and `==ab++`/`==ab=+`, and never
    // fabricate closing delimiters.
    for (name, close) in [("asym-no-ml", "++"), ("asym-same-first", "=+")] {
        let asym_toml = format!(
            r#"[extension]
name = "{name}"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "hl"
container = true
inline_text = true

[[inline_span]]
kind = "hl"
open = "=="
close = "{close}"
multiline = false
html = "<mark>{{children}}</mark>"
"#
        );
        let asym_ext = load_decl(&asym_toml).expect("valid asymmetric manifest");
        let mut asym_options = Options::new();
        asym_options.extension(asym_ext);
        assert_eq!(
            render_with(&parse_with("====a\nb====\n", &asym_options), &asym_options),
            "<p>====a\nb====</p>\n",
            "asymmetric rule {name} must not self-close or fabricate {close}"
        );
        let pos_input = format!("==ab{close}\n");
        let pos_expected = format!("<p>==ab{close}</p>\n");
        assert_eq!(
            render_with(&parse_with(&pos_input, &asym_options), &asym_options),
            pos_expected,
            "asymmetric rule {name} stays literal"
        );
    }
}

#[test]
fn stateful_child_extension_continues_once_per_line() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use zmark_core::extension::{
        BlockContinueCtx, BlockStartCtx, ContinueOutcome, Extension, KindDecl, RenderedChild,
    };

    struct StatefulInner {
        continue_calls: Arc<AtomicUsize>,
    }

    impl Extension for StatefulInner {
        fn name(&self) -> &'static str {
            "stateful-inner"
        }
        fn kinds(&self) -> Vec<KindDecl> {
            vec![KindDecl {
                kind: "stateful".to_owned(),
                container: false,
                inline_text: false,
                attrs: Vec::new(),
            }]
        }
        fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
            if ctx.line().starts_with(b"@@@") {
                let _ = ctx.open_extension("stateful", Box::new(0usize));
            }
        }
        fn try_continue(&self, ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
            self.continue_calls.fetch_add(1, Ordering::SeqCst);
            let lines = ctx.state::<usize>().expect("usize state");
            *lines += 1;
            if ctx.line().starts_with(b"@@@") {
                ContinueOutcome::CloseAndConsume
            } else {
                let cols = ctx.indent() + ctx.line().len();
                ctx.consume_cols(cols);
                ContinueOutcome::Continue
            }
        }
        fn render(
            &self,
            node: &zmark_core::extension::ExtNode,
            _children: &[RenderedChild<'_>],
            out: &mut String,
        ) {
            if node.kind.as_str() == "stateful" {
                out.push_str("<div class=\"stateful\">ok</div>\n");
            }
        }
    }

    let toml = r#"
[extension]
name = "note-box"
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
    let ext = load_decl(toml).expect("valid block container manifest");
    let calls = Arc::new(AtomicUsize::new(0));
    let mut options = Options::new();
    options.extension(ext);
    options.extension(Arc::new(StatefulInner {
        continue_calls: Arc::clone(&calls),
    }));

    // While StatefulInner is open, `:::` is consumed by StatefulInner and `@@@`
    // closes it; then outer `:::` closes the outer note container.
    // `try_continue` must execute EXACTLY twice (once per line), never re-run
    // by lookahead.
    let src = ":::note\n@@@\n:::\n@@@\n:::\nafter\n";
    let html = render_with(&parse_with(src, &options), &options);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "stateful child try_continue must execute once per line without lookahead"
    );
    assert_eq!(
        html,
        "<div class=\"note\">\n<div class=\"stateful\">ok</div>\n</div>\n<p>after</p>\n"
    );
}

#[test]
fn symmetric_math_neighbors_checked_at_exact_boundaries() {
    let toml = r#"
[extension]
name = "sym-math"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "m"
container = true
inline_text = true

[[inline_span]]
kind = "m"
open = "$"
close = "$"
math = true
html = "<mark>{children}</mark>"
"#;
    let ext = load_decl(toml).expect("valid symmetric math manifest");
    let mut options = Options::new();
    options.extension(ext);

    assert_eq!(
        render_with(&parse_with("$5$\n", &options), &options),
        "<p>$5$</p>\n"
    );
    assert_eq!(
        render_with(&parse_with("5$x$\n", &options), &options),
        "<p>5$x$</p>\n"
    );
    assert_eq!(
        render_with(&parse_with("5a$x$\n", &options), &options),
        "<p>5a<mark>x</mark></p>\n"
    );
}

#[test]
fn asymmetric_declarations_never_steal_core_or_extension_syntax() {
    // Unsupported asymmetric (`open != close`) declarations must never register
    // closing triggers or steal core CommonMark / later extension delimiters.
    let asym_toml = r#"
[extension]
name = "asym-non-interfere"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "a1"
container = true
inline_text = true

[[kinds]]
kind = "a2"
container = true
inline_text = true

[[kinds]]
kind = "a3"
container = true
inline_text = true

[[kinds]]
kind = "a4"
container = true
inline_text = true

[[kinds]]
kind = "a5"
container = true
inline_text = true

[[inline_span]]
kind = "a1"
open = "=="
close = "~~"
html = "<mark>{children}</mark>"

[[inline_span]]
kind = "a2"
open = "=="
close = "**"
html = "<mark>{children}</mark>"

[[inline_span]]
kind = "a3"
open = "=="
close = "&"
html = "<mark>{children}</mark>"

[[inline_span]]
kind = "a4"
open = "=="
close = "]"
html = "<mark>{children}</mark>"

[[inline_span]]
kind = "a5"
open = "=="
close = "»"
html = "<mark>{children}</mark>"
"#;
    // Register a later symmetric `~~` extension (mirroring built-in strikethrough).
    let strike_toml = r#"
[extension]
name = "later-strike"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "del"
container = true
inline_text = true

[[inline_span]]
kind = "del"
open = "~~"
close = "~~"
html = "<del>{children}</del>"
"#;
    let mut options = Options::new();
    options.extension(load_decl(asym_toml).expect("valid asymmetric manifest"));
    options.extension(load_decl(strike_toml).expect("valid symmetric strike manifest"));

    assert_eq!(
        render_with(&parse_with("~~x~~\n", &options), &options),
        "<p><del>x</del></p>\n"
    );
    assert_eq!(
        render_with(&parse_with("==a [~~x~~](u) b~~\n", &options), &options),
        "<p>==a <a href=\"u\"><del>x</del></a> b~~</p>\n"
    );
    assert_eq!(
        render_with(&parse_with("**bold** &copy; [a](u)\n", &options), &options),
        "<p><strong>bold</strong> © <a href=\"u\">a</a></p>\n"
    );
    assert_eq!(
        render_with(&parse_with("==a [**bold**](u) c**\n", &options), &options),
        "<p>==a <a href=\"u\"><strong>bold</strong></a> c**</p>\n"
    );
    assert_eq!(
        render_with(&parse_with("==a [x&copy;](u) b&\n", &options), &options),
        "<p>==a <a href=\"u\">x©</a> b&amp;</p>\n"
    );
    assert_eq!(
        render_with(&parse_with("==a [b](u) c]\n", &options), &options),
        "<p>==a <a href=\"u\">b</a> c]</p>\n"
    );

    // Two symmetric rules sharing a trigger byte (`===` before `==`): a
    // 2-byte run declined by `===` falls through cleanly to `==`.
    let shared_sym = r#"
[extension]
name = "shared-sym"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "triple"
container = true
inline_text = true

[[kinds]]
kind = "double"
container = true
inline_text = true

[[inline_span]]
kind = "triple"
open = "==="
close = "==="
html = "<strong>{children}</strong>"

[[inline_span]]
kind = "double"
open = "=="
close = "=="
html = "<mark>{children}</mark>"
"#;
    let mut sym_opts = Options::new();
    sym_opts.extension(load_decl(shared_sym).expect("valid shared symmetric manifest"));
    assert_eq!(
        render_with(&parse_with("==ab== ===cd===\n", &sym_opts), &sym_opts),
        "<p><mark>ab</mark> <strong>cd</strong></p>\n"
    );
}

#[test]
fn symmetric_spans_scale_linearly_on_adversarial_inputs() {
    use std::time::Instant;
    type ScalingCase<'a> = (&'a str, &'a Options, fn(usize) -> String);

    let sym_ml_on = r#"
[extension]
name = "scale-sym-on"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "hl"
container = true
inline_text = true

[[inline_span]]
kind = "hl"
open = "=="
close = "=="
multiline = true
html = "<mark>{children}</mark>"
"#;
    let sym_ml_off = r#"
[extension]
name = "scale-sym-off"
version = "1.0"
format = "1.0"
description = "d"
license = "MIT"

[[kinds]]
kind = "hl"
container = true
inline_text = true

[[inline_span]]
kind = "hl"
open = "=="
close = "=="
multiline = false
html = "<mark>{children}</mark>"
"#;
    let mut opts_on = Options::new();
    opts_on.extension(load_decl(sym_ml_on).expect("valid sym on manifest"));
    let mut opts_off = Options::new();
    opts_off.extension(load_decl(sym_ml_off).expect("valid sym off manifest"));

    let measure = |input: &str, opts: &Options| -> f64 {
        let _ = render_with(&parse_with(input, opts), opts);
        let mut samples = [0.0f64; 5];
        for s in &mut samples {
            let t0 = Instant::now();
            let out = render_with(&parse_with(input, opts), opts);
            std::hint::black_box(out);
            *s = t0.elapsed().as_secs_f64();
        }
        samples.sort_by(f64::total_cmp);
        samples[2]
    };

    let families: [ScalingCase<'_>; 4] = [
        ("long-open-run", &opts_on, |n| {
            let mut s = "=".repeat(2 * n);
            s.push_str("x\n");
            s
        }),
        ("unrelated-delims-before-pairs", &opts_on, |n| {
            let mut s = "*a ".repeat(n);
            s.push_str(&"==b== ".repeat(n));
            s.push('\n');
            s
        }),
        ("links-with-two-pairs-ml-on", &opts_on, |n| {
            let mut s = "[==a== ==b==](u) ".repeat(n);
            s.push('\n');
            s
        }),
        ("links-with-two-pairs-ml-off", &opts_off, |n| {
            let mut s = "[==a== ==b==](u) ".repeat(n);
            s.push('\n');
            s
        }),
    ];

    for (name, opts, make_input) in families {
        let small = make_input(500);
        let large = make_input(5000);
        let t_small = measure(&small, opts).max(1e-6);
        let t_large = measure(&large, opts);
        let ratio = t_large / t_small;
        assert!(
            ratio < 25.0,
            "superlinear scaling for {name}: 10x input grew {ratio:.2}x (small={t_small:.6}s, large={t_large:.6}s)"
        );
    }
}
