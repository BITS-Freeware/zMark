//! One `Options` serving several documents at once, on several threads
//! or one inside another's render hook, gives each document the HTML
//! it has alone (decision 0093).

use std::sync::{Arc, OnceLock};

use zmark_core::Session;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{CoreNode, Extension, OptionValue, Options, OverrideChildren};
use zmark_core::parser::parse_with;

/// Every built-in extension.
fn everything() -> Options {
    let mut options = Options::new();
    for name in zmark_ext::BUILTIN_NAMES {
        for extension in zmark_ext::by_name(name).expect("a listed name") {
            if options.by_name(extension.name()).is_none() {
                options.extension(extension);
            }
        }
    }
    options
}

/// A document that uses every built-in, its text marked with `tag` so a
/// piece of it in another document's HTML shows.
fn document(tag: &str) -> String {
    let mut source = format!("# Title {tag}\n\n## Title {tag}\n\n");
    for note in 0..12 {
        source.push_str(&format!(
            "Text {tag} with a note[^{tag}{note}], ~~struck~~ ==marked== $x_{note}$ and \
             www.example.com/{tag}, \"quoted\" -- [[page {tag}]].\n\n"
        ));
    }
    source.push_str(&format!(
        "| {tag} | b |\n| --- | --- |\n| 1 | 2 |\n\n- [ ] task {tag}\n- [x] done\n\n\
         term {tag}\n: meaning\n\n<title>{tag}\n\n"
    ));
    for note in 0..12 {
        source.push_str(&format!(
            "[^{tag}{note}]: Note {note} of {tag}\n\n    More of {tag}.\n\n"
        ));
    }
    source
}

#[test]
fn renders_on_several_threads_keep_their_documents_apart() {
    let options = everything();
    std::thread::scope(|scope| {
        for tag in ["alice", "bob", "carol", "dave"] {
            let options = &options;
            scope.spawn(move || {
                let source = document(tag);
                let alone = everything();
                let expected = render_with(&parse_with(&source, &alone), &alone);
                assert_eq!(expected.matches("<li id=\"fn-").count(), 12);
                let mut session = Session::new();
                for _ in 0..150 {
                    let html = render_with(&parse_with(&source, options), options);
                    assert_eq!(html, expected, "{tag}'s document");
                    let html = session.to_html(&source, options).expect("short input");
                    assert_eq!(html, expected, "{tag}'s document in one call");
                }
            });
        }
    });
}

/// Renders a document of its own, with the options of the render it is
/// in, in the place of a thematic break.
struct Embed(Arc<OnceLock<Options>>);

const EMBEDDED: &str = "Inner[^i]\n\n[^i]: Inner note.\n";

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
        out.push_str(&render_with(&parse_with(EMBEDDED, options), options));
        true
    }
}

#[test]
fn a_document_embedded_by_a_render_hook_keeps_its_own_footnotes() {
    let own = Arc::new(OnceLock::new());
    let mut options = Options::new();
    options.extension(zmark_ext::footnotes());
    options.extension(Arc::new(Embed(Arc::clone(&own))));
    assert!(own.set(options.clone()).is_ok());
    let render = |source: &str| render_with(&parse_with(source, &options), &options);

    let html = render("Outer[^o] and[^p]\n\n[^o]: First.\n\n---\n\n[^p]: Second.\n");
    let expected = render("Outer[^o] and[^p]\n\n[^o]: First.\n\nHERE\n\n[^p]: Second.\n")
        .replace("<p>HERE</p>\n", &render(EMBEDDED));
    assert_eq!(html, expected);
    for (piece, count) in [
        ("<section", 2),
        ("</section>", 2),
        ("First.", 1),
        ("Second.", 1),
    ] {
        assert_eq!(html.matches(piece).count(), count, "{piece} in {html}");
    }
}

/// The id prefix a render writes is the one its own options set,
/// whatever was parsed with the same extension in between.
#[test]
fn an_id_prefix_belongs_to_the_options_of_the_render() {
    let footnotes = zmark_ext::footnotes();
    let prefixed = |prefix: &str| {
        let mut options = Options::new();
        options.extension(Arc::clone(&footnotes));
        options
            .set_extension_option(
                "footnotes",
                "id_prefix",
                OptionValue::String(prefix.to_owned()),
            )
            .expect("a declared option");
        options
    };
    let (alice, bob) = (prefixed("alice-"), prefixed("bob-"));
    let source = "Text[^1]\n\n[^1]: Note.\n";
    let document = parse_with(source, &alice);
    let _ = parse_with(source, &bob);
    let html = render_with(&document, &alice);
    assert!(html.contains("id=\"alice-fn-1\""), "{html}");
    assert!(html.contains("href=\"#alice-fnref-1\""), "{html}");
    assert!(!html.contains("bob-"), "{html}");
}
