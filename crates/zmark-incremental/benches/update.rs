//! The incremental-update benchmarks: steady-state editor keystroke cost
//! against full reparses and explicit `cold_open` parses.
//!
//! Measurement contracts:
//! - **Zero setup inside `bencher.iter`**: every source cycle is built
//!   and its initial `Document` is parsed OUTSIDE `bencher.iter`, so
//!   steady-state arms report pure per-edit latency instead of diluting
//!   edits with an initial ~6.6 ms full parse.
//! - **Symmetric 1-char edit cycles**: cyclic chains replace a single
//!   character `'a' -> 'b' -> ... -> 'p' -> 'a'` (or toggle a single
//!   well-defined local construct) so every transition — including the
//!   wrap-around from the last state back to state 0 — is a symmetric
//!   1-edit transition (never a multi-character deletion cliff).
//! - **Explicit `cold_open` retention**: initial `parse_with` stays
//!   measured alongside steady-state arms so incremental structures
//!   cannot silently regress file-open time.
//! - **Hardware cache-regime disclosure**: the 1 MiB `note-1m` document
//!   builds an arena of roughly 10 MiB. In warm cyclic runs that working
//!   set fits inside a 16 MiB L2 (arm64 macOS, Apple M4 Max) and a 96 MiB L3
//!   (x86-64 Linux, AMD Ryzen 7 5800X3D), **but spills an 8 MiB L3 (x86-64
//!   Linux, Intel Core i7-4785T)** — compare cross-ISA numbers accordingly.
//! - **Realistic `note-1m` scenarios**: mid-paragraph prose edit,
//!   byte-0 early-paragraph edit, heading rename, footnote body edit,
//!   footnote label toggle, and link-definition insert/delete — measured
//!   both parse-only (`update_owned`) and edit + dirty-block HTML.

// criterion's macros expand undocumented items; benches are not a
// published API, so the missing-docs lint does not apply here.
#![allow(missing_docs)]

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};

use zmark_core::extension::Options;
use zmark_core::parser::parse_with;
use zmark_incremental::Editor;

/// Builds a document of `paragraphs` paragraphs, each a few words on
/// one line, separated by blank lines.
fn build(paragraphs: usize) -> String {
    let mut out = String::new();
    for index in 0..paragraphs {
        out.push_str("Paragraph the ");
        out.push_str(&index.to_string());
        out.push_str(" in a long document, holding text for the benchmark.\n\n");
    }
    out
}

/// Builds a symmetric 16-state cycle replacing the single ASCII byte at
/// `offset` with `'a'..'p'`, so every step `i -> (i + 1) % 16` including
/// wrap-around (`15 -> 0`) is an identical 1-character replacement.
fn symmetric_char_cycle(base: &str, offset: usize) -> Vec<String> {
    assert!(
        offset < base.len() && base.is_char_boundary(offset) && base.is_char_boundary(offset + 1),
        "offset {offset} must point at a 1-byte ASCII character"
    );
    (0..16u8)
        .map(|step| {
            let mut s = base.to_owned();
            // SAFETY-free: replace single ASCII byte via String::replace_range.
            let ch = char::from(b'a' + step);
            let mut buf = [0u8; 1];
            s.replace_range(offset..offset + 1, ch.encode_utf8(&mut buf));
            s
        })
        .collect()
}

/// Builds a 2-state symmetric toggle cycle `[a, b]` where both `a -> b`
/// and `b -> a` are symmetric single-site edits.
fn symmetric_toggle(base: &str, from: &str, to: &str) -> Vec<String> {
    let toggled = base.replacen(from, to, 1);
    assert_ne!(toggled, base, "toggle target `{from}` not found in source");
    vec![base.to_owned(), toggled]
}

fn bench_steady_cycle(
    group: &mut criterion::BenchmarkGroup<'_, criterion::measurement::WallTime>,
    editor: &Editor,
    options: &Options,
    sources: &[String],
    include_render_html: bool,
) {
    // Full-cycle parity check across BOTH borrowed `update` and `update_owned`,
    // including the wrap-around transition (`sources[len - 1] -> sources[0]`).
    {
        let mut borrowed = parse_with(&sources[0], options);
        let mut owned = parse_with(&sources[0], options);
        for idx in 0..sources.len() {
            let next = (idx + 1) % sources.len();
            let (inc_b, _) = editor.update(&borrowed, &sources[idx], &sources[next]);
            let (inc_o, _) = editor.update_owned(owned, &sources[idx], &sources[next]);
            let full_doc = parse_with(&sources[next], options);
            let expected = zmark_core::basic_html::render_with(&full_doc, options);
            assert_eq!(
                zmark_core::basic_html::render_with(&inc_b, options),
                expected,
                "incremental update diverged from full parse at step {idx}->{next}"
            );
            assert_eq!(
                zmark_core::basic_html::render_with(&inc_o, options),
                expected,
                "incremental update_owned diverged from full parse at step {idx}->{next}"
            );
            borrowed = inc_b;
            owned = inc_o;
        }
    }

    group.bench_function("cold_open", |bencher| {
        bencher.iter(|| black_box(parse_with(black_box(&sources[0]), options)));
    });

    group.bench_function("steady_update", |bencher| {
        let mut previous = parse_with(&sources[0], options);
        let mut idx = 0usize;
        bencher.iter(|| {
            let next = (idx + 1) % sources.len();
            let (document, changed) =
                editor.update(black_box(&previous), &sources[idx], &sources[next]);
            black_box(&changed);
            previous = document;
            idx = next;
        });
        black_box(previous);
    });

    group.bench_function("steady_update_owned", |bencher| {
        let mut previous = Some(parse_with(&sources[0], options));
        let mut idx = 0usize;
        bencher.iter(|| {
            let next = (idx + 1) % sources.len();
            let prev = previous.take().expect("document present");
            let (document, changed) =
                editor.update_owned(black_box(prev), &sources[idx], &sources[next]);
            black_box(&changed);
            previous = Some(document);
            idx = next;
        });
        black_box(previous);
    });

    if include_render_html {
        // Context-preserving edit + HTML render of the updated document
        // (avoids out-of-context slice reparsing that loses footnotes/refs).
        group.bench_function("steady_update_owned_render_html", |bencher| {
            let mut previous = Some(parse_with(&sources[0], options));
            let mut idx = 0usize;
            bencher.iter(|| {
                let next = (idx + 1) % sources.len();
                let prev = previous.take().expect("document present");
                let (document, changed) =
                    editor.update_owned(black_box(prev), &sources[idx], &sources[next]);
                let html = zmark_core::basic_html::render_with(&document, options);
                black_box(changed.len());
                black_box(html.len());
                previous = Some(document);
                idx = next;
            });
            black_box(previous);
        });
    }
}

fn update_vs_full(criterion: &mut Criterion) {
    let options = Options::new();
    let editor = Editor::new(options.clone());
    // 10 KiB-ish and 100 KiB-ish CommonMark documents; setup is hoisted
    // outside `bencher.iter`, measuring 1 steady-state edit per iter.
    for paragraphs in [200, 2_000] {
        let base = build(paragraphs);
        let needle = format!("Paragraph the {} in a long document", paragraphs / 2);
        let offset = base.find(&needle).expect("mid paragraph") + "Paragraph the ".len();
        let sources = symmetric_char_cycle(&base, offset);

        let mut group = criterion.benchmark_group(format!("commonmark-{paragraphs}"));
        bench_steady_cycle(&mut group, &editor, &options, &sources, false);
        group.finish();
    }
}

/// One section of the GFM benchmark document: a heading, prose with
/// inline GFM syntax, a task list, a table, a fenced code block and a
/// quote — the block kinds an editor's notes hold — about 600 bytes.
fn gfm_section(index: usize, out: &mut String) {
    out.push_str(&format!("## Section {index}\n\n"));
    out.push_str(&format!(
        "Paragraph {index} has ~~struck~~ words, *emphasis*, `code` and a link to www.example.com/page{index}.\n\n"
    ));
    out.push_str("- [ ] an open task\n- [x] a finished task\n\n");
    out.push_str("| name | value |\n|------|------:|\n| alpha | 1 |\n| beta | 22 |\n\n");
    out.push_str("```rust\nfn main() {\n    println!(\"hello\");\n}\n```\n\n");
    out.push_str("> A quoted remark about the section.\n\n");
    out.push_str(&format!("Closing paragraph {index} of the section.\n\n"));
}

/// A GFM document of about `bytes` bytes, built from sections.
fn build_gfm(bytes: usize) -> String {
    let mut out = String::new();
    let mut index = 0;
    while out.len() < bytes {
        gfm_section(index, &mut out);
        index += 1;
    }
    out
}

/// GFM documents of 10 KiB, 100 KiB and 1 MiB (decision 0050):
/// steady-state `update` and `update_owned` against `cold_open`.
fn gfm_update_vs_full(criterion: &mut Criterion) {
    let mut options = Options::new();
    for extension in zmark_ext::by_name("gfm").expect("the gfm bundle") {
        options.extension(extension);
    }
    let editor = Editor::new(options.clone());
    for (label, bytes) in [
        ("10k", 10 * 1024),
        ("100k", 100 * 1024),
        ("1m", 1024 * 1024),
    ] {
        let base = build_gfm(bytes);
        let sections = base.matches("## Section ").count();
        let needle = format!("Closing paragraph {} of the section.", sections / 2);
        let offset = base.find(&needle).expect("mid section") + needle.len() - 2;
        let sources = symmetric_char_cycle(&base, offset);

        let mut group = criterion.benchmark_group(format!("gfm-{label}"));
        if bytes >= 1024 * 1024 {
            group.sample_size(20);
        }
        bench_steady_cycle(&mut group, &editor, &options, &sources, false);
        group.finish();
    }
}

/// The GFM document with footnotes: every section's first paragraph
/// references the section's note, and the note's definition follows
/// the section.
fn build_footnotes(bytes: usize) -> String {
    let mut out = String::new();
    let mut index = 0;
    while out.len() < bytes {
        let mut section = String::new();
        gfm_section(index, &mut section);
        let section = section.replacen(
            &format!("page{index}."),
            &format!("page{index}.[^s{index}]"),
            1,
        );
        out.push_str(&section);
        out.push_str(&format!("[^s{index}]: The note for section {index}.\n\n"));
        index += 1;
    }
    out
}

/// Footnote documents of 10 KiB, 100 KiB and 1 MiB (decision 0056):
/// steady-state `update` and `update_owned` against `cold_open`.
fn footnotes_update_vs_full(criterion: &mut Criterion) {
    let mut options = Options::new();
    for name in ["gfm", "footnotes"] {
        for extension in zmark_ext::by_name(name).expect("a built-in name") {
            options.extension(extension);
        }
    }
    let editor = Editor::new(options.clone());
    for (label, bytes) in [
        ("10k", 10 * 1024),
        ("100k", 100 * 1024),
        ("1m", 1024 * 1024),
    ] {
        let base = build_footnotes(bytes);
        let sections = base.matches("## Section ").count();
        let needle = format!("Closing paragraph {} of the section.", sections / 2);
        let offset = base.find(&needle).expect("mid section") + needle.len() - 2;
        let sources = symmetric_char_cycle(&base, offset);

        let mut group = criterion.benchmark_group(format!("footnotes-{label}"));
        if bytes >= 1024 * 1024 {
            group.sample_size(20);
        }
        bench_steady_cycle(&mut group, &editor, &options, &sources, false);
        group.finish();
    }
}

/// One section of the large-note document (decision 0068): a heading,
/// short paragraphs (one with a footnote reference), a two-item list,
/// a quote and the footnote's definition: nine top-level blocks in
/// about 380 bytes, so 1 MiB holds about 25,000 blocks.
fn note_section(index: usize, out: &mut String) {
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
}

/// The large-note document of about `bytes` bytes.
fn build_notes(bytes: usize) -> String {
    let mut out = String::new();
    let mut index = 0;
    while out.len() < bytes {
        note_section(index, &mut out);
        index += 1;
    }
    out
}

/// The 6 realistic `note-1m` editor scenarios (decision 0068):
/// 1. `mid_para`: 1-char prose edit in the middle section.
/// 2. `early_para`: 1-char prose edit near byte 0 (section 0).
/// 3. `heading_rename`: heading text change triggering slug recompute.
/// 4. `footnote_body`: 1-char edit inside a footnote definition body.
/// 5. `footnote_label_toggle`: toggle a footnote reference label.
/// 6. `link_def_toggle`: insert/delete a link reference definition.
fn large_note_scenarios(criterion: &mut Criterion) {
    let mut options = Options::new();
    for name in ["gfm", "footnotes", "heading_identifiers"] {
        for extension in zmark_ext::by_name(name).expect("a built-in name") {
            options.extension(extension);
        }
    }
    let editor = Editor::new(options.clone());
    let base = build_notes(1024 * 1024);
    let sections = base.matches("## Topic ").count();
    let mid = sections / 2;

    let mid_line = format!("Typing happens here {mid}, at the end.");
    let mid_off = base.find(&mid_line).expect("mid typing line") + mid_line.len() - 2;
    let mid_sources = symmetric_char_cycle(&base, mid_off);

    let early_line = "A short note about topic 0 and its parts.";
    let early_off = base.find(early_line).expect("early para") + 2;
    let early_sources = symmetric_char_cycle(&base, early_off);

    let heading_line = format!("## Topic {mid}\n");
    let heading_off = base.find(&heading_line).expect("mid heading") + 4;
    let heading_sources = symmetric_char_cycle(&base, heading_off);

    let fn_body_line = format!("[^t{mid}]: The footnote for topic {mid}.");
    let fn_body_off = base.find(&fn_body_line).expect("mid fn body") + fn_body_line.len() - 2;
    let fn_body_sources = symmetric_char_cycle(&base, fn_body_off);

    let fn_ref_from = format!("parts.[^t{mid}]");
    let fn_ref_to = format!("parts.[^t{mid}x]");
    let fn_label_sources = symmetric_toggle(&base, &fn_ref_from, &fn_ref_to);

    // 1-char symmetric link-definition toggle: replaces '[' <-> 'x' on a
    // dedicated link-def line, turning a real link definition on and off in a
    // single character edit.
    let link_base = base.replacen(
        &format!("Typing happens here {mid}, at the end.\n\n"),
        &format!(
            "Typing happens here {mid}, at the end.\n\n[ref-mid]: https://example.com/{mid}\n\n"
        ),
        1,
    );
    let link_1char_sources = symmetric_toggle(
        &link_base,
        &format!("[ref-mid]: https://example.com/{mid}"),
        &format!("xref-mid]: https://example.com/{mid}"),
    );

    // Structural multi-byte insert/delete of a full link definition line,
    // kept explicitly separate from single-character edit scenarios.
    let link_from = format!("Typing happens here {mid}, at the end.\n\n");
    let link_to = format!(
        "Typing happens here {mid}, at the end.\n\n[ref-mid]: https://example.com/{mid}\n\n"
    );
    let link_structural_sources = symmetric_toggle(&base, &link_from, &link_to);

    for (scenario, sources) in [
        ("mid_para", &mid_sources),
        ("early_para", &early_sources),
        ("heading_rename", &heading_sources),
        ("footnote_body", &fn_body_sources),
        ("footnote_label_toggle", &fn_label_sources),
        ("link_def_1char_toggle", &link_1char_sources),
        ("link_def_structural_toggle", &link_structural_sources),
    ] {
        let mut group = criterion.benchmark_group(format!("note-1m-{scenario}"));
        group.sample_size(20);
        bench_steady_cycle(&mut group, &editor, &options, sources, true);
        group.finish();
    }
}

criterion_group!(
    benches,
    update_vs_full,
    gfm_update_vs_full,
    footnotes_update_vs_full,
    large_note_scenarios
);
criterion_main!(benches);
