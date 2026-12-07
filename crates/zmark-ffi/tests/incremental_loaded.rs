//! The update sweep with loaded extensions registered (decision 0059):
//! declarative packages loaded from memory, sandboxed components and a
//! host extension, each declaring the incremental class its constructs
//! allow. Every update must be value-identical to a full parse of the
//! new source, and the block-local sets must take the fast path for
//! most edits, so the declarations are exercised, not bypassed.

use std::sync::Arc;

use proptest::prelude::*;
use proptest::test_runner::RngSeed;

use zmark_core::debug::print as dump_tree;
use zmark_core::extension::{Extension, Incremental, OptionDecl, OptionValue, Options};
use zmark_core::parser::{Document, parse_with};
use zmark_core::span::Span;
use zmark_ffi::safe::{BracketClaim, HostExtension, HostHooks};
use zmark_incremental::Editor;

/// Tree, attributes, ownership, definitions and problems, in lockstep.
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
    assert_eq!(actual.problems, expected.problems, "problems: {context}");
}

/// A conformance package, loaded from memory as a binding loads it.
fn package(name: &str) -> Arc<dyn Extension> {
    let dir = format!(
        "{}/../../conformance/behavior/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    let manifest = std::fs::read_to_string(format!("{dir}/extension.toml")).unwrap();
    let spec = std::fs::read_to_string(format!("{dir}/spec.md")).unwrap();
    Arc::clone(
        zmark_ext_loader::package::load_from_memory(&manifest, &spec)
            .unwrap()
            .extension(),
    )
}

/// A tier-2 example package, loaded from its directory.
fn component(name: &str) -> Arc<dyn Extension> {
    let dir = format!(
        "{}/../../examples/extensions/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    Arc::clone(
        zmark_ext_loader::package::load(std::path::Path::new(&dir))
            .unwrap()
            .extension(),
    )
}

/// A block-local-pass host extension: `[!word]` claims a badge, and
/// the post-process pass replaces `foo` with the `word` option.
fn host() -> Arc<dyn Extension> {
    let word = Arc::new(std::sync::Mutex::new(String::new()));
    let seen = Arc::clone(&word);
    let used = Arc::clone(&word);
    let hooks = {
        let mut built = HostHooks::default();
        built.options = vec![OptionDecl {
            name: "word".to_string(),
            default: OptionValue::String("bar".to_string()),
        }];
        built.incremental = Incremental::BlockLocalPass;
        built.init = Some(Box::new(move |values: &[(String, OptionValue)]| {
            for (name, value) in values {
                if let (true, OptionValue::String(text)) = (name == "word", value) {
                    seen.lock().unwrap().clone_from(text);
                }
            }
            Ok(())
        }));
        built.inline_bracket = Some(Box::new(|content: &str| {
            Ok(content.strip_prefix('!').map(|_| BracketClaim {
                kind: "badge".to_string(),
                attrs: vec![],
                end: u32::MAX,
            }))
        }));
        built.post_process = Some(Box::new(move |text: &str| {
            let word = used.lock().unwrap().clone();
            Ok(text.contains("foo").then(|| text.replace("foo", &word)))
        }));
        built
    };
    let kinds = vec![zmark_core::extension::KindDecl {
        kind: "badge".to_string(),
        container: false,
        inline_text: true,
        attrs: vec![],
    }];
    Arc::new(HostExtension::from_hooks("badges".to_string(), kinds, vec![], hooks).unwrap())
}

fn options(extensions: Vec<Arc<dyn Extension>>, builtins: &[&str]) -> Options {
    let mut options = Options::new();
    for name in builtins {
        for extension in zmark_ext::by_name(name).unwrap() {
            options.extension(extension);
        }
    }
    for extension in extensions {
        options.extension(extension);
    }
    options
}

/// The option sets, each with whether it must run incrementally.
fn option_sets() -> Vec<(&'static str, Options, bool)> {
    let mut host_options = options(vec![host()], &["gfm"]);
    host_options
        .set_extension_option("badges", "word", OptionValue::String("qux".to_string()))
        .unwrap();
    vec![
        (
            "block-containers",
            options(vec![package("block-containers")], &[]),
            true,
        ),
        (
            "inline-spans",
            options(vec![package("inline-spans")], &[]),
            true,
        ),
        (
            "replacements",
            options(vec![package("replacements")], &[]),
            true,
        ),
        (
            "wiki-links",
            options(vec![package("wiki-links")], &[]),
            true,
        ),
        (
            "html-filter",
            options(vec![package("html-filter")], &[]),
            true,
        ),
        (
            "attribute-lists",
            options(vec![package("attribute-lists")], &[]),
            false,
        ),
        (
            "packages with gfm",
            options(
                vec![
                    package("block-containers"),
                    package("wiki-links"),
                    package("replacements"),
                ],
                &["gfm"],
            ),
            true,
        ),
        ("rot13", options(vec![component("rot13")], &[]), true),
        ("shout", options(vec![component("shout")], &["gfm"]), true),
        ("host", host_options, true),
        (
            "everything",
            options(
                vec![package("block-containers"), component("rot13"), host()],
                &["gfm"],
            ),
            true,
        ),
    ]
}

const SEEDS: &[&str] = &[
    "# Intro\n\n::: frame\ninside *the* frame\n\nmore\n:::\n\nText with ==mark== and %rot% and foo.\n\n+++ callout\nnote\n+++\n\nTail.\n",
    "See [[Home Page]] and [!badge] (c) -- qq.\n\n- item foo\n- [[Other|label]]\n\n::: shout\nloud words\n:::\n\n<script>x</script>\n\nEnd {: .x}\n",
    "Para one.\n{: #id}\n\n> quote foo\n\n    code foo\n\n| a | b |\n|---|---|\n| %x% | ==y== |\n\n## Heading\n\nClosing.\n",
];

const SNIPPETS: &[&str] = &[
    ":::",
    "::: frame",
    "+++",
    "+++ callout",
    "::: shout",
    "```",
    "<script>",
    "- item",
    "> quote",
    "    indented",
    "==open",
    "close== %r",
    "[[Wiki]] [!b] foo (c)",
    "{: .klass}",
    "| x | y |",
    "",
    "plain words",
];

fn edits(seed: &str) -> Vec<String> {
    let lines: Vec<&str> = seed.split_inclusive('\n').collect();
    let mut out = Vec::new();
    for at in 0..=lines.len() {
        for snippet in SNIPPETS {
            let mut text: String = lines[..at].concat();
            text.push_str(snippet);
            text.push('\n');
            text.push_str(&lines[at..].concat());
            out.push(text);
        }
    }
    for at in 0..lines.len() {
        let mut deleted = String::new();
        let mut retyped = String::new();
        for (index, line) in lines.iter().enumerate() {
            if index == at {
                retyped.push_str(line.trim_end_matches('\n'));
                retyped.push_str(" foo\n");
            } else {
                deleted.push_str(line);
                retyped.push_str(line);
            }
        }
        out.push(deleted);
        out.push(retyped);
    }
    out
}

#[test]
fn every_single_edit_matches_a_full_parse_with_loaded_extensions() {
    for (name, options, incremental) in option_sets() {
        let editor = Editor::new(options.clone());
        let mut fast = 0usize;
        let mut total = 0usize;
        for seed in SEEDS {
            let previous = parse_with(seed, &options);
            for new in edits(seed) {
                let (document, changed) = editor.update(&previous, seed, &new);
                let context = format!("options {name}, old {seed:?}, new {new:?}");
                assert_same(&document, &parse_with(&new, &options), &context);
                total += 1;
                if changed != vec![Span::new(0, new.len())] {
                    fast += 1;
                }
            }
        }
        println!("{name}: {fast} of {total} updates ran incrementally");
        if incremental {
            assert!(
                fast * 3 > total,
                "{name}: only {fast} of {total} updates ran incrementally"
            );
        } else {
            assert_eq!(fast, 0, "{name} declares a full parse");
        }
    }
}

#[test]
fn an_edit_chain_matches_at_every_step_with_loaded_extensions() {
    for (name, options, _) in option_sets() {
        let editor = Editor::new(options.clone());
        for seed in SEEDS {
            let mut sources = vec![(*seed).to_owned()];
            for step in 0..24 {
                let next = edits(sources.last().unwrap());
                sources.push(next[(step * 7919) % next.len()].clone());
            }
            let mut previous = parse_with(&sources[0], &options);
            for pair in sources.windows(2) {
                let (document, _) = editor.update(&previous, &pair[0], &pair[1]);
                let context = format!("options {name}, old {:?}, new {:?}", pair[0], pair[1]);
                assert_same(&document, &parse_with(&pair[1], &options), &context);
                previous = document;
            }
        }
    }
}

#[test]
fn the_host_option_value_reaches_the_extension() {
    let mut options = options(vec![host()], &[]);
    let render = |options: &Options| {
        let document = parse_with("a foo b\n", options);
        zmark_core::basic_html::render_with(&document, options)
    };
    assert_eq!(render(&options), "<p>a bar b</p>\n");
    options
        .set_extension_option("badges", "word", OptionValue::String("qux".to_string()))
        .unwrap();
    assert_eq!(render(&options), "<p>a qux b</p>\n");
}

/// Fixed proptest seed, the pattern of `zmark-incremental`'s property
/// battery (decision 0041).
const PROPTEST_SEED: u64 = 2026_1203;

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 64,
        rng_seed: RngSeed::Fixed(PROPTEST_SEED),
        ..ProptestConfig::default()
    })]

    /// The property battery's syntax edit chain with loaded extensions
    /// registered: random lines mixing CommonMark block syntax with the
    /// packages', the components' and the host extension's syntax, each
    /// step inserting or deleting one line. Every step must match the
    /// full parse of its source, under every option set.
    #[test]
    fn a_syntax_edit_chain_matches_with_loaded_extensions(
        lines in proptest::collection::vec("( {0,4})?(```|> |- |# |\\| |::: |\\+\\+\\+ |<script>)?[a-cfo %=\\[\\]!(){}:.#|*_-]{0,10}", 2..10),
        steps in proptest::collection::vec((any::<usize>(), any::<bool>(), "(:::|::: frame|::: shout|\\+\\+\\+|\\+\\+\\+ callout|```|==a==|%r%|\\[\\[w\\]\\]|\\[!b\\]|foo|\\{: \\.k\\}|\\(c\\) --|<script>|> q|- i|\\| a \\||\\|---\\||    code|)"), 1..6),
    ) {
        let mut current: Vec<String> = lines;
        let mut sources = vec![current.join("\n") + "\n"];
        for (at, insert, text) in steps {
            if insert || current.is_empty() {
                let at = at % (current.len() + 1);
                current.insert(at, text);
            } else {
                let at = at % current.len();
                current.remove(at);
            }
            sources.push(current.join("\n") + "\n");
        }
        for (name, options, _) in option_sets() {
            let editor = Editor::new(options.clone());
            let mut previous = parse_with(&sources[0], &options);
            for pair in sources.windows(2) {
                let (document, _) = editor.update(&previous, &pair[0], &pair[1]);
                let context = format!("options {name}, old {:?}, new {:?}", pair[0], pair[1]);
                assert_same(&document, &parse_with(&pair[1], &options), &context);
                previous = document;
            }
        }
    }
}
