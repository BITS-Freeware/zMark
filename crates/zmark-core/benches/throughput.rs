//! The throughput benchmarks: parsing, tree rendering, one-call
//! `to_html`, and reused `Session::to_html` over a fixed corpus. The
//! corpus is pinned — the CommonMark specification itself and the
//! generated documents under `bench/corpus/`, whose checksums live in
//! `bench/corpus/MANIFEST.sha256` — so numbers stay comparable across
//! machines and commits. Wall-clock numbers are for local use; CI's
//! regression gate uses instruction counts instead (see
//! docs/benchmarks.md).

// criterion's macros expand undocumented items; benches are not a
// published API, so the missing-docs lint does not apply here.
#![allow(missing_docs)]

use std::hint::black_box;
use std::path::Path;

use criterion::{Criterion, criterion_group, criterion_main};
use zmark_core::Session;
use zmark_core::extension::Options;

const SPEC: &str = include_str!("../../../spec/spec.txt");

/// Reads the generated corpus files next to the repository root.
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
    assert!(!out.is_empty(), "the corpus is not empty");
    out
}

fn assert_parity(name: &str, text: &str, options: &Options) {
    let expected = zmark_core::basic_html::render(&zmark_core::parser::parse_document(text));
    let one_call = zmark_core::to_html(text, options).expect("fits");
    let mut session = Session::new();
    let reused = session.to_html(text, options).expect("fits");
    assert_eq!(one_call, expected, "to_html parity mismatch on {name}");
    assert_eq!(
        reused, expected,
        "Session::to_html parity mismatch on {name}"
    );
}

fn bench_spec(c: &mut Criterion) {
    let options = Options::new();
    assert_parity("spec.txt", SPEC, &options);

    let mut group = c.benchmark_group("spec");
    group.throughput(criterion::Throughput::Bytes(SPEC.len() as u64));
    group.bench_function("parse", |b| {
        b.iter(|| zmark_core::parser::parse_document(black_box(SPEC)))
    });
    group.bench_function("parse and render html", |b| {
        b.iter(|| {
            let document = zmark_core::parser::parse_document(black_box(SPEC));
            zmark_core::basic_html::render(black_box(&document))
        })
    });
    group.bench_function("to_html", |b| {
        b.iter(|| zmark_core::to_html(black_box(SPEC), &options).expect("fits"))
    });
    group.bench_function("session_to_html", |b| {
        let mut session = Session::new();
        b.iter(|| {
            let html = session.to_html(black_box(SPEC), &options).expect("fits");
            black_box(html.len())
        })
    });
    group.finish();
}

fn bench_corpus(c: &mut Criterion) {
    let options = Options::new();
    let docs = corpus();
    for (name, text) in &docs {
        assert_parity(name, text, &options);
    }

    let mut group = c.benchmark_group("corpus");
    for (name, text) in docs {
        let id = name.rsplit('/').next().unwrap_or(&name).to_owned();
        group.throughput(criterion::Throughput::Bytes(text.len() as u64));
        group.bench_with_input(
            criterion::BenchmarkId::new("parse and render html", &id),
            &text,
            |b, text| {
                b.iter(|| {
                    let document = zmark_core::parser::parse_document(black_box(text));
                    zmark_core::basic_html::render(black_box(&document))
                })
            },
        );
        group.bench_with_input(
            criterion::BenchmarkId::new("to_html", &id),
            &text,
            |b, text| b.iter(|| zmark_core::to_html(black_box(text), &options).expect("fits")),
        );
        group.bench_with_input(
            criterion::BenchmarkId::new("session_to_html", &id),
            &text,
            |b, text| {
                let mut session = Session::new();
                b.iter(|| {
                    let html = session.to_html(black_box(text), &options).expect("fits");
                    black_box(html.len())
                })
            },
        );
    }
    group.finish();
}

fn bench_pathological(c: &mut Criterion) {
    let mut group = c.benchmark_group("pathological");
    // Fixed-size representatives of the pathological families; the
    // sizes are small so the suite stays quick, and linear scaling is
    // asserted by tests/pathological.rs, not here.
    let nested_emphasis = format!("{}a{}", " *".repeat(1_000), "* ".repeat(1_000));
    let nested_quotes = format!("{}{}", ">".repeat(1_000), "a*".repeat(1_000));
    let unclosed_brackets = "[".repeat(2_000);
    for (name, text) in [
        ("nested emphasis", &nested_emphasis[..]),
        ("nested quotes", &nested_quotes[..]),
        ("unclosed brackets", &unclosed_brackets[..]),
    ] {
        group.throughput(criterion::Throughput::Bytes(text.len() as u64));
        group.bench_with_input(
            criterion::BenchmarkId::new("parse and render html", name),
            text,
            |b, text| {
                b.iter(|| {
                    let document = zmark_core::parser::parse_document(black_box(text));
                    zmark_core::basic_html::render(black_box(&document))
                })
            },
        );
    }
    group.finish();
}

criterion_group!(benches, bench_spec, bench_corpus, bench_pathological);
criterion_main!(benches);
