//! The email pass visits only the blocks whose text holds an `@`
//! (decision 0085). Its output must be exactly the walk of the whole
//! tree's, which it still takes when an earlier pass changed the tree;
//! these tests force that walk and compare.

use std::sync::Arc;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{Extension, Options, TreeCtx};
use zmark_core::parser::parse_with;

const SPECS: &[&str] = &[
    include_str!("../../../spec/spec.txt"),
    include_str!("../spec/autolink.md"),
    include_str!("../spec/tables.md"),
    include_str!("../spec/footnotes.md"),
    include_str!("../spec/description_lists.md"),
    include_str!("../spec/smart_typography.md"),
    include_str!("../spec/wiki_links.md"),
    include_str!("../spec/highlight.md"),
    include_str!("../spec/math.md"),
    include_str!("../spec/strikethrough.md"),
    include_str!("../spec/tasklist.md"),
];

/// Addresses in every kind of leaf, and next to every construct that
/// ends a text run.
const EMAILS: &[&str] = &[
    "Write to alice@example.com or bob@example.com.\n",
    "# alice@example.com\n\nalice@example.com\n===\n",
    "| a | b |\n|---|---|\n| alice@example.com | *x*@example.com |\n",
    "- alice@example.com\n  > quoted bob@example.com\n",
    "*alice*@example.com and _a_@b.c and **x**@y.z\n",
    "alice&#64;example.com and alice\\@example.com\n",
    "[alice@example.com](/u) and ![bob@example.com](/i)\n",
    "<alice@example.com> and www.example.com/a@b and http://a@b.c\n",
    "`alice@example.com` then alice@example.com\n",
    "alice@example.com[^1]\n\n[^1]: bob@example.com\n",
    "[^a@example.com]\n",
    "\"alice@example.com\" -- bob@example.com...\n",
    "Term@example.com\n: carol@example.com\n",
    "[[alice@example.com]] and ==bob@example.com== and $a@b$\n",
    "~~alice@example.com~~ and - [ ] bob@example.com\n",
    "alice@example.com\n\n    code@example.com\n\nend@example.com\n",
];

/// A first pass that writes to the tree without changing what it
/// renders: the passes after it walk the whole tree.
struct Touch;

impl Extension for Touch {
    fn name(&self) -> &str {
        "touch"
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        let _ = ctx.arena.kind_mut(ctx.root);
    }
}

fn options(touch: bool, bundle: &str) -> Options {
    let mut options = Options::new();
    if touch {
        options.extension(Arc::new(Touch));
    }
    for extension in zmark_ext::by_name(bundle).expect("a bundle") {
        options.extension(extension);
    }
    options
}

#[test]
fn the_marked_blocks_find_what_the_whole_walk_finds() {
    let mut sources: Vec<String> = Vec::new();
    for spec in SPECS {
        sources.extend(
            zmark_spec_harness::parse(spec)
                .expect("the spec parses")
                .into_iter()
                .map(|example| example.markdown),
        );
    }
    sources.extend(EMAILS.iter().map(|source| (*source).to_owned()));
    let mut linked = 0usize;
    for bundle in ["gfm", "all"] {
        let marked = options(false, bundle);
        let walked = options(true, bundle);
        for source in &sources {
            let fast = render_with(&parse_with(source, &marked), &marked);
            let slow = render_with(&parse_with(source, &walked), &walked);
            assert_eq!(fast, slow, "{bundle}: {source:?}");
            linked += fast.matches("href=\"mailto:").count();
        }
    }
    // The comparison means something only where addresses link.
    assert!(linked > 40, "only {linked} addresses linked");
}

/// Footnotes registered before autolink write an unmatched reference
/// back as text, changing the tree before the email pass runs; the
/// address in that text still links.
#[test]
fn an_address_a_pass_before_writes_still_links() {
    let mut options = Options::new();
    options.extension(zmark_ext::footnotes());
    options.extension(zmark_ext::autolink());
    let html = render_with(&parse_with("[^a@example.com]\n", &options), &options);
    assert!(html.contains("href=\"mailto:a@example.com\""), "{html}");
}
