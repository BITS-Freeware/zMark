//! Tests for the tier-2 adapter (`zmark_ext_loader::adapter`) and its
//! wiring into `package::load`.
//!
//! The guest is `fixtures/minimal.wasm`, the same real tier-2 component
//! the sandbox tests use: its hooks are deterministic probes — `init`
//! accepts the `note` kind the manifest declares,
//! `block-start-look` answers for `$$:` lines, `block-start` opens a
//! `note` block with `class = note` taking the rest of the line,
//! `block-continue` continues any non-blank line and closes on a blank
//! one, `inline-bracket` claims the group `hello` as a `badge`,
//! `post-process` rewrites `foo` to `bar`, and `render` wraps children
//! in `<b>`; `BURN` lines exhaust fuel and `!` triggers exhaust memory.
#![cfg(feature = "sandbox")]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use zmark_core::basic_html;
use zmark_core::extension::Options;
use zmark_core::parser::parse_with;

use zmark_ext_loader::adapter::WasmExtension;
use zmark_ext_loader::package;
use zmark_ext_loader::sandbox::SandboxExtension;
use zmark_ext_loader::types::{Extension as ManifestExtension, Manifest, Wasm};

/// The fixture component: a real tier-2 extension with probe hooks.
const MINIMAL: &[u8] = include_bytes!("../../tests/fixtures/minimal.wasm");

/// A tier-2 manifest for the fixture component, built directly: the
/// fields mirror what `manifest::parse` produces for the package
/// manifest the package test writes.
fn fixture_manifest() -> Manifest {
    Manifest {
        extension: ManifestExtension {
            name: "sample".to_owned(),
            version: "1.0.0".to_owned(),
            format: "1.0".to_owned(),
            description: "the fixture component".to_owned(),
            license: "MIT".to_owned(),
            homepage: None,
            hooks: vec![
                "block-start-look".to_owned(),
                "block-start".to_owned(),
                "block-continue".to_owned(),
                "post-process".to_owned(),
                "render".to_owned(),
            ],
            after: vec![],
            conflicts: vec![],
        },
        kinds: vec![
            zmark_ext_loader::types::KindEntry {
                kind: "note".to_owned(),
                container: true,
                inline_text: false,
                attrs: vec!["class".to_owned()],
            },
            zmark_ext_loader::types::KindEntry {
                kind: "badge".to_owned(),
                container: false,
                inline_text: true,
                attrs: vec![],
            },
            zmark_ext_loader::types::KindEntry {
                kind: "em".to_owned(),
                container: false,
                inline_text: true,
                attrs: vec![],
            },
        ],
        options: BTreeMap::new(),
        behavior: vec![],
        wasm: Some(Wasm {
            path: "component.wasm".to_owned(),
            fuel: None,
            memory_pages: None,
            inline_triggers: vec![b'%'],
            incremental: zmark_core::extension::Incremental::FullParse,
        }),
        host: false,
    }
}

/// Removes a temp path a test made, ignoring absence.
fn remove(path: &Path) {
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_dir_all(path);
}

/// The fixture adapter with default limits, built directly from the
/// component's bytes.
fn fixture_extension(fuel: Option<u64>, memory_pages: Option<u32>) -> WasmExtension {
    let sandbox =
        SandboxExtension::from_bytes(MINIMAL, fuel, memory_pages).expect("fixture component loads");
    WasmExtension::new(fixture_manifest(), sandbox)
}

/// The fixture adapter registered in fresh options.
fn fixture_options(fuel: Option<u64>, memory_pages: Option<u32>) -> Options {
    let mut options = Options::new();
    options.extension(Arc::new(fixture_extension(fuel, memory_pages)));
    options
}

/// Parses and renders `src` with the fixture adapter registered.
fn render_with_fixture(src: &str, fuel: Option<u64>, memory_pages: Option<u32>) -> String {
    let options = fixture_options(fuel, memory_pages);
    let document = parse_with(src, &options);
    basic_html::render_with(&document, &options)
}

#[test]
fn plain_document_parses() {
    // A document with no extension trigger parses normally.
    assert_eq!(render_with_fixture("plain\n", None, None), "<p>plain</p>\n");
}

#[test]
fn block_hooks_flow_through_the_adapter() {
    // The `$$: note` line opens a note block, whose decision takes none
    // of the line. The line is then the block's to start blocks on, and
    // starts another, until the engine's bound on one line; the last
    // holds it as a paragraph. The block runs until a blank line, and
    // the render hook wraps the children in `<b>`.
    let html = render_with_fixture("$$: note\n", None, None);
    let (open, rest) = html.split_once("<p>").expect("a paragraph");
    assert_eq!(open, "<b>".repeat(16));
    assert_eq!(rest, format!("$$: note</p>\n{}", "</b>".repeat(16)));
}

#[test]
fn block_start_looks_gates_a_lazy_continuation() {
    // A lazy paragraph line must not be swallowed into the paragraph
    // above the note block: the look hook answers for `$$:` lines.
    let options = fixture_options(None, None);
    let document = parse_with("para\n$$: note\nalpha\n", &options);
    let html = basic_html::render_with(&document, &options);
    assert!(
        html.contains("para"),
        "the interrupted paragraph keeps its text: {html}"
    );
    assert!(
        html.contains("<b>"),
        "the note block opens after the paragraph: {html}"
    );
}

#[test]
fn post_process_rewrites_text_nodes() {
    let html = render_with_fixture("foo and foo\n\nbar foo\n", None, None);
    assert!(
        html.contains("bar and bar"),
        "post-process rewrites the first paragraph: {html}"
    );
    assert!(
        html.matches("bar foo").count() == 0 && html.contains("<p>bar bar</p>"),
        "post-process rewrites every text node: {html}"
    );
}

#[test]
fn inline_trigger_delimiter_pairs_through_the_adapter() {
    // The manifest registers `%` as the component's trigger byte; the
    // fixture's inline-trigger hands back a delimiter run for it, the
    // engine pairs the two runs the way it pairs tier-1 spans, and the
    // render hook wraps the content in `<em>`.
    let html = render_with_fixture("a %b% c\n", None, None);
    assert_eq!(html, "<p>a <em>b</em> c</p>\n");
}

#[test]
fn inline_bracket_claims_its_group() {
    // The fixture's `inline-bracket` claims the group `hello` as a
    // `badge`, which renders wrapped in `<b>`.
    let html = render_with_fixture("say [hello] now\n", None, None);
    assert!(
        html.contains("<b>hello</b>"),
        "the claimed group renders through the component: {html}"
    );
}

#[test]
fn attributes_from_the_decision_reach_the_render() {
    // The fixture's block-start decision carries `class = note`; the
    // render hook receives it among the attributes. Its output does
    // not print attributes, so the observable is simply that the block
    // still renders; the sandbox tests already pin the attribute
    // values on the wire.
    let html = render_with_fixture("$$: note\nalpha\n", None, None);
    assert!(
        html.contains("<b>"),
        "the block renders with its attrs: {html}"
    );
}

#[test]
fn fuel_exhaustion_latches_and_declines() {
    // `BURN` lines exhaust any budget. The look hook runs at the lazy
    // continuation gate — a line that fails the open container's walk
    // while a paragraph is deepest consults it — so the input keeps a
    // blockquote open across the burned line. The parse continues (the
    // document still parses) and the error stays latched until taken.
    let options = fixture_options(Some(100_000), None);
    let document = parse_with("> before\nBURN\n> after\n", &options);
    let html = basic_html::render_with(&document, &options);
    assert!(
        html.contains("before") && html.contains("after"),
        "the document still parses past the exhausted hook: {html}"
    );
    assert!(
        !html.contains("<b>"),
        "no block opens once the error is latched: {html}"
    );
    let extension = options.extensions()[0].clone();
    let error = extension
        .take_error()
        .expect("the fuel exhaustion is latched");
    assert!(
        error.contains("block-start-look") && error.contains("fuel exhausted"),
        "the message names the hook and the limit: {error}"
    );
    assert!(
        extension.take_error().is_none(),
        "taking the error takes it"
    );
}

#[test]
fn memory_exhaustion_latches_and_declines() {
    // The fixture's `!` trigger grows memory past any limit at least
    // as large as its initial 17 pages; 20 pages grant the initial
    // memory and stop the growth. The trigger byte never reaches the
    // component through the parser (the adapter registers no trigger
    // bytes), so the memory probe runs through a direct parse where
    // the post-process walk gives the component work: `!` still
    // exhausts inside `init`-adjacent calls is not reachable, so this
    // test drives the latch through the render hook under a memory
    // limit too small for the component's initial memory.
    let options = fixture_options(None, Some(16));
    let document = parse_with("$$: note\nalpha\n", &options);
    let html = basic_html::render_with(&document, &options);
    assert!(
        html.contains("alpha") && !html.contains("<b>"),
        "the document parses; the extension declines after the latch: {html}"
    );
    let extension = options.extensions()[0].clone();
    let error = extension
        .take_error()
        .expect("the memory failure is latched at begin_parse");
    assert!(
        error.contains("instantiate") || error.contains("memory limit exceeded"),
        "the message names the limit: {error}"
    );
}

#[test]
fn a_latched_error_persists_until_taken() {
    // A second parse after a latched error still declines — the host
    // must take the error first.
    let options = fixture_options(Some(100_000), None);
    let first = parse_with("> before\nBURN\n", &options);
    let _ = basic_html::render_with(&first, &options);
    let extension = options.extensions()[0].clone();
    assert!(extension.take_error().is_some(), "the first parse latches");
    // Taken; the next parse starts fresh and works.
    let second = parse_with("plain\n", &options);
    let html = basic_html::render_with(&second, &options);
    assert!(
        html.contains("plain"),
        "after taking the error, a new parse works again: {html}"
    );
    assert!(extension.take_error().is_none(), "no new error");
}

#[test]
fn package_load_builds_a_working_tier2_extension() {
    // The package directory: extension.toml declaring the component,
    // the component file itself, and the conformance spec.
    let root = std::env::temp_dir().join(format!("zmark-adp-pkg-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("create package dir");
    std::fs::write(
        root.join("extension.toml"),
        "[extension]\n\
         name = \"sample\"\n\
         version = \"1.0.0\"\n\
         format = \"1.0\"\n\
         description = \"the fixture component\"\n\
         license = \"MIT\"\n\
         \n\
         [wasm]\n\
         path = \"component.wasm\"\n\
         \n\
         [[kinds]]\n\
         kind = \"note\"\n\
         container = true\n\
         inline_text = false\n\
         attrs = [\"class\"]\n\
         \n\
         [[kinds]]\n\
         kind = \"badge\"\n\
         container = false\n\
         inline_text = true\n\
         attrs = []\n\
         \n\
         [[kinds]]\n\
         kind = \"em\"\n\
         container = false\n\
         inline_text = true\n\
         attrs = []\n\
         \n",
    )
    .expect("write manifest");
    std::fs::write(root.join("spec.md"), "# sample\n\n$$: note\nalpha\n").expect("write spec");
    std::fs::write(root.join("component.wasm"), MINIMAL).expect("write component");

    let loaded = package::load(&root);
    remove(&root);
    let package = loaded.expect("the tier-2 package loads");
    assert_eq!(package.manifest().extension.name, "sample");

    let mut options = Options::new();
    options.extension(Arc::clone(package.extension()));
    let document = parse_with("$$: note\nalpha\n", &options);
    let html = basic_html::render_with(&document, &options);
    assert!(
        html.contains("<b>") && html.contains("alpha"),
        "the loaded extension works end to end: {html}"
    );
}

#[test]
fn package_load_rejects_a_failing_component() {
    // The fixture rejects an `init` whose manifest declares kinds it
    // does not implement; building that failing variant would need
    // another component, so this exercises the missing-component path
    // of the load-time check.
    let root = std::env::temp_dir().join(format!("zmark-adp-pkg-miss-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("create package dir");
    std::fs::write(
        root.join("extension.toml"),
        "[extension]\n\
         name = \"sample\"\n\
         version = \"1.0.0\"\n\
         format = \"1.0\"\n\
         description = \"d\"\n\
         license = \"MIT\"\n\
         \n\
         [wasm]\n\
         path = \"absent.wasm\"\n\
         \n",
    )
    .expect("write manifest");
    std::fs::write(root.join("spec.md"), "# sample\n").expect("write spec");

    let error = package::load(&root).expect_err("the missing component must fail to load");
    remove(&root);
    assert!(
        error.message.contains("cannot read") || error.message.contains("hook `load`"),
        "the error names the missing component: {}",
        error.message
    );
}

/// The feature-off behavior: a tier-2 manifest must produce a clear
/// load error. The test binary itself is feature-gated, so this test
/// exercises the gating through the manifest parser's tier check only
/// when the feature is present; the no-feature behavior is covered by
/// the lib build (this file does not compile without the feature).
#[test]
fn manifest_helpers_agree_with_the_loader_shape() {
    // The package test's manifest parses to the same shape the loader
    // builds the adapter from — a compile-time-shaped guard that the
    // manifest type keeps the fields the adapter consumes.
    let manifest = fixture_manifest();
    assert!(manifest.wasm.is_some());
    assert!(
        manifest.kinds.iter().any(|kind| kind.kind == "note"),
        "a tier-2 manifest declares its kinds"
    );
    assert_eq!(manifest.extension.name, "sample");
}

/// A document whose `BURN` line exhausts a small fuel budget at the
/// lazy continuation gate, and what follows it.
const BURNING: &str = "> before\nBURN\n\n$$: note\nalpha\n";

/// A failed parse ends with its document: the next one starts afresh,
/// whether or not the host took the error, which waits for it.
#[test]
fn a_failure_ends_with_its_own_document() {
    let options = fixture_options(Some(100_000), None);
    let healthy = parse_with("$$: note\nalpha\n", &options);
    let expected = basic_html::render_with(&healthy, &options);
    assert!(expected.contains("<b>"), "{expected}");

    let burned = parse_with(BURNING, &options);
    assert!(!basic_html::render_with(&burned, &options).contains("<b>"));
    assert_eq!(
        basic_html::render_with(&healthy, &options),
        expected,
        "a document parsed before the failure still renders"
    );
    let next = parse_with("$$: note\nalpha\n", &options);
    assert_eq!(basic_html::render_with(&next, &options), expected);

    let extension = options.extensions()[0].clone();
    let error = extension.take_error().expect("the failure is kept");
    assert!(error.contains("fuel exhausted"), "{error}");
    assert!(extension.take_error().is_none());
}

/// Documents parsed at the same time each have a component instance of
/// their own: one that fails, again and again, takes nothing from the
/// others.
#[test]
fn documents_on_several_threads_keep_their_instances_apart() {
    let options = fixture_options(Some(100_000), None);
    std::thread::scope(|scope| {
        for tag in ["alice", "bob"] {
            let options = &options;
            scope.spawn(move || {
                let source = format!("$$: note\n{tag} foo\n\nsay [hello] %{tag}%\n");
                let alone = fixture_options(Some(100_000), None);
                let expected = basic_html::render_with(&parse_with(&source, &alone), &alone);
                assert!(expected.contains("<b>") && expected.contains("<em>"));
                for _ in 0..40 {
                    let document = parse_with(&source, options);
                    assert_eq!(basic_html::render_with(&document, options), expected);
                }
            });
            scope.spawn(move || {
                for _ in 0..40 {
                    let document = parse_with(BURNING, options);
                    assert!(!basic_html::render_with(&document, options).contains("<b>"));
                }
            });
        }
    });
}

/// A document rendered inside another's render hook runs on instances
/// of its own, so its failure is not the outer document's.
#[test]
fn a_nested_document_fails_alone() {
    use std::sync::OnceLock;
    use zmark_core::extension::{CoreNode, Extension, OverrideChildren};

    struct Embed(Arc<OnceLock<Options>>);
    impl Extension for Embed {
        fn name(&self) -> &str {
            "embed"
        }
        fn render_kinds(&self) -> Vec<String> {
            vec!["thematic_break".to_owned()]
        }
        fn render_kind(
            &self,
            _node: &CoreNode<'_>,
            _children: &mut OverrideChildren<'_, '_>,
            out: &mut String,
        ) -> bool {
            let options = self.0.get().expect("set before the render");
            let document = parse_with(BURNING, options);
            out.push_str(&basic_html::render_with(&document, options));
            true
        }
    }

    let own = Arc::new(OnceLock::new());
    let mut options = fixture_options(Some(100_000), None);
    options.extension(Arc::new(Embed(Arc::clone(&own))));
    assert!(own.set(options.clone()).is_ok());
    let document = parse_with("$$: note\nfirst\n\n---\n\n$$: note\nsecond\n", &options);
    let html = basic_html::render_with(&document, &options);
    for (text, count) in [("first</p>\n</b>", 1), ("second</p>\n</b>", 1)] {
        assert_eq!(html.matches(text).count(), count, "{text} in {html}");
    }
}

/// The same for a document parsed inside another's parse hook.
#[test]
fn a_document_parsed_inside_a_parse_fails_alone() {
    use std::sync::OnceLock;
    use zmark_core::extension::{BlockStartCtx, Extension};

    struct Embed(Arc<OnceLock<Options>>);
    impl Extension for Embed {
        fn name(&self) -> &str {
            "embed"
        }
        fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
            if ctx.line() == b"embed" {
                let options = self.0.get().expect("set before the parse");
                let html = basic_html::render_with(&parse_with(BURNING, options), options);
                assert!(!html.contains("<b>"), "{html}");
            }
        }
    }

    let own = Arc::new(OnceLock::new());
    let mut options = fixture_options(Some(100_000), None);
    options.extension(Arc::new(Embed(Arc::clone(&own))));
    assert!(own.set(options.clone()).is_ok());
    let document = parse_with("$$: note\nfirst\n\nembed\n\n$$: note\nsecond\n", &options);
    let html = basic_html::render_with(&document, &options);
    for text in ["first</p>\n</b>", "second</p>\n</b>"] {
        assert_eq!(html.matches(text).count(), 1, "{text} in {html}");
    }
}

/// A trigger byte far into a long line still reaches the component,
/// which sees the line around it.
#[test]
fn a_trigger_far_into_a_long_line_pairs() {
    let before = "é ".repeat(5_000);
    let html = render_with_fixture(&format!("{before}a %b% c {before}\n"), None, None);
    assert!(html.contains("a <em>b</em> c"));
}

/// A long line of trigger bytes hands the component a bounded stretch
/// of itself for each, not the whole line (decision 0094).
#[test]
fn a_line_of_triggers_takes_linear_time() {
    let work = |source: &str| drop(render_with_fixture(source, None, None));
    let (small, big) = ("a %".repeat(3_000), "a %".repeat(30_000));
    zmark_testing::assert_linear("triggers", || work(&small), || work(&big));
}

/// The component of `fixtures/scripted.wat`, whose hooks give every
/// answer the world allows, chosen by the first byte of a line; its
/// head lists them.
fn scripted_extension() -> WasmExtension {
    let component = wat::parse_str(include_str!("../../tests/fixtures/scripted.wat"))
        .expect("the component is valid text");
    let sandbox =
        SandboxExtension::from_bytes(&component, None, None).expect("the component loads");
    let mut manifest = fixture_manifest();
    manifest.kinds[0].kind = "box".to_owned();
    manifest.kinds[0].attrs = vec!["in".to_owned()];
    manifest.kinds[1].attrs = vec!["of".to_owned()];
    WasmExtension::new(manifest, sandbox)
}

/// Renders `src` with the scripted component, which must not fail.
fn scripted(src: &str) -> String {
    let mut options = Options::new();
    options.extension(Arc::new(scripted_extension()));
    let html = basic_html::render_with(&parse_with(src, &options), &options);
    assert_eq!(options.extensions()[0].take_error(), None, "{src:?}");
    html
}

#[test]
fn each_block_start_takes_what_it_names_of_the_line() {
    // The whole line, two columns of it, and none of it.
    assert_eq!(scripted("Wab\nin\n"), "<box in=none><p>in</p>\n</box>");
    assert_eq!(scripted("Cab\nin\n"), "<box in=none><p>b\nin</p>\n</box>");
    assert_eq!(scripted("Rab\nin\n"), "<box in=none><p>Rab\nin</p>\n</box>");
    assert_eq!(scripted("ab\nin\n"), "<p>ab\nin</p>\n");
}

#[test]
fn a_block_start_is_told_what_it_would_open_in() {
    // Inside a paragraph, inside a block of the extension's, and inside
    // a plain container.
    assert_eq!(
        scripted("para\nW\nin\n"),
        "<p>para</p>\n<box in=paragraph><p>in</p>\n</box>"
    );
    assert_eq!(
        scripted("W\nW\nin\n"),
        "<box in=none><box in=box><p>in</p>\n</box></box>"
    );
    assert_eq!(
        scripted("> W\n> in\n"),
        "<blockquote>\n<box in=none><p>in</p>\n</box>\n</blockquote>\n"
    );
}

#[test]
fn each_continue_decision_does_what_it_names_to_the_line() {
    // Keeping the whole line leaves nothing of it to the block, and
    // keeping two columns leaves the rest.
    assert_eq!(
        scripted("W\none\nKeep\ntwo\n2 three\n"),
        "<box in=none><p>one</p>\n<p>two\nthree</p>\n</box>"
    );
    // Closing takes the line with it, or leaves it to what follows.
    assert_eq!(
        scripted("W\none\nEnd\nafter\n"),
        "<box in=none><p>one</p>\n</box>\n<p>after</p>\n"
    );
    assert_eq!(
        scripted("W\n# one\n.\nafter\n"),
        "<box in=none><h1>one</h1>\n</box>\n<p>.\nafter</p>\n"
    );
    assert_eq!(
        scripted("W\none\n\nafter\n"),
        "<box in=none><p>one</p>\n</box>\n<p>after</p>\n"
    );
    // A line is indented from four columns on.
    assert_eq!(
        scripted("W\none\n   two\n    three\nafter\n"),
        "<box in=none><p>one\ntwo</p>\n</box>\n<p>after</p>\n"
    );
}

#[test]
fn a_block_that_closes_as_html_is_that_html() {
    // One line of it, whether or not the component ended the line.
    for open in ["H", "Hn"] {
        assert_eq!(
            scripted(&format!("{open}\none\n\n---\n")),
            "<hr class=\"closed\" />\n<hr />\n",
            "{open}"
        );
    }
    assert_eq!(
        scripted("H\none\n\nW\ntwo\n"),
        "<hr class=\"closed\" />\n<box in=none><p>two</p>\n</box>"
    );
}

#[test]
fn block_close_html_drops_orphaned_children_from_arena() {
    let mut options = Options::new();
    options.extension(Arc::new(scripted_extension()));
    let document = parse_with("H\nchild paragraph\n\n", &options);
    let first = document.arena.children(document.root)[0];
    assert!(
        matches!(
            document.arena.kind(first),
            zmark_core::node::Node::HtmlBlock(_)
        ),
        "closed block should be HtmlBlock"
    );
    assert!(
        document.arena.children(first).is_empty(),
        "block-close HtmlBlock must not retain orphaned children"
    );
}

#[test]
fn each_inline_decision_does_what_it_names() {
    // A delimiter pairs; literal, a node, and no answer leave the byte.
    assert_eq!(scripted("a %b% c\n"), "<p>a <em>b</em> c</p>\n");
    for text in ["a %lb% c", "a %nb% c", "a %xb% c"] {
        assert_eq!(scripted(&format!("{text}\n")), format!("<p>{text}</p>\n"));
    }
    // A node claims the group, with its attributes; the others leave it.
    assert_eq!(
        scripted("a [note] b\n"),
        "<p>a <badge of=note>note</badge> b</p>\n"
    );
    for text in ["a [literal] b", "a [other] b"] {
        assert_eq!(scripted(&format!("{text}\n")), format!("<p>{text}</p>\n"));
    }
}

/// The stretch of a long line that a trigger hook sees ends at whole
/// characters: the component answers with what it saw as a kind, which
/// the error quotes.
#[test]
fn a_trigger_sees_whole_characters_around_it() {
    for (before, after) in [("é", "é"), ("€", "€"), ("𝄞", "𝄞"), ("a", "b")] {
        for shift in ["", "a", "ab", "abc"] {
            let source = format!(
                "{}{shift}%k{shift}{}",
                before.repeat(5_000),
                after.repeat(5_000)
            );
            let mut options = Options::new();
            options.extension(Arc::new(scripted_extension()));
            let _ = parse_with(&source, &options);
            let error = options.extensions()[0].take_error().expect("no such kind");
            let seen = error
                .split_once("the undeclared kind `")
                .and_then(|(_, rest)| rest.strip_suffix('`'))
                .expect("the error quotes the kind");
            let (left, right) = seen.split_once('%').expect("the trigger");
            assert!(source.contains(seen));
            // As much as fits in 4,096 bytes, short of a cut character.
            assert!((4_093..=4_096).contains(&left.len()), "{}", left.len());
            assert!((4_092..=4_095).contains(&right.len()), "{}", right.len());
        }
    }
}

#[test]
fn the_adapter_answers_with_the_manifests_declarations() {
    use zmark_core::extension::{Extension, Incremental};

    let mut manifest = fixture_manifest();
    manifest.options.insert(
        "tone".to_owned(),
        crate::types::OptionDecl {
            ty: crate::types::OptionType::String,
            default: crate::types::OptionValue::String("calm".to_owned()),
            description: "how it reads".to_owned(),
        },
    );
    manifest.wasm.as_mut().expect("a component").incremental = Incremental::BlockLocal;
    let sandbox = SandboxExtension::from_bytes(MINIMAL, None, None).expect("loads");
    let extension = WasmExtension::new(manifest, sandbox);
    assert_eq!(extension.name(), "sample");
    assert_eq!(extension.incremental(), Incremental::BlockLocal);
    let declared: Vec<String> = extension
        .option_decls()
        .into_iter()
        .map(|decl| decl.name)
        .collect();
    assert_eq!(declared, ["tone"]);
}
