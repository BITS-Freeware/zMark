//! Head-to-head throughput: the same pinned corpus through zmark and
//! the other CommonMark implementations, all on the criterion harness
//! so the numbers share measurement methodology. The `cmark` rows spawn
//! the reference CLI per iteration; process spawn cost is amortized by
//! the corpus documents' size and noted in docs/benchmarks.md.
//!
//! Every engine does the same work in each group. `commonmark` is plain
//! CommonMark with raw HTML passed through, as the specification has it:
//! pulldown-cmark with no extensions, comrak with its `unsafe` render
//! option, cmark with `--unsafe`. `gfm` turns on tables,
//! strikethrough, autolinks and task lists in each engine, and no tag
//! filter, which comrak deprecates and pulldown-cmark lacks;
//! pulldown-cmark has no autolinks either, so its GFM row does a little
//! less work than the others.
//!
//! Run with `cargo bench -p zmark-bench` and record the machine,
//! toolchain and date with the results in docs/benchmarks.md.

// The benchmark APIs of the competitor crates differ from each other;
// this file is comparison glue, not a published API.
#![allow(missing_docs)]

use std::hint::black_box;
use std::path::Path;
use std::process::Command;

use comrak::{Arena, Options as ComrakOptions, parse_document};
use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use pulldown_cmark::{Options, Parser};

const SPEC: &str = include_str!("../../../spec/spec.txt");

fn corpus() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/corpus");
    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .expect("the benchmark corpus exists (see tools/gen_bench_corpus.py)")
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    entries.sort();
    for path in entries {
        let text = std::fs::read_to_string(&path).expect("read corpus file");
        out.push((path.display().to_string(), text));
    }
    out
}

/// The extensions one group turns on.
#[derive(Clone, Copy)]
enum Flavor {
    CommonMark,
    Gfm,
}

fn zmark_options(flavor: Flavor) -> zmark_core::extension::Options {
    let mut options = zmark_core::extension::Options::new();
    if let Flavor::Gfm = flavor {
        options
            .extension(zmark_ext::tables())
            .extension(zmark_ext::strikethrough())
            .extension(zmark_ext::autolink())
            .extension(zmark_ext::tasklist());
    }
    options
}

fn zmark_html(text: &str, options: &zmark_core::extension::Options) -> String {
    let document = zmark_core::parser::parse_with(text, options);
    zmark_core::basic_html::render_with(&document, options)
}

fn pulldown_options(flavor: Flavor) -> Options {
    match flavor {
        Flavor::CommonMark => Options::empty(),
        Flavor::Gfm => {
            Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS
        }
    }
}

fn pulldown_html(text: &str, options: Options) -> String {
    let parser = Parser::new_ext(text, options);
    let mut out = String::with_capacity(text.len());
    pulldown_cmark::html::push_html(&mut out, parser);
    out
}

fn comrak_options(flavor: Flavor) -> ComrakOptions<'static> {
    let mut options = ComrakOptions::default();
    options.render.r#unsafe = true;
    if let Flavor::Gfm = flavor {
        options.extension.table = true;
        options.extension.strikethrough = true;
        options.extension.autolink = true;
        options.extension.tasklist = true;
    }
    options
}

fn comrak_html<'a>(arena: &'a Arena<'a>, text: &str, options: &ComrakOptions<'_>) -> String {
    let root = parse_document(arena, text, options);
    let mut out = String::with_capacity(text.len());
    comrak::format_html(root, options, &mut out).expect("html render");
    out
}

fn cmark_html(text: &str) -> String {
    let mut child = Command::new("cmark")
        .args(["--to", "html", "--width", "0", "--unsafe"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn cmark");
    use std::io::Write;
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(text.as_bytes())
        .expect("write stdin");
    let out = child.wait_with_output().expect("wait for cmark");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn group_inputs(c: &mut Criterion, label: &str, flavor: Flavor, inputs: &[(String, String)]) {
    let zmark = zmark_options(flavor);
    let pulldown = pulldown_options(flavor);
    let comrak = comrak_options(flavor);
    let mut group = c.benchmark_group(label);
    for (name, text) in inputs {
        group.throughput(Throughput::Bytes(text.len() as u64));
        let id = name.rsplit('/').next().unwrap_or(name).to_owned();

        group.bench_with_input(BenchmarkId::new("zmark", &id), text, |b, text| {
            b.iter(|| zmark_html(black_box(text), &zmark))
        });
        group.bench_with_input(BenchmarkId::new("pulldown-cmark", &id), text, |b, text| {
            b.iter(|| pulldown_html(black_box(text), pulldown))
        });
        group.bench_with_input(BenchmarkId::new("comrak", &id), text, |b, text| {
            b.iter(|| {
                let arena = Arena::new();
                comrak_html(black_box(&arena), black_box(text), &comrak)
            })
        });
        // The reference CLI has no GFM; cmark-gfm is not on CI's runners.
        if let Flavor::CommonMark = flavor {
            group.bench_with_input(BenchmarkId::new("cmark cli", &id), text, |b, text| {
                b.iter(|| cmark_html(black_box(text)))
            });
        }
    }
    group.finish();
}

fn bench_compare(c: &mut Criterion) {
    let mut inputs = vec![("spec.txt".to_owned(), SPEC.to_owned())];
    inputs.extend(corpus());
    group_inputs(c, "commonmark", Flavor::CommonMark, &inputs);
    group_inputs(c, "gfm", Flavor::Gfm, &inputs);
}

criterion_group!(benches, bench_compare);
criterion_main!(benches);
