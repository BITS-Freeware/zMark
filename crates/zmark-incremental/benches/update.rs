//! The incremental-update benchmarks: what an editor keystroke costs
//! against a full reparse. The scenario is the editor's dominant one —
//! a single paragraph line replaced in the middle of a large document —
//! run as a chain, so each update builds on the previous document the
//! way a real editing session does. The full-parse baseline is
//! `parse_with` on the same source chain. Both paths must produce the
//! same observable document; the differential corpus proves that
//! equality separately (tests/differential.rs).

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
        let mut digits = [0u8; 20];
        let mut len = 0;
        let mut value = index;
        if value == 0 {
            digits[0] = b'0';
            len = 1;
        }
        while value > 0 {
            digits[len] = b'0' + (value % 10) as u8;
            value /= 10;
            len += 1;
        }
        for byte in digits[..len].iter().rev() {
            out.push(*byte as char);
        }
        out.push_str(" in a long document, holding text for the benchmark.\n\n");
    }
    out
}

/// Rewrites paragraph `index`'s line in `source` (the blank line after
/// it is kept), returning the new source string. The edit changes
/// exactly one line, in the middle of the document.
fn rewrite(source: &str, index: usize) -> String {
    let mut out = String::with_capacity(source.len());
    for (line_index, line) in source.split_inclusive('\n').enumerate() {
        if line_index == index * 2 {
            out.push_str("Paragraph the rewritten line number ");
            out.push_str(&index.to_string());
            out.push_str(" now holds different benchmark text.\n");
        } else {
            out.push_str(line);
        }
    }
    out
}

/// Chains `steps` single-paragraph rewrites through `update`, returning
/// nothing: the work is the measurement. Each step keeps the previous
/// document, as an editor session does. The whole source chain is
/// pre-generated so every document can borrow its source for the
/// entire run (the API ties the returned document to its source).
fn chain_update(editor: &Editor, options: &Options, source: &str, steps: usize, span: usize) {
    let sources = chain_sources(source, steps, span);
    let mut previous = parse_with(&sources[0], options);
    for window in sources.windows(2) {
        let (document, changed) = editor.update(&previous, &window[0], &window[1]);
        black_box(&document);
        black_box(&changed);
        previous = document;
    }
}

/// The baseline: the same source chain through full parses only.
fn chain_full(options: &Options, source: &str, steps: usize, span: usize) {
    let sources = chain_sources(source, steps, span);
    for source in &sources {
        let document = parse_with(source, options);
        black_box(&document);
    }
}

/// Pre-generates the edit chain: `sources[0]` is the pristine document,
/// each next source rewrites one more paragraph in the middle region.
fn chain_sources(source: &str, steps: usize, span: usize) -> Vec<String> {
    let mut sources = Vec::with_capacity(steps + 1);
    sources.push(source.to_string());
    for step in 0..steps {
        let index = span / 2 + step;
        let next = rewrite(sources.last().expect("at least one source"), index);
        sources.push(next);
    }
    sources
}

fn update_vs_full(criterion: &mut Criterion) {
    let options = Options::new();
    let editor = Editor::new(options.clone());
    // 10 KiB-ish and 100 KiB-ish documents; 16 chained keystrokes
    // covers an editing burst without stretching the benchmark run.
    for paragraphs in [200, 2_000] {
        let source = build(paragraphs);
        let label = format!("update-chain-{paragraphs}");
        let span = paragraphs;
        let steps = 16;
        criterion.bench_function(&label, |bencher| {
            bencher.iter(|| {
                chain_update(
                    black_box(&editor),
                    black_box(&options),
                    black_box(&source),
                    steps,
                    span,
                )
            });
        });
        let full_label = format!("full-chain-{paragraphs}");
        criterion.bench_function(&full_label, |bencher| {
            bencher.iter(|| chain_full(black_box(&options), black_box(&source), steps, span));
        });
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

/// The GFM edit chain: `steps` sources after the first, each retyping
/// the closing paragraph of one more section past the middle.
fn gfm_chain(source: &str, steps: usize) -> Vec<String> {
    let mut sources = vec![source.to_owned()];
    let sections = source.matches("## Section ").count();
    for step in 0..steps {
        let index = sections / 2 + step;
        let from = format!("Closing paragraph {index} of the section.");
        let to = format!("Closing paragraph {index} of the section, retyped.");
        let next = sources.last().expect("nonempty").replacen(&from, &to, 1);
        sources.push(next);
    }
    sources
}

/// GFM documents of 10 KiB, 100 KiB and 1 MiB (decision 0050): each
/// update of a 16-step chain against a full parse of the same source,
/// with the GFM bundle registered. The chains are built outside the
/// measurement.
fn gfm_update_vs_full(criterion: &mut Criterion) {
    let mut options = Options::new();
    for extension in zmark_ext::by_name("gfm").expect("the gfm bundle") {
        options.extension(extension);
    }
    let editor = Editor::new(options.clone());
    let steps = 16;
    for (label, bytes) in [
        ("10k", 10 * 1024),
        ("100k", 100 * 1024),
        ("1m", 1024 * 1024),
    ] {
        let sources = gfm_chain(&build_gfm(bytes), steps);
        let mut group = criterion.benchmark_group(format!("gfm-{label}"));
        if bytes >= 1024 * 1024 {
            group.sample_size(20);
        }
        group.bench_function("update-chain", |bencher| {
            bencher.iter(|| {
                let mut previous = parse_with(&sources[0], &options);
                for pair in sources.windows(2) {
                    let (document, changed) = editor.update(&previous, &pair[0], &pair[1]);
                    black_box(&changed);
                    previous = document;
                }
                black_box(&previous);
            });
        });
        group.bench_function("full-chain", |bencher| {
            bencher.iter(|| {
                let mut previous = parse_with(&sources[0], &options);
                for source in &sources[1..] {
                    previous = parse_with(source, &options);
                }
                black_box(&previous);
            });
        });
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

/// The footnote documents of 10 KiB, 100 KiB and 1 MiB (decision
/// 0056): the GFM chains again, with footnotes registered, so every
/// update runs the numbering pass over the assembled document.
fn footnotes_update_vs_full(criterion: &mut Criterion) {
    let mut options = Options::new();
    for name in ["gfm", "footnotes"] {
        for extension in zmark_ext::by_name(name).expect("a built-in name") {
            options.extension(extension);
        }
    }
    let editor = Editor::new(options.clone());
    let steps = 16;
    for (label, bytes) in [
        ("10k", 10 * 1024),
        ("100k", 100 * 1024),
        ("1m", 1024 * 1024),
    ] {
        let sources = gfm_chain(&build_footnotes(bytes), steps);
        let mut group = criterion.benchmark_group(format!("footnotes-{label}"));
        if bytes >= 1024 * 1024 {
            group.sample_size(20);
        }
        group.bench_function("update-chain", |bencher| {
            bencher.iter(|| {
                let mut previous = parse_with(&sources[0], &options);
                for pair in sources.windows(2) {
                    let (document, changed) = editor.update(&previous, &pair[0], &pair[1]);
                    black_box(&changed);
                    previous = document;
                }
                black_box(&previous);
            });
        });
        group.bench_function("full-chain", |bencher| {
            bencher.iter(|| {
                let mut previous = parse_with(&sources[0], &options);
                for source in &sources[1..] {
                    previous = parse_with(source, &options);
                }
                black_box(&previous);
            });
        });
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

/// A typing chain: `steps` sources after the first, each one character
/// longer, typed at the end of the middle section's typing line.
fn keystroke_chain(source: &str, steps: usize) -> Vec<String> {
    let sections = source.matches("## Topic ").count();
    let line = format!("Typing happens here {}, at the end", sections / 2);
    let at = source.find(&line).expect("the middle section") + line.len();
    let mut sources = vec![source.to_owned()];
    for step in 0..steps {
        let mut next = sources.last().expect("nonempty").clone();
        next.insert(at + step, char::from(b'a' + (step % 26) as u8));
        sources.push(next);
    }
    sources
}

/// The large note an editor holds open: 1 MiB in about 25,000 blocks,
/// with GFM, heading identifiers and footnotes registered (decision
/// 0068). Each update of a 16-keystroke chain is one character typed
/// into a paragraph in the middle; the budget an adopter set is one
/// frame per update. The keystroke chain keeps each previous document
/// and copies from it; the in-place chain hands it over
/// (`update_owned`).
fn large_note_keystrokes(criterion: &mut Criterion) {
    // The canonical order, the one the `all` set registers: a
    // whole-tree pass registered before a document pass would make
    // every update a full parse.
    let mut options = Options::new();
    for name in ["gfm", "footnotes", "heading_identifiers"] {
        for extension in zmark_ext::by_name(name).expect("a built-in name") {
            options.extension(extension);
        }
    }
    let editor = Editor::new(options.clone());
    let steps = 16;
    let sources = keystroke_chain(&build_notes(1024 * 1024), steps);
    let mut group = criterion.benchmark_group("note-1m");
    group.sample_size(20);
    group.bench_function("parse", |bencher| {
        bencher.iter(|| black_box(parse_with(&sources[0], &options)));
    });
    group.bench_function("keystroke-chain", |bencher| {
        bencher.iter(|| {
            let mut previous = parse_with(&sources[0], &options);
            for pair in sources.windows(2) {
                let (document, changed) = editor.update(&previous, &pair[0], &pair[1]);
                black_box(&changed);
                previous = document;
            }
            black_box(&previous);
        });
    });
    group.bench_function("in-place-chain", |bencher| {
        bencher.iter(|| {
            let mut previous = parse_with(&sources[0], &options);
            for pair in sources.windows(2) {
                let (document, changed) = editor.update_owned(previous, &pair[0], &pair[1]);
                black_box(&changed);
                previous = document;
            }
            black_box(&previous);
        });
    });
    group.finish();
}

criterion_group!(
    benches,
    update_vs_full,
    gfm_update_vs_full,
    footnotes_update_vs_full,
    large_note_keystrokes
);
criterion_main!(benches);
