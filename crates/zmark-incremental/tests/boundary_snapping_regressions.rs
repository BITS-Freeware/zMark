//! Regression tests for incremental boundary snapping and diagnostics:
//! - Snap `candidate_old` AND `window_end_old` to line start for
//!   indented tail blocks, and handle CommonMark lone `\r` blank lines.
//! - Zero-length problems sitting directly on `prefix_end`,
//!   `window_end_old`, `0`, or `window_len` (including whole-block deletion).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use zmark_core::basic_html::render_with;
use zmark_core::extension::{BlockStartCtx, Extension, Incremental, Options, TreeCtx};
use zmark_core::node::Node;
use zmark_core::parser::parse_with;
use zmark_core::problems::Problem;
use zmark_core::span::Span;
use zmark_incremental::Editor;

fn assert_update_matches_full(options: &Options, old_src: &str, new_src: &str) {
    let editor = Editor::new(options.clone());
    let old_doc = parse_with(old_src, options);
    let fresh = parse_with(new_src, options);

    let (updated, _) = editor.update(&old_doc, old_src, new_src);
    assert_eq!(
        render_with(&updated, options),
        render_with(&fresh, options),
        "update HTML diverged from fresh parse"
    );
    assert_eq!(
        updated.problems, fresh.problems,
        "update problems diverged from fresh parse"
    );
    let updated_spans: Vec<Span> = updated
        .arena
        .children(updated.root)
        .iter()
        .map(|&id| updated.arena.span(id))
        .collect();
    let fresh_spans: Vec<Span> = fresh
        .arena
        .children(fresh.root)
        .iter()
        .map(|&id| fresh.arena.span(id))
        .collect();
    assert_eq!(updated_spans, fresh_spans, "update spans diverged");

    let (owned, _) = editor.update_owned(old_doc, old_src, new_src);
    assert_eq!(
        render_with(&owned, options),
        render_with(&fresh, options),
        "update_owned HTML diverged from fresh parse"
    );
    assert_eq!(
        owned.problems, fresh.problems,
        "update_owned problems diverged from fresh parse"
    );
    let owned_spans: Vec<Span> = owned
        .arena
        .children(owned.root)
        .iter()
        .map(|&id| owned.arena.span(id))
        .collect();
    assert_eq!(owned_spans, fresh_spans, "update_owned spans diverged");
}

/// Counts every line offered to `try_start` so tests can verify whether the
/// tail blocks were reused rather than reparsed.
struct LineCounter(Arc<AtomicUsize>);

impl Extension for LineCounter {
    fn name(&self) -> &str {
        "line_counter"
    }

    fn incremental(&self) -> Incremental {
        Incremental::BlockLocal
    }

    fn try_start(&self, _ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn indented_tail_block_snaps_boundary_and_reuses_tail() {
    let lines = Arc::new(AtomicUsize::new(0));
    let mut options = Options::new();
    options.extension(Arc::new(LineCounter(Arc::clone(&lines))));

    // Correctness reproducer: inserting a fourth space before `   # h2` turns
    // the heading into an indented code block. Previously, `candidate_old`
    // pointed at `#` (after spaces), so `ends_with_blank_line` saw `"   "` as
    // a blank line and silently reused the stale `Heading` node!
    assert_update_matches_full(&options, "p1\n\n   # h2\n", "p1\n\n    # h2\n");

    // Reuse check: editing `# h1` before an indented tail block `# h2` must
    // still snap both `candidate_old` and `window_end_old` to the line start
    // and reuse the tail with exact spans.
    let mut tail = String::from("   # h2\n");
    for i in 0..20 {
        tail.push_str(&format!("\n   tail para {i}\n"));
    }
    let old_src = format!("# h1\n\n{tail}");
    let new_src = format!("# h1x\n\n{tail}");

    assert_update_matches_full(&options, &old_src, &new_src);

    let editor = Editor::new(options.clone());
    let old_doc = parse_with(&old_src, &options);
    lines.store(0, Ordering::SeqCst);
    let (updated, _) = editor.update(&old_doc, &old_src, &new_src);
    let reparsed = lines.load(Ordering::SeqCst);
    assert!(
        reparsed <= 6,
        "expected indented tail block to close window early, reparsed {reparsed} lines"
    );
    let tail_id = updated.arena.children(updated.root)[1];
    assert_eq!(updated.arena.span(tail_id), Span::new(10, 14));
}

#[test]
fn lone_cr_blank_line_allows_incremental_reuse() {
    let lines = Arc::new(AtomicUsize::new(0));
    let mut options = Options::new();
    options.extension(Arc::new(LineCounter(Arc::clone(&lines))));

    let mut tail = String::from("   # h2\r");
    for i in 0..20 {
        tail.push_str(&format!("\r   tail para {i}\r"));
    }
    let old_src = format!("# h1\r\r{tail}");
    let new_src = format!("# h1x\r\r{tail}");

    assert_update_matches_full(&options, &old_src, &new_src);

    let editor = Editor::new(options.clone());
    let old_doc = parse_with(&old_src, &options);
    lines.store(0, Ordering::SeqCst);
    let _ = editor.update(&old_doc, &old_src, &new_src);
    let reparsed = lines.load(Ordering::SeqCst);
    assert!(
        reparsed <= 6,
        "expected lone-CR blank line to allow incremental reuse, reparsed {reparsed} lines"
    );
}

/// Block-local pass extension that emits a zero-length problem at the start of
/// every paragraph containing `"MARK"`.
struct ZeroLenProblemExt;

impl Extension for ZeroLenProblemExt {
    fn name(&self) -> &str {
        "zero_len_problem"
    }

    fn incremental(&self) -> Incremental {
        Incremental::BlockLocalPass
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        let blocks: Vec<_> = ctx.arena.children(ctx.root).to_vec();
        for id in blocks {
            if matches!(ctx.arena.kind(id), Node::Paragraph) {
                let span = ctx.arena.span(id);
                if let Some(text) = ctx.source.get(span.start..span.end) {
                    if text.contains("MARK") {
                        ctx.problems.push(Problem::new(
                            format!("mark at {}", span.start),
                            Span::new(span.start, span.start),
                        ));
                    }
                }
            }
        }
    }
}

#[test]
fn zero_length_problem_at_partition_boundary_does_not_duplicate_or_drop() {
    let mut options = Options::new();
    options.extension(Arc::new(ZeroLenProblemExt));

    // Case 1: zero-length problem sits directly on `prefix_end` (block 1 starts
    // at byte 7) and block 1 is deleted (`prefix_end == window_end_old` in new
    // coordinates, or problem at `prefix_end` / `window_end_old`).
    let old_src = "alpha\n\nMARK mid\n\nMARK tail\n";
    let new_src_del = "alpha\n\nMARK tail\n";
    assert_update_matches_full(&options, old_src, new_src_del);

    // Case 2: edit middle block while keeping zero-length problem at `window_end_old`
    // (start of `MARK tail`) and removing the one at `prefix_end` (`MARK mid`).
    let new_src_edit = "alpha\n\nchanged\n\nMARK tail\n";
    assert_update_matches_full(&options, old_src, new_src_edit);

    // Case 3: edit middle block from plain to `MARK`, creating a zero-length
    // problem at fragment offset 0 (`prefix_end`).
    let old_plain = "alpha\n\nplain\n\nMARK tail\n";
    let new_mark = "alpha\n\nMARK now\n\nMARK tail\n";
    assert_update_matches_full(&options, old_plain, new_mark);
}

#[test]
fn note_1m_mid_paragraph_edit_reuses_both_prefix_and_tail() {
    let mut options = Options::new();
    for name in ["gfm", "footnotes", "heading_identifiers"] {
        for ext in zmark_ext::by_name(name).expect("built-in name") {
            options.extension(ext);
        }
    }
    let mut out = String::with_capacity(1024 * 1024 + 4096);
    let mut index = 0usize;
    while out.len() < 1024 * 1024 {
        out.push_str(&format!("## Topic {index}\n\n"));
        out.push_str(&format!(
            "A short note about topic {index} and its parts.[^t{index}]\n\n"
        ));
        out.push_str("It keeps *one* thought per line, as notes do.\n\n");
        out.push_str("- the first point to make\n- the second point to make\n\n");
        out.push_str(&format!("Typing happens here {index}, at the end.\n\n"));
        out.push_str("> A quoted line from elsewhere.\n\n");
        out.push_str("Another line with `some code` in it.\n\n");
        out.push_str("A last line, ~~struck~~ through for now.\n\n");
        out.push_str(&format!("[^t{index}]: The footnote for topic {index}.\n\n"));
        index += 1;
    }
    let mid = index / 2;
    let target = format!("Typing happens here {mid}, at the end.");
    let pos = out.find(&target).expect("mid line") + target.len() - 2;
    let mut edited = out.clone();
    edited.replace_range(pos..pos + 1, "x");

    let editor = Editor::new(options.clone());
    let previous = parse_with(&out, &options);
    let prev_children = previous.arena.children(previous.root);
    let first_id = *prev_children.first().expect("first block");
    let last_id = *prev_children.last().expect("last block");

    let (updated, changed) = editor.update_owned(previous, &out, &edited);
    let new_children = updated.arena.children(updated.root);
    assert_eq!(changed.len(), 1);
    assert!(
        changed[0].start > edited.len() / 4 && changed[0].end == edited.len(),
        "unexpected changed span: {changed:?}"
    );
    assert_eq!(new_children.first(), Some(&first_id));
    assert_eq!(new_children.last(), Some(&last_id));
    assert_eq!(
        render_with(&updated, &options),
        render_with(&parse_with(&edited, &options), &options)
    );
}
