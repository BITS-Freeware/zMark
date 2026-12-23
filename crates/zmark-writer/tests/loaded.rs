//! Round trips with loaded extensions: the writer has no rule for a
//! declarative package's nodes, so it copies each from the source by
//! its span (decision 0058). Every example of the conformance kit's
//! behavior packages must still render the same after writing and
//! write the same a second time.

use zmark_core::basic_html::render_with;
use zmark_core::extension::{Extension, Options, TreeCtx};
use zmark_core::parser::parse_with;
use zmark_spec_harness::parse as parse_spec;
use zmark_writer::{to_common_mark_unverified, to_common_mark_with};

/// Each behavior package: its manifest and its spec file.
const PACKAGES: &[(&str, &str, &str)] = &[
    (
        "attribute-lists",
        include_str!("../../../conformance/behavior/attribute-lists/extension.toml"),
        include_str!("../../../conformance/behavior/attribute-lists/spec.md"),
    ),
    (
        "block-containers",
        include_str!("../../../conformance/behavior/block-containers/extension.toml"),
        include_str!("../../../conformance/behavior/block-containers/spec.md"),
    ),
    (
        "html-filter",
        include_str!("../../../conformance/behavior/html-filter/extension.toml"),
        include_str!("../../../conformance/behavior/html-filter/spec.md"),
    ),
    (
        "inline-spans",
        include_str!("../../../conformance/behavior/inline-spans/extension.toml"),
        include_str!("../../../conformance/behavior/inline-spans/spec.md"),
    ),
    (
        "replacements",
        include_str!("../../../conformance/behavior/replacements/extension.toml"),
        include_str!("../../../conformance/behavior/replacements/spec.md"),
    ),
    (
        "wiki-links",
        include_str!("../../../conformance/behavior/wiki-links/extension.toml"),
        include_str!("../../../conformance/behavior/wiki-links/spec.md"),
    ),
];

/// Options with the package described by `manifest` registered.
fn options(manifest: &str) -> Options {
    let manifest = zmark_ext_loader::manifest::parse(manifest).expect("the manifest parses");
    let mut options = Options::new();
    options.extension(zmark_ext_loader::compile::compile(manifest));
    options
}

#[test]
fn every_behavior_package_example_round_trips() {
    let mut failures = Vec::new();
    for (name, manifest, spec) in PACKAGES {
        let options = options(manifest);
        for example in parse_spec(spec).expect("the spec parses") {
            let source = example.markdown.as_str();
            let first = parse_with(source, &options);
            let html = render_with(&first, &options);
            let written = to_common_mark_with(&first, source, &options);
            let second = parse_with(&written, &options);
            if render_with(&second, &options) != html {
                failures.push(format!(
                    "{name} #{}: html\n{source}\n->\n{written}",
                    example.number
                ));
                continue;
            }
            if to_common_mark_with(&second, &written, &options) != written {
                failures.push(format!("{name} #{}: idempotence\n{source}", example.number));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n---\n"));
}

#[test]
fn a_loaded_span_is_copied_inside_normalized_text() {
    let (_, manifest, _) = PACKAGES
        .iter()
        .find(|(name, _, _)| *name == "inline-spans")
        .expect("the package is listed");
    let options = options(manifest);
    let source = "Title\n=====\n\nSome ==marked== *text*.\n";
    let document = parse_with(source, &options);
    assert_eq!(
        to_common_mark_with(&document, source, &options),
        "# Title\n\nSome ==marked== *text*.\n"
    );
}

/// Claims each list that starts with `*` for itself.
struct Stars;

impl Extension for Stars {
    fn name(&self) -> &str {
        "stars"
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        let own = ctx.options.extensions().iter();
        let own = own
            .map(|extension| extension.name())
            .position(|name| name == "stars");
        for list in ctx.arena.children(ctx.root).to_vec() {
            if ctx.source[ctx.arena.span(list).start..].starts_with('*') {
                ctx.arena
                    .set_extension(list, own.expect("this runs for it"));
            }
        }
    }
}

/// A list an extension claims is copied, so the list after it takes a
/// marker that differs from the one in the source.
#[test]
fn the_list_after_a_claimed_one_differs_from_its_source() {
    let mut options = Options::new();
    options.extension(std::sync::Arc::new(Stars));
    let source = "* a\n\n+ b\n";
    let document = parse_with(source, &options);
    assert_eq!(
        to_common_mark_unverified(&document, source, &options),
        "* a\n\n- b\n"
    );
}
