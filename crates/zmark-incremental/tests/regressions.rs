//! Regression tests for the bugs the property batteries found. The first
//! two are the arithmetic bugs the property battery
//! found on its first run (`tests/properties.rs`, seed 2026_1123):
//! both crashed inside `update_region` before the oracle could judge
//! the update, which is exactly the class of failure the corpus's
//! hand-written cases missed.

use zmark_core::parser::parse_document;
use zmark_incremental::Editor;

/// `hard_boundary` indexed `blocks[first - 1]` after only checking
/// `prefix_end == 0`: with leading blank lines the first block starts
/// after byte 0 while `first` is still 0, and the index underflowed
/// (subtraction overflow) instead of falling back. The update now
/// never indexes before the checkpoint and treats a first block
/// preceded by blank lines as an acceptable start.
#[test]
fn leading_blank_lines_before_the_first_block_do_not_panic() {
    let old = "\n\npara\n";
    let new = "\n\nparagraph\n";
    let editor = Editor::new(Default::default());
    let previous = parse_document(old);
    let (document, spans) = editor.update(&previous, old, new);
    assert_eq!(
        zmark_core::debug::print(&document.arena, document.root),
        zmark_core::debug::print(&parse_document(new).arena, document.root),
        "tree must match a full parse"
    );
    let _ = spans;
}

/// The prefix check sliced `old_source[..prefix_end]` on the claim
/// that the first changed block's start lies inside both sources.
/// Deleting the first paragraph of a two-paragraph document violates
/// the claim for the new source (its first block starts at 0), and
/// the slice panicked with an out-of-bounds index. The claim is now
/// checked, not assumed, and a violated claim takes the full parse.
#[test]
fn deleting_the_first_block_of_a_longer_document_does_not_panic() {
    let old = "first\n\nsecond\n";
    let new = "second\n";
    let editor = Editor::new(Default::default());
    let previous = parse_document(old);
    let (document, _) = editor.update(&previous, old, new);
    assert_eq!(
        zmark_core::debug::print(&document.arena, document.root),
        zmark_core::debug::print(&parse_document(new).arena, document.root),
        "tree must match a full parse"
    );
}

/// The minimal failing input of the slice panic (`blocks = ["", "*"]`,
/// delete kind): an empty first paragraph. Kept verbatim so the case
/// the shrinker found is pinned regardless of the generator's future
/// shape.
#[test]
fn deleting_an_empty_first_paragraph_does_not_panic() {
    let old = "\n\n*\n";
    let new = "*\n";
    let editor = Editor::new(Default::default());
    let previous = parse_document(old);
    let (document, _) = editor.update(&previous, old, new);
    assert_eq!(
        zmark_core::debug::print(&document.arena, document.root),
        zmark_core::debug::print(&parse_document(new).arena, document.root),
        "tree must match a full parse"
    );
}

/// The comparison every regression below makes: the update against a
/// full parse with the same options, tree and collections.
fn assert_update_matches(old: &str, new: &str, options: &zmark_core::extension::Options) {
    let editor = Editor::new(options.clone());
    let previous = zmark_core::parser::parse_with(old, options);
    let (document, _) = editor.update(&previous, old, new);
    let full = zmark_core::parser::parse_with(new, options);
    assert_eq!(
        zmark_core::debug::print(&document.arena, document.root),
        zmark_core::debug::print(&full.arena, full.root),
        "tree must match a full parse"
    );
    assert_eq!(document.problems, full.problems, "problems must match");
}

/// The editor option set the property battery runs under.
fn editor_options() -> zmark_core::extension::Options {
    let mut options = zmark_core::extension::Options::new();
    for name in [
        "front_matter",
        "gfm",
        "math",
        "wiki_links",
        "highlight",
        "heading_identifiers",
        "description_lists",
    ] {
        for extension in zmark_ext::by_name(name).expect("a built-in name") {
            options.extension(extension);
        }
    }
    options
}

/// Typing an opening fence (or `<!--`) mid-document left the fence
/// unclosed at the window's end: the window parsed alone closed it
/// there, the tail after it was copied as is, and the update kept
/// paragraphs a full parse swallows into the code block. The window
/// is now parsed with the next block's first line, which an open block
/// absorbs.
#[test]
fn an_unclosed_fence_typed_mid_document_swallows_the_tail() {
    let plain = zmark_core::extension::Options::new();
    assert_update_matches("a\n\nb\n\nc\n", "a\n\n```\nb\n\nc\n", &plain);
    assert_update_matches("a\n\nb\n\nc\n", "a\n\n<!--\nb\n\nc\n", &plain);
}

/// A dollar fence typed mid-document swallows the tail as a code fence
/// does, and its closing fence frees it again (decision 0107).
#[test]
fn an_unclosed_math_fence_swallows_the_tail_until_it_closes() {
    let options = editor_options();
    assert_update_matches("a\n\nb\n\nc\n", "a\n\n$$\nb\n\nc\n", &options);
    assert_update_matches("a\n\n$$\nb\n\nc\n", "a\n\n$$\nb\n$$\n\nc\n", &options);
    assert_update_matches("a\n\n$$\nb\n\nc\n", "a\n\n$$ d\nb\n\nc\n", &options);
    assert_update_matches("a $$ b\n$$\n\nc\n", "a b\n$$\n\nc\n", &options);
}

/// A block whose span starts after its line's indentation put the
/// window start mid-line: the fragment lost the indentation, and an
/// indented code block reparsed as a list.
#[test]
fn a_window_starts_at_its_first_line_start() {
    let plain = zmark_core::extension::Options::new();
    assert_update_matches("# \n =\n    *\n\n\n\n", "# \n    *\n\n\n\n", &plain);
}

/// A table converted from a paragraph with text before its header
/// row started at the paragraph's first byte, overlapping the kept
/// paragraph; the update mounted that paragraph and reparsed it again.
#[test]
fn a_table_after_kept_paragraph_text_does_not_overlap_it() {
    assert_update_matches("\n]\n$\n-|\n\n\n", "\n]\n-|\n\n\n", &editor_options());
}

/// A description item takes the paragraph before it as its term, even
/// across blank lines, so the paragraph before the window belongs to
/// the window's parse.
#[test]
fn a_description_item_takes_the_paragraph_before_the_window() {
    assert_update_matches(
        "~\n\n\n[\n: \n\n\n\n\n",
        "~\n\n\n: \n\n\n\n\n",
        &editor_options(),
    );
    assert_update_matches(
        "|\n\n[\n: \n```\n\n\n\n",
        "|\n\n[\n: \n```\n\n\n",
        &editor_options(),
    );
}

/// A description item joins the description list before it across
/// blank lines, which its first line alone cannot show: a window that
/// ends in an extension block cannot end there.
#[test]
fn a_description_item_after_the_window_joins_its_list() {
    let old = "# a\n\na\n\n\n\n_\n: \n";
    let new = "# a\n\na\n: z\n\n\n\n_\n: \n";
    assert_update_matches(old, new, &editor_options());
}

/// A front matter prologue takes one blank line after its closer into
/// itself: deleting the line after a prologue that had none grew it.
#[test]
fn a_prologue_grows_by_the_blank_line_an_edit_brings_up() {
    let old = "---\n```\n\n\n\n\n---\n[\n\n```\n";
    let new = "---\n```\n\n\n\n\n---\n\n```\n";
    assert_update_matches(old, new, &editor_options());
}

/// Every built-in extension, as the edit-sequence fuzz target's first
/// option set registers them.
fn all_options() -> zmark_core::extension::Options {
    let mut options = zmark_core::extension::Options::new();
    for extension in zmark_ext::by_name("all").expect("a built-in name") {
        options.extension(extension);
    }
    options
}

/// The prefix check compared `old_source[..prefix_end]` with
/// `new_source[..prefix_end]` as strings. `prefix_end` follows a line
/// ending in the old source, but in the new one it can fall inside a
/// character, and slicing there panicked. The prefixes are compared
/// as bytes now, and a candidate boundary inside a character is no
/// boundary. The sequence is the edit-sequence fuzz target's crash,
/// verbatim.
#[test]
fn a_prefix_end_inside_a_new_character_does_not_panic() {
    let sources = [
        "--| def |\n| -- |\n| ---| -- |\n| --- | --- |\n",
        "--| def |\n| --x\n\u{1}",
        " def |\n| --x\n\u{1}",
        "\n-\u{fffd}x\n\u{1}",
        "\u{fffd}x\n\u{1}",
        "\na: ",
    ];
    let options = all_options();
    for pair in sources.windows(2) {
        assert_update_matches(pair[0], pair[1], &options);
    }
}

/// A full parse skips a leading byte order mark and a fragment parse
/// does not, so an edit in the first block of a document that starts
/// with one (or gains or loses one) must not reparse a window from the
/// first byte.
#[test]
fn an_edit_near_a_leading_byte_order_mark_matches_a_full_parse() {
    let options = all_options();
    for (old, new) in [
        ("\u{feff}# a\n\nb\n", "\u{feff}# ab\n\nb\n"),
        ("\u{feff}# a\n\nb\n", "# a\n\nb\n"),
        ("# a\n\nb\n", "\u{feff}# a\n\nb\n"),
        ("\u{feff}a\n\nb\n", "\u{feff}- a\n\nb\n"),
    ] {
        assert_update_matches(old, new, &options);
        assert_update_matches(old, new, &zmark_core::extension::Options::new());
    }
}

/// An update copied the blocks it kept from the old tree with a
/// recursive walk, so a deeply nested block before the edit overflowed
/// the stack. The copy now runs on an explicit stack (decision 0063).
#[test]
fn a_deeply_nested_block_before_the_edit_is_copied_without_recursion() {
    let deep = format!("{}a\n\npara\n", "> ".repeat(50_000));
    let edited = deep.replace("para", "paragraph");
    let options = zmark_core::extension::Options::new();
    let editor = Editor::new(options.clone());
    let previous = zmark_core::parser::parse_with(&deep, &options);
    let (document, spans) = editor.update(&previous, &deep, &edited);
    let full = zmark_core::parser::parse_with(&edited, &options);
    assert_eq!(
        zmark_core::basic_html::render(&document),
        zmark_core::basic_html::render(&full),
        "the update must match a full parse"
    );
    assert_eq!(
        spans.len(),
        1,
        "only the edited paragraph changes, so the quote was copied"
    );
}

/// A document's reference links share a budget of expanded bytes, and
/// the links past it stay text. An update that kept the blocks resolved
/// under the previous budget would disagree with a full parse wherever
/// the budget decides differently: here deleting a paragraph shrinks
/// the document, and with it the budget, so a link the previous parse
/// resolved is text in the new one. The update takes the full parse
/// whenever the kept links might not fit, or the previous parse already
/// passed one over.
#[test]
fn an_update_agrees_with_a_full_parse_at_the_reference_expansion_limit() {
    let definition = format!("[a]: /{}\n\n", "u".repeat(1_023));
    let references = "[a]\n\n".repeat(110);
    let filler = format!("{}\n\n", "filler ".repeat(17_000));
    let editor = Editor::new(Default::default());
    let same_tree = |old: &str, new: &str| {
        let previous = parse_document(old);
        let (document, _) = editor.update(&previous, old, new);
        let full = parse_document(new);
        assert_eq!(
            zmark_core::debug::print(&document.arena, document.root),
            zmark_core::debug::print(&full.arena, full.root),
            "tree must match a full parse"
        );
        assert_eq!(document.problems, full.problems);
    };
    // The larger document resolves all 110 references; without the
    // filler only 97 fit the floor.
    let old = format!("{definition}{filler}{references}tail\n");
    let new = format!("{definition}{references}tail\n");
    assert!(old.len() > 110 * 1_024 && new.len() < 100_000);
    same_tree(&old, &new);
    // The previous parse passed references over; an edit that leaves
    // them alone still takes the full parse.
    let edited = format!("{definition}{references}tail end\n");
    same_tree(&new, &edited);
    // And back up: the budget grows, and the links resolve again.
    same_tree(&new, &old);
}

/// When an extension latches a parse error during an
/// incremental fragment parse or pass, both `update` and `update_owned`
/// must fall back to a full parse so the tree, changed spans, and
/// latched error agree with a fresh `parse_with`.
#[test]
fn incremental_falls_back_when_extension_latches_error() {
    use std::borrow::Cow;
    use std::sync::{Arc, Mutex};
    use zmark_core::extension::{Extension, Incremental, Options, TreeCtx};
    use zmark_core::node::Node;

    struct FailingPass {
        use_instance: bool,
        error: Arc<Mutex<Option<String>>>,
        origin: Option<Arc<Mutex<Option<String>>>>,
    }

    impl FailingPass {
        fn new(use_instance: bool) -> Self {
            Self {
                use_instance,
                error: Arc::new(Mutex::new(None)),
                origin: None,
            }
        }

        fn latch(&self, msg: &str) {
            for slot in std::iter::once(&self.error).chain(&self.origin) {
                slot.lock().unwrap().get_or_insert_with(|| msg.to_owned());
            }
        }
    }

    impl Extension for FailingPass {
        fn name(&self) -> &str {
            "tz-fail"
        }

        fn incremental(&self) -> Incremental {
            Incremental::BlockLocalPass
        }

        fn parse_instance(&self) -> Option<Arc<dyn Extension>> {
            if !self.use_instance {
                return None;
            }
            Some(Arc::new(Self {
                use_instance: true,
                error: Arc::new(Mutex::new(None)),
                origin: Some(Arc::clone(&self.error)),
            }))
        }

        fn take_error(&self) -> Option<String> {
            self.error.lock().unwrap().take()
        }

        fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
            // Mirror LIFO abort: hitting "fail" latches and stops before visiting "GMT".
            let mut stack = vec![ctx.root];
            while let Some(id) = stack.pop() {
                match ctx.arena.kind(id) {
                    Node::Text(text) => {
                        let s = text.to_string();
                        if s.contains("fail") {
                            self.latch("boom");
                            return;
                        }
                        if s.contains("GMT") {
                            ctx.arena
                                .set_kind(id, Node::Text(Cow::Owned(s.replace("GMT", "UTC"))));
                        }
                    }
                    _ => stack.extend(ctx.arena.children(id).iter().copied()),
                }
            }
        }
    }

    let before = "GMT\n\nplain\n\nok\n";
    let after = "GMT\n\nplain\n\nfail\n";

    for use_instance in [false, true] {
        let ext = Arc::new(FailingPass::new(use_instance));
        let mut options = Options::new();
        options.extension(ext.clone());
        let editor = Editor::new(options.clone());

        let fresh = zmark_core::parser::parse_with(after, &options);
        let fresh_html = zmark_core::basic_html::render_with(&fresh, &options);
        let fresh_err = ext.take_error();
        assert_eq!(fresh_err.as_deref(), Some("boom"));

        // Shared update
        let prev = zmark_core::parser::parse_with(before, &options);
        assert!(ext.take_error().is_none());
        let (updated, spans) = editor.update(&prev, before, after);
        assert_eq!(
            zmark_core::basic_html::render_with(&updated, &options),
            fresh_html,
            "update must match fresh parse (use_instance={use_instance})"
        );
        assert_eq!(
            spans,
            vec![zmark_core::span::Span::new(0, after.len())],
            "fallback must report whole document changed"
        );
        assert_eq!(ext.take_error().as_deref(), Some("boom"));

        // Owned update
        let prev_owned = zmark_core::parser::parse_with(before, &options);
        assert!(ext.take_error().is_none());
        let (owned, owned_spans) = editor.update_owned(prev_owned, before, after);
        assert_eq!(
            zmark_core::basic_html::render_with(&owned, &options),
            fresh_html,
            "update_owned must match fresh parse (use_instance={use_instance})"
        );
        assert_eq!(
            owned_spans,
            vec![zmark_core::span::Span::new(0, after.len())],
            "fallback must report whole document changed"
        );
        assert_eq!(ext.take_error().as_deref(), Some("boom"));
    }
}

/// Toggling a footnote definition label across many
/// `update_owned` edits must release discarded literal children and keep
/// arena size bounded instead of leaking detached nodes every cycle.
#[test]
fn owned_footnote_label_toggle_keeps_arena_bounded() {
    let mut options = zmark_core::extension::Options::new();
    for ext in zmark_ext::by_name("footnotes").expect("footnotes built-in") {
        options.extension(ext);
    }
    let editor = Editor::new(options.clone());

    let mut body = String::new();
    for i in 0..64 {
        body.push_str(&format!("Paragraph {i} cites [^n].\n\n"));
    }
    let resolved = format!("{body}[^n]: definition body A\n");
    let broken = format!("{body}[^m]: definition body A\n");

    let mut current_src = resolved.as_str();
    let mut doc = zmark_core::parser::parse_with(current_src, &options);
    let initial_len = doc.arena.len();

    for step in 0..512 {
        let next_src = if step % 2 == 0 {
            broken.as_str()
        } else {
            resolved.as_str()
        };
        let (next_doc, _) = editor.update_owned(doc, current_src, next_src);
        doc = next_doc;
        current_src = next_src;
    }

    assert!(
        doc.arena.len() <= initial_len * 3,
        "arena grew unboundedly: initial={initial_len}, after 512 toggles={}",
        doc.arena.len()
    );
    let fresh = zmark_core::parser::parse_with(current_src, &options);
    assert_eq!(
        zmark_core::basic_html::render_with(&doc, &options),
        zmark_core::basic_html::render_with(&fresh, &options)
    );
}
