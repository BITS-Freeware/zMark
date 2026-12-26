//! Instruction-count benchmarks counted with Valgrind's Callgrind.
//!
//! ## Scope disclosure
//! Callgrind counts deterministic retired instructions only: it does
//! **not** model out-of-order overlap, IPC, 3D V-Cache, 128-byte Apple
//! Silicon cache lines, Op-Cache alignment, or multi-core coherence.
//! CI uses this harness strictly to prevent instruction-count
//! regressions (enforced fail-closed by `tools/check_iai.py --strict`);
//! cross-ISA ABBA wall-clock timing and bare-metal PMU counters remain
//! mandatory for performance acceptance.
//!
//! ## Lanes
//! - **Default lane** (`cargo bench -p zmark-bench --bench iai`):
//!   preserves the original tree benchmarks (`spec_parse_to_html`,
//!   `corpus_parse_to_html`), adds `Session::to_html` (CommonMark and
//!   GFM, including a table-heavy workload), and adds a steady-state
//!   `note_1m` incremental edit whose initial parse runs in the argument
//!   setup outside Callgrind's counting window.
//! - **Native lane**
//!   (`cargo bench -p zmark-bench --bench iai --features simd,native-gfm,stage1`):
//!   exercises the SIMD / Stage-1 / native-GFM paths and asserts that
//!   the dispatch counters (`stage1_call_count`, `native_gfm_call_count`)
//!   prove the native fast paths actually ran.

// Comparison-glue file, not a published API; the argument expressions
// run outside valgrind's counting window, so corpus loading and initial
// incremental parsing are excluded from the measured instruction counts.
#![allow(missing_docs)]

use std::hint::black_box;
use std::path::Path;

use iai_callgrind::{library_benchmark, library_benchmark_group, main};
use zmark_core::Session;
use zmark_core::arena::NodeId;
use zmark_core::basic_html::render;
use zmark_core::extension::Options;
use zmark_core::parser::{Document, parse_document, parse_with};
use zmark_incremental::Editor;

const SPEC: &str = include_str!("../../../spec/spec.txt");

fn corpus_text() -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/corpus");
    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .expect("the benchmark corpus exists (see tools/gen_bench_corpus.py)")
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    entries.sort();
    let mut out = String::new();
    for path in entries {
        out.push_str(&std::fs::read_to_string(&path).expect("read corpus file"));
        out.push('\n');
    }
    out
}

fn tables_text() -> String {
    let mut out = String::with_capacity(64 * 1024);
    let mut idx = 0usize;
    while out.len() < 64 * 1024 {
        out.push_str(&format!("## Table {idx}\n\n"));
        out.push_str("| col_a | col_b | col_c | col_d |\n");
        out.push_str("| :--- | :---: | ---: | --- |\n");
        for row in 0..8 {
            out.push_str(&format!(
                "| row-{idx}-{row} | *val* `x` | ~~old~~ | https://example.com/{row} |\n"
            ));
        }
        out.push('\n');
        idx += 1;
    }
    out
}

#[cfg(all(feature = "simd", feature = "native-gfm", feature = "stage1"))]
fn lists_quotes_text() -> String {
    let mut out = String::with_capacity(64 * 1024);
    let mut idx = 0usize;
    while out.len() < 64 * 1024 {
        out.push_str(&format!("- item {idx} with *em* and **strong**\n"));
        out.push_str("  - nested bullet with `code` and [link](https://example.com)\n");
        out.push_str("> quoted remark with ~~strike~~ and www.example.com\n>\n");
        out.push_str("> second line of quote\n\n");
        idx += 1;
    }
    out
}

#[cfg(all(feature = "simd", feature = "native-gfm", feature = "stage1"))]
fn gfm_mark_100pct_text() -> String {
    let mut out = String::with_capacity(64 * 1024);
    let mut idx = 0usize;
    while out.len() < 64 * 1024 {
        out.push_str(&format!(
            "Line {idx}: ~~struck {idx}~~ visit https://example.com/{idx} and user{idx}@example.com with <script>x</script>.\n\n"
        ));
        idx += 1;
    }
    out
}

fn gfm_options() -> Options {
    let mut options = Options::new();
    for ext in zmark_ext::by_name("gfm").expect("the gfm bundle") {
        options.extension(ext);
    }
    options
}

struct IncrementalFixture {
    editor: &'static Editor,
    previous: Document<'static>,
    old_src: &'static str,
    new_src: &'static str,
    first_block_id: NodeId,
    last_block_id: NodeId,
}

fn build_note_1m_fixture() -> IncrementalFixture {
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

    // Each iai-callgrind benchmark runs in its own short-lived process;
    // leaking the static slices and `Editor` here lets the pre-parsed
    // `Document<'static>` be constructed strictly outside Callgrind's
    // counting window and avoids dropping `Editor` inside the timed body.
    let old_src: &'static str = Box::leak(out.into_boxed_str());
    let new_src: &'static str = Box::leak(edited.into_boxed_str());
    let previous = parse_with(old_src, &options);
    let root_children = previous.arena.children(previous.root);
    let first_block_id = *root_children.first().expect("non-empty doc");
    let last_block_id = *root_children.last().expect("non-empty doc");
    let editor: &'static Editor = Box::leak(Box::new(Editor::new(options)));
    IncrementalFixture {
        editor,
        previous,
        old_src,
        new_src,
        first_block_id,
        last_block_id,
    }
}

// ---------------------------------------------------------------------------
// Preserved baseline tree group (exact names match bench/iai-baseline.txt)
// ---------------------------------------------------------------------------

#[library_benchmark]
#[bench::spec()]
fn spec_parse_to_html() -> usize {
    black_box(render(&parse_document(SPEC)).len())
}

#[library_benchmark]
#[bench::corpus(corpus_text())]
fn corpus_parse_to_html(text: String) -> usize {
    black_box(render(&parse_document(&text)).len())
}

library_benchmark_group!(
    name = parse_to_html_group;
    benchmarks = spec_parse_to_html, corpus_parse_to_html
);

// ---------------------------------------------------------------------------
// Default lane: Session::to_html (CM + GFM) and steady-state incremental
// ---------------------------------------------------------------------------

#[library_benchmark]
#[bench::spec(Options::new())]
fn spec_session_to_html_cm(options: Options) -> usize {
    let mut session = Session::new();
    black_box(session.to_html(SPEC, &options).expect("fits").len())
}

#[library_benchmark]
#[bench::corpus((corpus_text(), Options::new()))]
fn corpus_session_to_html_cm((text, options): (String, Options)) -> usize {
    let mut session = Session::new();
    black_box(session.to_html(&text, &options).expect("fits").len())
}

#[library_benchmark]
#[bench::corpus((corpus_text(), gfm_options()))]
fn corpus_session_to_html_gfm((text, options): (String, Options)) -> usize {
    let mut session = Session::new();
    black_box(session.to_html(&text, &options).expect("fits").len())
}

#[library_benchmark]
#[bench::tables((tables_text(), gfm_options()))]
fn tables_session_to_html_gfm((text, options): (String, Options)) -> usize {
    let mut session = Session::new();
    black_box(session.to_html(&text, &options).expect("fits").len())
}

#[library_benchmark]
#[bench::note_1m(build_note_1m_fixture())]
fn note_1m_incremental_edit(fixture: IncrementalFixture) -> (Document<'static>, usize) {
    let (doc, changed) =
        fixture
            .editor
            .update_owned(fixture.previous, fixture.old_src, fixture.new_src);
    // Prove the update stayed incremental (both prefix and tail reused,
    // never falling back to a full 1 MiB reparse). `Editor::finish` always
    // reports `[Span::new(changed_from, new_src.len())]`, so a full-parse
    // fallback has `start == 0` and fresh `NodeId`s, whereas an incremental
    // mid-document edit starts near mid-document and preserves both the
    // first and last top-level block `NodeId`s in place. Returning `doc`
    // moves its drop outside Callgrind's instrumentation window.
    let children = doc.arena.children(doc.root);
    assert!(
        changed.len() == 1
            && changed[0].start > fixture.new_src.len() / 4
            && changed[0].end == fixture.new_src.len()
            && children.first() == Some(&fixture.first_block_id)
            && children.last() == Some(&fixture.last_block_id),
        "note_1m_incremental_edit fell back to full parse or reparsed tail: {changed:?}"
    );
    (black_box(doc), black_box(changed.len()))
}

library_benchmark_group!(
    name = session_and_incremental_group;
    benchmarks =
        spec_session_to_html_cm,
        corpus_session_to_html_cm,
        corpus_session_to_html_gfm,
        tables_session_to_html_gfm,
        note_1m_incremental_edit
);

// ---------------------------------------------------------------------------
// Native lane: simd + native-gfm + stage1 (with dispatch-counter assertions)
// ---------------------------------------------------------------------------

#[cfg(all(feature = "simd", feature = "native-gfm", feature = "stage1"))]
#[library_benchmark]
#[bench::spec(Options::new())]
fn spec_stage1_cm(options: Options) -> usize {
    let mut session = Session::new();
    let len = session.to_html(SPEC, &options).expect("fits").len();
    assert!(
        session.stage1_call_count() > 0,
        "spec_stage1_cm did not dispatch through stage1"
    );
    black_box(len)
}

#[cfg(all(feature = "simd", feature = "native-gfm", feature = "stage1"))]
#[library_benchmark]
#[bench::corpus((corpus_text(), gfm_options()))]
fn corpus_stage1_gfm((text, options): (String, Options)) -> usize {
    let mut session = Session::new();
    let len = session.to_html(&text, &options).expect("fits").len();
    assert!(
        session.stage1_call_count() > 0 && session.native_gfm_call_count() > 0,
        "corpus_stage1_gfm did not dispatch through stage1 + native-gfm"
    );
    black_box(len)
}

#[cfg(all(feature = "simd", feature = "native-gfm", feature = "stage1"))]
#[library_benchmark]
#[bench::tables((tables_text(), gfm_options()))]
fn tables_stage1_gfm((text, options): (String, Options)) -> usize {
    let mut session = Session::new();
    let len = session.to_html(&text, &options).expect("fits").len();
    assert!(
        session.stage1_call_count() > 0 && session.native_gfm_call_count() > 0,
        "tables_stage1_gfm did not dispatch through stage1 + native-gfm"
    );
    black_box(len)
}

#[cfg(all(feature = "simd", feature = "native-gfm", feature = "stage1"))]
#[library_benchmark]
#[bench::lists_quotes((lists_quotes_text(), Options::new()))]
fn lists_quotes_stage1_cm((text, options): (String, Options)) -> usize {
    let mut session = Session::new();
    let len = session.to_html(&text, &options).expect("fits").len();
    assert!(
        session.stage1_call_count() > 0,
        "lists_quotes_stage1_cm did not dispatch through stage1"
    );
    black_box(len)
}

#[cfg(all(feature = "simd", feature = "native-gfm", feature = "stage1"))]
#[library_benchmark]
#[bench::gfm_mark_100pct((gfm_mark_100pct_text(), gfm_options()))]
fn gfm_mark_100pct_stage1((text, options): (String, Options)) -> usize {
    let mut session = Session::new();
    let len = session.to_html(&text, &options).expect("fits").len();
    assert!(
        session.stage1_call_count() > 0 && session.native_gfm_call_count() > 0,
        "gfm_mark_100pct_stage1 did not dispatch through stage1 + native-gfm"
    );
    black_box(len)
}

#[cfg(all(feature = "simd", feature = "native-gfm", feature = "stage1"))]
library_benchmark_group!(
    name = native_stage1_group;
    benchmarks =
        spec_stage1_cm,
        corpus_stage1_gfm,
        tables_stage1_gfm,
        lists_quotes_stage1_cm,
        gfm_mark_100pct_stage1
);

#[cfg(all(feature = "simd", feature = "native-gfm", feature = "stage1"))]
main!(
    library_benchmark_groups = parse_to_html_group,
    session_and_incremental_group,
    native_stage1_group
);

#[cfg(not(all(feature = "simd", feature = "native-gfm", feature = "stage1")))]
main!(
    library_benchmark_groups = parse_to_html_group,
    session_and_incremental_group
);
