//! Head-to-head throughput: the same pinned corpus through zMark and
//! the other CommonMark/GFM implementations on the Criterion harness.
//!
//! Fairness contracts:
//! - **Matched extension sets**: `commonmark` (plain CommonMark, unsafe
//!   HTML passed through), `gfm-matched-3` (`tables + strikethrough +
//!   tasklist` — apples-to-apples across zMark, pulldown-cmark, and
//!   comrak), and `gfm-full-5` (zMark's full `gfm` bundle vs comrak's
//!   full GFM with autolinks and tagfilter; pulldown-cmark lacks
//!   autolinks and tagfilter so it is excluded from `gfm-full-5`).
//! - **Owned vs reused separation**: every group splits owned-output
//!   arms (`zmark-tree`, `zmark-to-html`, `zmark-session-owned`,
//!   `pulldown-cmark-owned`, `comrak-owned`) from buffer-reusing arms
//!   (`zmark-session-reused`, `pulldown-cmark-reused`).
//! - **Byte-exact parity before timing**: before entering Criterion,
//!   every zMark arm (`tree`, `to_html`, `session-owned`,
//!   `session-reused`) is asserted byte-for-byte identical on every
//!   document in the group.
//! - **Opt-in reference CLI**: spawning `cmark` is gated behind
//!   `ZMARK_BENCH_CMARK=1` so subprocess overhead never distorts
//!   in-process comparisons by default.
//! - **Feature transparency**: enable native paths explicitly with
//!   `--features simd,native-gfm,stage1` (and compare portable vs SIMD
//!   `pulldown-simd` separately).

// The benchmark APIs of the competitor crates differ from each other;
// this file is comparison glue, not a published API.
#![allow(missing_docs)]

use std::hint::black_box;
use std::path::Path;
use std::process::Command;

use comrak::{Arena, Options as ComrakOptions, parse_document};
use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use pulldown_cmark::{Options, Parser};
use zmark_core::Session;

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

/// The extension bundle one comparison group enables.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Flavor {
    /// Plain CommonMark with raw HTML passed through.
    CommonMark,
    /// The 3 GFM extensions supported by all three crates: tables,
    /// strikethrough, and task lists.
    GfmMatched3,
    /// Full 5-extension GFM bundle (tables, strikethrough, autolink,
    /// task lists, tagfilter). Excluded for pulldown-cmark, which lacks
    /// autolinks and tagfilter.
    GfmFull5,
}

fn zmark_options(flavor: Flavor) -> zmark_core::extension::Options {
    let mut options = zmark_core::extension::Options::new();
    match flavor {
        Flavor::CommonMark => {}
        Flavor::GfmMatched3 => {
            options
                .extension(zmark_ext::tables())
                .extension(zmark_ext::strikethrough())
                .extension(zmark_ext::tasklist());
        }
        Flavor::GfmFull5 => {
            for ext in zmark_ext::by_name("gfm").expect("the gfm bundle") {
                options.extension(ext);
            }
        }
    }
    options
}

fn zmark_tree_html(text: &str, options: &zmark_core::extension::Options) -> String {
    let document = zmark_core::parser::parse_with(text, options);
    zmark_core::basic_html::render_with(&document, options)
}

fn zmark_to_html(text: &str, options: &zmark_core::extension::Options) -> String {
    zmark_core::to_html(text, options).expect("corpus document fits input limit")
}

fn pulldown_options(flavor: Flavor) -> Option<Options> {
    match flavor {
        Flavor::CommonMark => Some(Options::empty()),
        Flavor::GfmMatched3 => {
            Some(Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS)
        }
        Flavor::GfmFull5 => None,
    }
}

fn pulldown_html_owned(text: &str, options: Options) -> String {
    let parser = Parser::new_ext(text, options);
    let mut out = String::with_capacity(text.len());
    pulldown_cmark::html::push_html(&mut out, parser);
    out
}

fn pulldown_html_reused<'a>(text: &str, options: Options, out: &'a mut String) -> &'a str {
    out.clear();
    let parser = Parser::new_ext(text, options);
    pulldown_cmark::html::push_html(out, parser);
    out.as_str()
}

fn comrak_options(flavor: Flavor) -> ComrakOptions<'static> {
    let mut options = ComrakOptions::default();
    options.render.r#unsafe = true;
    match flavor {
        Flavor::CommonMark => {}
        Flavor::GfmMatched3 => {
            options.extension.table = true;
            options.extension.strikethrough = true;
            options.extension.tasklist = true;
        }
        Flavor::GfmFull5 => {
            options.extension.table = true;
            options.extension.strikethrough = true;
            options.extension.autolink = true;
            options.extension.tasklist = true;
            #[allow(deprecated)]
            {
                options.extension.tagfilter = true;
            }
        }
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

/// Verifies byte-for-byte HTML parity across every zMark arm before any
/// timing measurement runs.
fn assert_zmark_parity(
    label: &str,
    options: &zmark_core::extension::Options,
    inputs: &[(String, String)],
) {
    let mut session = Session::new();
    for (name, text) in inputs {
        let tree = zmark_tree_html(text, options);
        let one_call = zmark_to_html(text, options);
        let reused = session
            .to_html(text, options)
            .expect("corpus document fits input limit")
            .to_owned();
        assert_eq!(
            one_call, tree,
            "parity mismatch ({label}/{name}): zmark_core::to_html diverged from parse_with+render_with"
        );
        assert_eq!(
            reused, tree,
            "parity mismatch ({label}/{name}): Session::to_html diverged from parse_with+render_with"
        );
    }
}

fn group_inputs(c: &mut Criterion, label: &str, flavor: Flavor, inputs: &[(String, String)]) {
    let zmark = zmark_options(flavor);
    assert_zmark_parity(label, &zmark, inputs);

    let pulldown = pulldown_options(flavor);
    let comrak = comrak_options(flavor);
    let include_cmark =
        flavor == Flavor::CommonMark && std::env::var_os("ZMARK_BENCH_CMARK").is_some();

    let mut owned = c.benchmark_group(format!("{label}-owned"));
    for (name, text) in inputs {
        owned.throughput(Throughput::Bytes(text.len() as u64));
        let id = name.rsplit('/').next().unwrap_or(name).to_owned();

        owned.bench_with_input(BenchmarkId::new("zmark-tree", &id), text, |b, text| {
            b.iter(|| zmark_tree_html(black_box(text), &zmark))
        });
        owned.bench_with_input(BenchmarkId::new("zmark-to-html", &id), text, |b, text| {
            b.iter(|| zmark_to_html(black_box(text), &zmark))
        });
        owned.bench_with_input(
            BenchmarkId::new("zmark-session-owned", &id),
            text,
            |b, text| {
                let mut session = Session::new();
                b.iter(|| {
                    session
                        .to_html(black_box(text), &zmark)
                        .expect("fits")
                        .to_owned()
                })
            },
        );
        if let Some(pd_opts) = pulldown {
            owned.bench_with_input(
                BenchmarkId::new("pulldown-cmark-owned", &id),
                text,
                |b, text| b.iter(|| pulldown_html_owned(black_box(text), pd_opts)),
            );
        }
        owned.bench_with_input(BenchmarkId::new("comrak-owned", &id), text, |b, text| {
            b.iter(|| {
                let arena = Arena::new();
                comrak_html(black_box(&arena), black_box(text), &comrak)
            })
        });
        if include_cmark {
            owned.bench_with_input(BenchmarkId::new("cmark-cli", &id), text, |b, text| {
                b.iter(|| cmark_html(black_box(text)))
            });
        }
    }
    owned.finish();

    let mut reused = c.benchmark_group(format!("{label}-reused"));
    for (name, text) in inputs {
        reused.throughput(Throughput::Bytes(text.len() as u64));
        let id = name.rsplit('/').next().unwrap_or(name).to_owned();

        reused.bench_with_input(
            BenchmarkId::new("zmark-session-reused", &id),
            text,
            |b, text| {
                let mut session = Session::new();
                b.iter(|| {
                    let html = session.to_html(black_box(text), &zmark).expect("fits");
                    black_box(html.len())
                })
            },
        );
        if let Some(pd_opts) = pulldown {
            reused.bench_with_input(
                BenchmarkId::new("pulldown-cmark-reused", &id),
                text,
                |b, text| {
                    let mut buf = String::with_capacity(text.len());
                    b.iter(|| {
                        let html = pulldown_html_reused(black_box(text), pd_opts, &mut buf);
                        black_box(html.len())
                    })
                },
            );
        }
    }
    reused.finish();
}

fn bench_compare(c: &mut Criterion) {
    let mut inputs = vec![("spec.txt".to_owned(), SPEC.to_owned())];
    inputs.extend(corpus());
    group_inputs(c, "commonmark", Flavor::CommonMark, &inputs);
    group_inputs(c, "gfm-matched-3", Flavor::GfmMatched3, &inputs);
    group_inputs(c, "gfm-full-5", Flavor::GfmFull5, &inputs);
}

criterion_group!(benches, bench_compare);
criterion_main!(benches);
