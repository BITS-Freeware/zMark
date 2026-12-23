//! The differential corpus with extensions registered (decision 0050):
//! every update under every block-local option set must be
//! value-identical to a full parse of the new source. The sweep edits
//! a set of seed documents at every line — inserting syntax that opens
//! or closes blocks, deleting lines, retyping them — and compares each
//! result node for node, so a window that stops while a block is still
//! open, or a pass that runs over the wrong tree, shows up as a
//! mismatch.

use std::sync::Arc;
use zmark_core::debug::print as dump_tree;
use zmark_core::extension::{Extension, Incremental, Options, TreeCtx};
use zmark_core::node::Node;
use zmark_core::parser::{Document, parse_document, parse_with};
use zmark_core::span::Span;
use zmark_incremental::Editor;

/// The lockstep comparison of `tests/differential.rs`: tree dump,
/// kinds, attributes, ownership, children, definitions and problems.
fn assert_same(actual: &Document<'_>, expected: &Document<'_>, context: &str) {
    assert_eq!(
        dump_tree(&actual.arena, actual.root),
        dump_tree(&expected.arena, expected.root),
        "incremental tree differs from the full parse's tree: {context}"
    );
    let mut stack = vec![(actual.root, expected.root)];
    while let Some((a, e)) = stack.pop() {
        assert_eq!(actual.arena.kind(a), expected.arena.kind(e), "{context}");
        assert_eq!(
            actual.arena.attrs(a),
            expected.arena.attrs(e),
            "attributes: {context}"
        );
        assert_eq!(
            actual.arena.extension_of(a),
            expected.arena.extension_of(e),
            "ownership: {context}"
        );
        let a_kids = actual.arena.children(a);
        let e_kids = expected.arena.children(e);
        assert_eq!(a_kids.len(), e_kids.len(), "{context}");
        stack.extend(a_kids.iter().copied().zip(e_kids.iter().copied()));
    }
    assert_eq!(actual.defs, expected.defs, "definitions: {context}");
    assert_eq!(
        actual.link_defs, expected.link_defs,
        "definition maps: {context}"
    );
    assert_eq!(actual.problems, expected.problems, "problems: {context}");
}

/// Options holding the named built-ins, in order.
fn options(names: &[&str]) -> Options {
    let mut options = Options::new();
    for name in names {
        for extension in zmark_ext::by_name(name).expect("a built-in name") {
            options.extension(extension);
        }
    }
    options
}

/// The option sets the sweep runs under: every block-local built-in
/// alone, the GFM bundle, and the editor set with both pass kinds.
fn option_sets() -> Vec<(&'static str, Options)> {
    let mut sets: Vec<(&'static str, Options)> = [
        "tables",
        "strikethrough",
        "autolink",
        "tasklist",
        "tagfilter",
        "front_matter",
        "heading_identifiers",
        "description_lists",
        "math",
        "wiki_links",
        "highlight",
        "footnotes",
        "gfm",
        "all",
    ]
    .iter()
    .map(|name| (*name, options(&[name])))
    .collect();
    // The nesting limit (decision 0054): a fragment parse counts
    // containers the way a full parse does.
    let mut nested = Options::new();
    nested.max_nesting(1);
    sets.push(("nesting 1", nested));
    let mut nested_gfm = options(&["gfm", "description_lists"]);
    nested_gfm.max_nesting(2);
    sets.push(("gfm nesting 2", nested_gfm));
    sets.push((
        "editor",
        options(&[
            "front_matter",
            "gfm",
            "math",
            "wiki_links",
            "highlight",
            "heading_identifiers",
            "description_lists",
        ]),
    ));
    // Footnotes with a whole-tree pass after them, the order the
    // `all` bundle registers.
    sets.push((
        "footnotes then heading identifiers",
        options(&[
            "gfm",
            "footnotes",
            "heading_identifiers",
            "description_lists",
        ]),
    ));
    sets
}

/// Seed documents: each mixes the constructs whose continuation rules
/// matter to the window choice.
const SEEDS: &[&str] = &[
    "# Intro\n\nSome text with ~~strike~~ and ==mark==.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nAfter the table.\n\n# Intro\n\nLast words.\n",
    "---\ntitle: Notes\n---\n\nSee [[Home Page]] and $x^2$.\n\n$$\ny = mx + b\n$$\n\nTerm\n: Definition\n\nTail paragraph.\n",
    "- [ ] task one\n- [x] task two\n\nVisit www.example.com or mail alice@example.com.\n\n```rust\nlet a = 1;\n```\n\n<div>\nhtml\n</div>\n\nEnd.\n",
    "Para one.\n\n> quote\n> more\n\n    indented code\n\n1. first\n2. second\n\n## Heading\n\nClosing text.\n",
    "Alpha\n\nBeta\n\nGamma\n\nDelta\n\nEpsilon\n",
    "> > deep\n> > more\n\n- a\n  - b\n    - c\n\nTerm\n: > nested\n\nEnd.\n",
    "# Notes [^b]\n\nFirst[^a] and second[^b].\n\n[^a]: Alpha.\n\n    More alpha[^b].\n\n> [^b]: Beta.\n\nThird[^c] and again[^a].\n\n[^c]: Gamma.\n\nLast.\n",
    "Broken[^x] here.\n\n- item[^y]\n\n  [^y]: In a list.\n\n[^z]: Unused.\n\n[^y]: Overwrites.\n\nTail.\n",
];

/// Lines the sweep inserts: each opens, closes or continues a block,
/// or carries inline syntax a block-local extension handles.
const SNIPPETS: &[&str] = &[
    "```",
    "~~~",
    "$$",
    "<!--",
    "-->",
    "<div>",
    "---",
    "    indented",
    "- item",
    "1. item",
    "> quote",
    "| x | y |",
    "|---|---|",
    ": definition",
    "# Intro",
    "Intro\n===",
    "[[Wiki]] ==hi== ~~no~~ $m$",
    "[ref]: /url",
    "[^1]: note",
    "[^a]: new alpha",
    "see[^c] and[^x]",
    "    indented[^a]",
    "www.example.org",
    "",
    "plain words",
];

/// Every edited version of `seed`: a snippet inserted before each
/// line, each line deleted, and each line retyped with a word added.
fn edits(seed: &str) -> Vec<String> {
    let lines: Vec<&str> = seed.split_inclusive('\n').collect();
    let mut out = Vec::new();
    for at in 0..=lines.len() {
        for snippet in SNIPPETS {
            let mut text = String::new();
            for line in &lines[..at] {
                text.push_str(line);
            }
            text.push_str(snippet);
            text.push('\n');
            for line in &lines[at..] {
                text.push_str(line);
            }
            out.push(text);
        }
    }
    for at in 0..lines.len() {
        let mut deleted = String::new();
        let mut retyped = String::new();
        for (index, line) in lines.iter().enumerate() {
            if index != at {
                deleted.push_str(line);
            }
            if index == at {
                retyped.push_str(line.trim_end_matches('\n'));
                retyped.push_str(" edited\n");
            } else {
                retyped.push_str(line);
            }
        }
        out.push(deleted);
        out.push(retyped);
    }
    out
}

#[test]
fn every_single_edit_matches_a_full_parse_under_every_option_set() {
    let mut fast = 0usize;
    let mut total = 0usize;
    for (name, options) in option_sets() {
        let editor = Editor::new(options.clone());
        for seed in SEEDS {
            let previous = parse_with(seed, &options);
            for new in edits(seed) {
                let (document, changed) = editor.update(&previous, seed, &new);
                let context = format!("options {name}, old {seed:?}, new {new:?}");
                assert_same(&document, &parse_with(&new, &options), &context);
                // The owned update gives the same document and report.
                let (owned, owned_changed) =
                    editor.update_owned(parse_with(seed, &options), seed, &new);
                assert_same(&owned, &document, &format!("owned, {context}"));
                assert_eq!(owned_changed, changed, "owned report: {context}");
                total += 1;
                if changed != vec![Span::new(0, new.len())] {
                    fast += 1;
                }
            }
        }
    }
    // The sweep must exercise the fast path, not only the fallback.
    println!("{fast} of {total} updates ran incrementally");
    assert!(
        fast * 3 > total,
        "only {fast} of {total} updates ran incrementally"
    );
}

#[test]
fn an_edit_chain_matches_at_every_step_under_every_option_set() {
    for (name, options) in option_sets() {
        let editor = Editor::new(options.clone());
        for seed in SEEDS {
            // Each step applies the next edit of the previous step's
            // source, so the previous document is always an update's
            // own output.
            let mut sources = vec![(*seed).to_owned()];
            for step in 0..24 {
                let next = edits(sources.last().expect("nonempty"));
                let pick = (step * 7919) % next.len();
                sources.push(next[pick].clone());
            }
            // The owned chain runs beside the copying one: its arena
            // keeps released ids and window nodes out of document
            // order, and compacts along the way.
            let mut previous = parse_with(&sources[0], &options);
            let mut owned = parse_with(&sources[0], &options);
            for pair in sources.windows(2) {
                let (document, changed) = editor.update(&previous, &pair[0], &pair[1]);
                let context = format!("options {name}, old {:?}, new {:?}", pair[0], pair[1]);
                assert_same(&document, &parse_with(&pair[1], &options), &context);
                let (next, owned_changed) = editor.update_owned(owned, &pair[0], &pair[1]);
                assert_same(&next, &document, &format!("owned chain, {context}"));
                assert_eq!(owned_changed, changed, "owned chain report: {context}");
                owned = next;
                previous = document;
            }
        }
    }
}

#[test]
fn a_gfm_edit_after_a_table_reuses_the_prefix() {
    let old = "# Title\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nfirst\n\nsecond\n";
    let new = "# Title\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nfirst\n\nSECOND\n";
    let options = options(&["gfm"]);
    let editor = Editor::new(options.clone());
    let previous = parse_with(old, &options);
    let (document, changed) = editor.update(&previous, old, new);
    assert_same(&document, &parse_with(new, &options), "gfm after a table");
    assert_eq!(
        changed,
        vec![Span::new(new.find("SECOND").unwrap(), new.len())]
    );
}

#[test]
fn a_new_duplicate_heading_renumbers_the_later_one() {
    let old = "# Intro\n\ntext\n\n# Other\n\n# Intro\n";
    let new = "# Intro\n\ntext\n\n# Intro\n\n# Intro\n";
    let options = options(&["heading_identifiers"]);
    let editor = Editor::new(options.clone());
    let previous = parse_with(old, &options);
    let (document, changed) = editor.update(&previous, old, new);
    assert_same(&document, &parse_with(new, &options), "duplicate heading");
    // The prefix heading keeps its slug; the report starts at the
    // reparsed heading.
    assert_eq!(changed[0].start, new.find("# Intro\n\n# Intro").unwrap());
}

#[test]
fn front_matter_edits_take_the_full_parse() {
    let old = "---\ntitle: a\n---\n\nbody\n";
    let new = "---\ntitle: b\n---\n\nbody\n";
    let options = options(&["front_matter"]);
    let editor = Editor::new(options.clone());
    let previous = parse_with(old, &options);
    let (document, changed) = editor.update(&previous, old, new);
    assert_same(&document, &parse_with(new, &options), "front matter edit");
    assert_eq!(changed, vec![Span::new(0, new.len())]);
}

#[test]
fn a_closer_typed_later_in_the_document_takes_the_full_parse() {
    // No prologue was claimed (no closer), and the edit adds the
    // closer far from the window's start: the whole start becomes a
    // prologue.
    let old = "---\ntitle\n\nbody\n";
    let new = "---\ntitle\n\nbody\n---\n";
    let options = options(&["front_matter"]);
    let editor = Editor::new(options.clone());
    let previous = parse_with(old, &options);
    let (document, _) = editor.update(&previous, old, new);
    assert_same(&document, &parse_with(new, &options), "late closer");
}

#[test]
fn a_body_edit_after_a_prologue_runs_incrementally() {
    let old = "---\ntitle: a\n---\n\nfirst\n\nsecond\n";
    let new = "---\ntitle: a\n---\n\nfirst\n\nSECOND\n";
    let options = options(&["front_matter"]);
    let editor = Editor::new(options.clone());
    let previous = parse_with(old, &options);
    let (document, changed) = editor.update(&previous, old, new);
    assert_same(&document, &parse_with(new, &options), "body after prologue");
    assert!(changed[0].start > 0);
}

#[test]
fn a_footnote_document_updates_incrementally() {
    let old = "text[^1]\n\n[^1]: note\n\nafter\n";
    let new = "text[^1]\n\n[^1]: note\n\nAFTER\n";
    let options = options(&["footnotes"]);
    let editor = Editor::new(options.clone());
    let previous = parse_with(old, &options);
    let (document, changed) = editor.update(&previous, old, new);
    assert_same(&document, &parse_with(new, &options), "footnotes");
    // A definition may continue across a blank line, so the window
    // starts at it; the pass renumbered nothing before it.
    assert_eq!(
        changed,
        vec![Span::new(new.find("[^1]:").unwrap(), new.len())]
    );
}

#[test]
fn a_new_first_reference_renumbers_the_copied_ones() {
    let old = "intro\n\nmid\n\nlater[^b] and[^a]\n\nend\n\n[^a]: A.\n\n[^b]: B.\n";
    let new = "intro\n\nmid[^a]\n\nlater[^b] and[^a]\n\nend\n\n[^a]: A.\n\n[^b]: B.\n";
    let options = options(&["footnotes"]);
    let editor = Editor::new(options.clone());
    let previous = parse_with(old, &options);
    let (document, changed) = editor.update(&previous, old, new);
    assert_same(&document, &parse_with(new, &options), "renumbered");
    // The window is the edited paragraph; the copied tail renumbers.
    assert_eq!(
        changed,
        vec![Span::new(new.find("mid").unwrap(), new.len())]
    );
    let html = zmark_core::basic_html::render_with(&document, &options);
    assert!(html.contains("<li id=\"fn-a\">"), "{html}");
    assert!(html.find("fn-a\">").unwrap() < html.find("fn-b\">").unwrap());
}

#[test]
fn a_definition_typed_later_resolves_a_copied_reference() {
    // The copied first block held a broken reference, with its
    // problem; the new definition resolves it, and the problem goes.
    let old = "see[^n]\n\nmiddle\n\nend\n";
    let new = "see[^n]\n\nmiddle\n\n[^n]: now defined\n";
    let options = options(&["footnotes"]);
    let editor = Editor::new(options.clone());
    let previous = parse_with(old, &options);
    assert_eq!(previous.problems.len(), 1);
    let (document, changed) = editor.update(&previous, old, new);
    assert_same(&document, &parse_with(new, &options), "late definition");
    assert!(document.problems.is_empty());
    // The pass changed the copied first block.
    assert_eq!(changed, vec![Span::new(0, new.len())]);
}

/// A broken reference that stays broken: the footnote pass records
/// its problem again over the assembled document, as a document pass
/// may, and the update keeps its window.
#[test]
fn a_broken_reference_keeps_its_problem_and_the_window() {
    // kills: lib.rs `!plan.document_passes.contains(&index)` with the `!` deleted
    let old = "see[^n]\n\nmiddle\n\nend\n";
    let new = "see[^n]\n\nmiddle\n\nEND\n";
    let options = options(&["footnotes"]);
    let editor = Editor::new(options.clone());
    let previous = parse_with(old, &options);
    let (document, changed) = editor.update(&previous, old, new);
    assert_same(&document, &parse_with(new, &options), "still broken");
    assert_eq!(document.problems.len(), 1);
    assert_eq!(
        changed,
        vec![Span::new(new.find("END").unwrap(), new.len())]
    );
}

/// A whole-tree pass promises to record no problems. One that does
/// anyway cannot have its copied problems told from its new ones, so
/// the update takes the full parse rather than doubling them.
#[test]
fn a_whole_tree_pass_that_records_problems_takes_the_full_parse() {
    // kills: lib.rs `!plan.document_passes.contains(&index)` with the `!` deleted
    struct Noisy;
    impl Extension for Noisy {
        fn name(&self) -> &str {
            "noisy"
        }
        fn incremental(&self) -> zmark_core::extension::Incremental {
            zmark_core::extension::Incremental::WholeTreePass
        }
        fn post_process(&self, ctx: &mut zmark_core::extension::TreeCtx<'_, '_, '_, '_>) {
            ctx.problems.push(zmark_core::problems::Problem::new(
                "noisy".to_owned(),
                Span::new(0, 0),
            ));
        }
    }
    let mut options = Options::new();
    options.extension(Arc::new(Noisy));
    let old = "one\n\ntwo\n";
    let new = "one\n\nTWO\n";
    let editor = Editor::new(options.clone());
    let previous = parse_with(old, &options);
    let (document, changed) = editor.update(&previous, old, new);
    assert_same(&document, &parse_with(new, &options), "noisy");
    assert_eq!(document.problems.len(), 1);
    assert_eq!(changed, vec![Span::new(0, new.len())]);
}

#[test]
fn a_whole_tree_pass_before_footnotes_takes_the_full_parse() {
    // Heading identifiers would read the literal text the previous run
    // gave a broken reference in a copied heading.
    let old = "# Title[^x]\n\nbody\n\nend\n";
    let new = "# Title[^x]\n\nbody\n\nEND\n";
    let options = options(&["heading_identifiers", "footnotes"]);
    let editor = Editor::new(options.clone());
    let previous = parse_with(old, &options);
    let (document, changed) = editor.update(&previous, old, new);
    assert_same(&document, &parse_with(new, &options), "heading ids first");
    assert_eq!(changed, vec![Span::new(0, new.len())]);
}

/// A pass that runs over the window would see a different tree than
/// in a full parse when a whole-tree pass precedes it: such an order
/// takes the full parse.
#[test]
fn a_window_pass_after_a_whole_tree_pass_takes_the_full_parse() {
    let mut options = Options::new();
    options.extension(zmark_ext::heading_identifiers());
    options.extension(zmark_ext::autolink());
    let old = "# A\n\none\n\ntwo\n";
    let new = "# A\n\none\n\nTWO\n";
    let editor = Editor::new(options.clone());
    let previous = parse_with(old, &options);
    let (document, changed) = editor.update(&previous, old, new);
    assert_same(&document, &parse_with(new, &options), "pass order");
    assert_eq!(changed, vec![Span::new(0, new.len())]);
}

/// An extension that keeps the default declaration is never updated
/// incrementally.
#[test]
fn an_undeclared_extension_takes_the_full_parse() {
    struct Plain;
    impl Extension for Plain {
        fn name(&self) -> &str {
            "plain"
        }
    }
    let mut options = Options::new();
    options.extension(Arc::new(Plain));
    let old = "one\n\ntwo\n";
    let new = "one\n\nTWO\n";
    let editor = Editor::new(options.clone());
    let previous = parse_with(old, &options);
    let (document, changed) = editor.update(&previous, old, new);
    assert_same(&document, &parse_document(new), "undeclared");
    assert_eq!(changed, vec![Span::new(0, new.len())]);
}

/// A whole-tree pass that rewrites only an attribute of a block in the
/// unchanged prefix still moves the changed span back to that block.
#[test]
fn a_whole_tree_pass_that_changes_a_prefix_attribute_reports_it() {
    // kills: lib.rs first_changed_prefix_block `attrs != || extension_of !=` with `&&`
    struct Census;
    impl Extension for Census {
        fn name(&self) -> &str {
            "census"
        }
        fn incremental(&self) -> zmark_core::extension::Incremental {
            zmark_core::extension::Incremental::WholeTreePass
        }
        fn post_process(&self, ctx: &mut zmark_core::extension::TreeCtx<'_, '_, '_, '_>) {
            let blocks = ctx.arena.children(ctx.root).to_vec();
            if let Some(&first) = blocks.first() {
                let count = i64::try_from(blocks.len()).expect("a small count");
                ctx.arena.set_attr(
                    first,
                    "blocks",
                    zmark_core::extension::AttrValue::Int(count),
                );
            }
        }
    }
    let mut options = Options::new();
    options.extension(Arc::new(Census));
    let old = "one\n\ntwo\n";
    let new = "one\n\ntwo\n\nthree\n";
    let editor = Editor::new(options.clone());
    let previous = parse_with(old, &options);
    let (document, changed) = editor.update(&previous, old, new);
    assert_same(&document, &parse_with(new, &options), "census");
    assert_eq!(changed, vec![Span::new(0, new.len())]);
}

/// Heading identifiers behind a wrapper that counts how often the
/// update runs each of its passes.
struct CountedHeadings {
    inner: Arc<dyn Extension>,
    full: std::sync::atomic::AtomicUsize,
    window: std::sync::atomic::AtomicUsize,
}

impl CountedHeadings {
    fn new() -> Arc<CountedHeadings> {
        Arc::new(CountedHeadings {
            inner: zmark_ext::heading_identifiers(),
            full: std::sync::atomic::AtomicUsize::new(0),
            window: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    fn counts(&self) -> (usize, usize) {
        use std::sync::atomic::Ordering::SeqCst;
        (self.full.swap(0, SeqCst), self.window.swap(0, SeqCst))
    }
}

impl Extension for CountedHeadings {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn incremental(&self) -> zmark_core::extension::Incremental {
        self.inner.incremental()
    }

    fn post_process(&self, ctx: &mut zmark_core::extension::TreeCtx<'_, '_, '_, '_>) {
        self.full.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner.post_process(ctx);
    }

    fn post_process_window(&self, ctx: &mut zmark_core::extension::WindowCtx<'_, '_, '_>) -> bool {
        self.window
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner.post_process_window(ctx)
    }
}

#[test]
fn a_whole_tree_pass_settles_a_window_that_keeps_its_slugs() {
    let counted = CountedHeadings::new();
    let mut options = Options::new();
    options.extension(counted.clone());
    let old = "# Intro\n\nfirst\n\n# Intro\n\nmiddle text\n\n# Intro\n\nlast\n";
    let previous = parse_with(old, &options);
    assert_eq!(counted.counts(), (1, 0));
    let editor = Editor::new(options.clone());
    // Prose: the window holds no heading, and nothing runs in full.
    let new = old.replace("middle text", "middle words");
    let (document, changed) = editor.update(&previous, old, &new);
    assert_eq!(counted.counts(), (0, 1), "the window settled it");
    assert_same(&document, &parse_with(&new, &options), "prose edit");
    assert_eq!(changed[0].start, new.find("middle").unwrap());
    // A heading whose slug changes: the later duplicates renumber, so
    // the pass runs over the whole document.
    let renamed = old.replacen("# Intro\n\nmiddle", "# Other\n\nmiddle", 1);
    counted.counts();
    let (document, _) = editor.update(&previous, old, &renamed);
    assert_eq!(
        counted.counts(),
        (1, 1),
        "the window declined, the pass ran in full"
    );
    assert_same(
        &document,
        &parse_with(&renamed, &options),
        "renamed heading",
    );
}

/// Starts each paragraph's span one byte late, inside its first line.
struct LateSpans;

impl Extension for LateSpans {
    fn name(&self) -> &str {
        "late_spans"
    }

    fn incremental(&self) -> Incremental {
        Incremental::BlockLocalPass
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        let paragraphs: Vec<_> = ctx
            .arena
            .iter()
            .filter(|&id| matches!(ctx.arena.kind(id), Node::Paragraph))
            .collect();
        for id in paragraphs {
            let span = ctx.arena.span(id);
            let start = (span.start + 1).min(span.end);
            ctx.arena.set_span(id, Span::new(start, span.end));
        }
    }
}

/// A block's line may hold spaces and tabs before it, and nothing else:
/// the text in front of a block that starts inside its line belongs to
/// no block the planner knows.
#[test]
fn a_window_starts_at_a_line_with_indentation_alone_before_its_block() {
    let update = |options: &Options, old: &str, new: &str| {
        let previous = parse_with(old, options);
        let (document, changed) = Editor::new(options.clone()).update(&previous, old, new);
        assert_same(&document, &parse_with(new, options), new);
        changed
    };
    let plain = Options::new();
    for indent in ["  ", "    ", "\t", " \t"] {
        let old = format!("one\n\n{indent}two\n\nthree\n");
        let new = format!("one\n\n{indent}too\n\nthree\n");
        let changed = update(&plain, &old, &new);
        assert_eq!(changed.len(), 1);
        assert!(changed[0].start >= 5, "{indent:?} gave {changed:?}");
    }
    let mut late = Options::new();
    late.extension(Arc::new(LateSpans));
    let (old, new) = ("one\n\ntwo\n\nthree\n", "one\n\ntwa\n\nthree\n");
    assert_eq!(update(&late, old, new), [Span::new(0, new.len())]);
}
