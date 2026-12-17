//! What a whole-document step after rendering needs from the render
//! hooks (decision 0081): each node's source span, slots a hook leaves
//! for HTML it can only know once the render is over, and a render
//! started from inside a hook.
//!
//! The test extensions stand for application behavior written only
//! against the public extension API: identifiers taken from the
//! heading as written that avoid the identifiers the document's own
//! raw HTML uses, a table of contents placed before the headings it
//! lists, and transclusion of another document.

use std::sync::{Arc, Mutex};

use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    AttrValue, CoreNode, Extension, Options, OverrideChildren, is_slot_key, slot,
};
use zmark_core::parser::parse_with;

fn html(source: &str, options: &Options) -> String {
    let document = parse_with(source, options);
    render_with(&document, options)
}

fn attr_str<'a>(node: &'a CoreNode<'_>, name: &str) -> Option<&'a str> {
    node.attrs
        .iter()
        .find(|(key, _)| key == name)
        .and_then(|(_, value)| match value {
            AttrValue::Str(text) => Some(text.as_str()),
            _ => None,
        })
}

// ---------------------------------------------------------------------------
// Source spans.
// ---------------------------------------------------------------------------

/// Records each heading's and link's source text, and renders nothing
/// differently.
#[derive(Default)]
struct Sources(Mutex<Vec<(String, String)>>);

impl Extension for Sources {
    fn name(&self) -> &str {
        "sources"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["heading".into(), "link".into(), "code_span".into()]
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        _children: &mut OverrideChildren<'_, '_>,
        _out: &mut String,
    ) -> bool {
        let text = node
            .source_text()
            .expect("a parsed node's span is in its source");
        assert_eq!(&node.source[node.span.start..node.span.end], text);
        self.0
            .lock()
            .unwrap()
            .push((node.kind.to_owned(), text.to_owned()));
        false
    }
}

#[test]
fn a_kind_hook_gets_each_nodes_source_text() {
    let sources = Arc::new(Sources::default());
    let mut options = Options::new();
    options.extension(sources.clone());
    options.extension(zmark_ext::math());
    let source = "# Café {{name}} $x^2$ #\n\n> ## Quoted [link](a.md)\n\nTitle `code`\n===\n";
    assert_eq!(
        html(source, &options),
        html(source, &{
            let mut plain = Options::new();
            plain.extension(zmark_ext::math());
            plain
        }),
        "a hook that only reads changes nothing"
    );
    assert_eq!(
        *sources.0.lock().unwrap(),
        [
            ("heading", "# Café {{name}} $x^2$ #"),
            ("link", "[link](a.md)"),
            ("heading", "## Quoted [link](a.md)"),
            ("code_span", "`code`"),
            ("heading", "Title `code`\n==="),
        ]
        .map(|(kind, text)| (kind.to_owned(), text.to_owned()))
    );
}

// ---------------------------------------------------------------------------
// Slots filled after the render.
// ---------------------------------------------------------------------------

/// What `Contents` collects while a document renders.
#[derive(Default)]
struct Collected {
    /// Each heading's level, its text as written and its HTML.
    headings: Vec<(u8, String, String)>,
    /// The identifiers the document's raw HTML uses.
    taken: Vec<String>,
    /// Each heading's identifier, `None` for a heading whose text
    /// gives no slug; worked out at the first fill.
    ids: Option<Vec<Option<String>>>,
}

/// Heading identifiers from the heading as written, skipping the ones
/// raw HTML anywhere in the document uses and giving none to a heading
/// with no letters or digits, and a table of contents (a `[TOC]`
/// paragraph) that lists headings it comes before.
#[derive(Default)]
struct Contents(Mutex<Collected>);

/// A slug: letters and digits lowercased, spaces and hyphens as
/// hyphens, everything else dropped.
fn slug(text: &str) -> String {
    text.chars()
        .filter_map(|ch| match ch {
            ' ' | '-' => Some('-'),
            ch if ch.is_alphanumeric() => Some(ch.to_ascii_lowercase()),
            _ => None,
        })
        .collect::<String>()
        .trim_matches('-')
        .to_owned()
}

impl Contents {
    fn ids(collected: &mut Collected) -> &[Option<String>] {
        if collected.ids.is_none() {
            let mut used = collected.taken.clone();
            let mut ids = Vec::new();
            for (_, text, _) in &collected.headings {
                let base = slug(text);
                if base.is_empty() {
                    ids.push(None);
                    continue;
                }
                let mut id = base.clone();
                let mut n = 0;
                while used.contains(&id) {
                    n += 1;
                    id = format!("{base}-{n}");
                }
                used.push(id.clone());
                ids.push(Some(id));
            }
            collected.ids = Some(ids);
        }
        collected.ids.as_deref().unwrap_or_default()
    }
}

impl Extension for Contents {
    fn name(&self) -> &str {
        "contents"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec![
            "heading".into(),
            "paragraph".into(),
            "html_block".into(),
            "inline_html".into(),
        ]
    }

    fn begin_render(&self) {
        *self.0.lock().unwrap() = Collected::default();
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        match node.kind {
            "heading" => {
                let Some(AttrValue::Int(level)) = node
                    .attrs
                    .iter()
                    .find(|(name, _)| name == "level")
                    .map(|(_, value)| value)
                else {
                    return false;
                };
                let level = u8::try_from(*level).unwrap();
                let written = node.source_text().unwrap_or_default();
                let written = written.trim_start_matches('#').trim().to_owned();
                let mut inner = String::new();
                while children.render_next(&mut inner) {}
                let mut collected = self.0.lock().unwrap();
                let index = collected.headings.len();
                out.push_str(&format!("<h{level}"));
                out.push_str(&slot(&format!("heading:{index}")).unwrap());
                out.push_str(&format!(">{inner}</h{level}>\n"));
                collected.headings.push((level, written, inner));
                true
            }
            "paragraph" if node.source_text() == Some("[TOC]") => {
                out.push_str(&slot("toc").unwrap());
                out.push('\n');
                true
            }
            "html_block" | "inline_html" => {
                let literal = attr_str(node, "literal").unwrap_or_default();
                let mut rest = literal;
                while let Some(at) = rest.find("id=\"") {
                    rest = &rest[at + 4..];
                    let end = rest.find('"').unwrap_or(rest.len());
                    self.0.lock().unwrap().taken.push(rest[..end].to_owned());
                }
                false
            }
            _ => false,
        }
    }

    fn fills_slots(&self) -> bool {
        true
    }

    fn fill_slot(&self, key: &str, out: &mut String) -> bool {
        let mut collected = self.0.lock().unwrap();
        let ids = Self::ids(&mut collected).to_vec();
        if key == "toc" {
            out.push_str("<nav><ul>\n");
            for ((level, _, inner), id) in collected.headings.iter().zip(&ids) {
                match id {
                    Some(id) => out.push_str(&format!(
                        "<li class=\"h{level}\"><a href=\"#{id}\">{inner}</a></li>\n"
                    )),
                    None => out.push_str(&format!("<li class=\"h{level}\">{inner}</li>\n")),
                }
            }
            out.push_str("</ul></nav>");
            return true;
        }
        let Some(index) = key
            .strip_prefix("heading:")
            .and_then(|n| n.parse::<usize>().ok())
        else {
            return false;
        };
        if let Some(Some(id)) = ids.get(index) {
            out.push_str(&format!(" id=\"{id}\""));
        }
        true
    }
}

#[test]
fn slots_carry_a_table_of_contents_and_identifiers_known_only_after_the_render() {
    let mut options = Options::new();
    options.extension(Arc::new(Contents::default()));
    let source = "[TOC]\n\n# Intro {{name}}\n\n## Intro {{name}}\n\n## 🎉\n\n\
                  <div id=\"intro-name\"></div>\n";
    assert_eq!(
        html(source, &options),
        "<nav><ul>\n\
         <li class=\"h1\"><a href=\"#intro-name-1\">Intro {{name}}</a></li>\n\
         <li class=\"h2\"><a href=\"#intro-name-2\">Intro {{name}}</a></li>\n\
         <li class=\"h2\">🎉</li>\n\
         </ul></nav>\n\
         <h1 id=\"intro-name-1\">Intro {{name}}</h1>\n\
         <h2 id=\"intro-name-2\">Intro {{name}}</h2>\n\
         <h2>🎉</h2>\n\
         <div id=\"intro-name\"></div>\n"
    );
}

#[test]
fn the_same_extension_fills_each_render_afresh() {
    let mut options = Options::new();
    options.extension(Arc::new(Contents::default()));
    let first = html("[TOC]\n\n# One\n", &options);
    let second = html("[TOC]\n\n# Two\n", &options);
    assert!(first.contains("#one") && !first.contains("two"), "{first}");
    assert!(
        second.contains("#two") && !second.contains("one"),
        "{second}"
    );
}

#[test]
fn a_session_fills_slots_like_a_one_shot_render() {
    let mut options = Options::new();
    options.extension(Arc::new(Contents::default()));
    let mut session = zmark_core::Session::new();
    for source in [
        "[TOC]\n\n# One\n",
        "[TOC]\n\n# Two\n\n## Three\n",
        "plain\n",
    ] {
        let expected = html(source, &options);
        assert_eq!(session.to_html(source, &options).unwrap(), expected);
        let document = session.parse(source, &options);
        assert_eq!(session.render_html(&document, &options), expected);
        session.recycle(document);
    }
}

#[test]
fn a_document_cannot_write_a_slot() {
    let mut options = Options::new();
    options.extension(Arc::new(Contents::default()));
    // The parser turns each NUL into U+FFFD, so the would-be slot is
    // text and the filler never sees it.
    assert_eq!(
        html("a \0toc\0 b\n", &options),
        "<p>a \u{FFFD}toc\u{FFFD} b</p>\n"
    );
    assert_eq!(
        html("`\0toc\0`\n\n<p>\0toc\0</p>\n", &options),
        "<p><code>\u{FFFD}toc\u{FFFD}</code></p>\n<p>\u{FFFD}toc\u{FFFD}</p>\n"
    );
}

/// Writes whatever its paragraph's source says after `say `, verbatim:
/// a way to put any slot, or a stray mark, in hook output.
struct Say;

impl Extension for Say {
    fn name(&self) -> &str {
        "say"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["paragraph".into()]
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        _children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        let Some(text) = node
            .source_text()
            .and_then(|text| text.strip_prefix("say "))
        else {
            return false;
        };
        // `~` stands for the slot mark the source cannot hold.
        out.push_str(&text.replace('~', "\0"));
        out.push('\n');
        true
    }
}

/// Fills `key` with `html`; declines every other key.
struct Fill {
    name: &'static str,
    key: &'static str,
    html: &'static str,
}

impl Extension for Fill {
    fn name(&self) -> &str {
        self.name
    }

    fn fills_slots(&self) -> bool {
        true
    }

    fn fill_slot(&self, key: &str, out: &mut String) -> bool {
        let mark = out.len();
        // Written before declining, to show a decline's output goes.
        out.push_str("partial");
        if key != self.key {
            return false;
        }
        out.truncate(mark);
        out.push_str(self.html);
        true
    }
}

fn say_with(fillers: Vec<Fill>) -> Options {
    let mut options = Options::new();
    options.extension(Arc::new(Say));
    for fill in fillers {
        options.extension(Arc::new(fill));
    }
    options
}

#[test]
fn fillers_are_offered_a_slot_in_registration_order() {
    let options = say_with(vec![
        Fill {
            name: "a",
            key: "x",
            html: "<i>a</i>",
        },
        Fill {
            name: "b",
            key: "y",
            html: "<i>b</i>",
        },
        Fill {
            name: "c",
            key: "y",
            html: "<i>c</i>",
        },
    ]);
    assert_eq!(
        html("say [~x~|~y~|~z~]\n", &options),
        "[<i>a</i>|<i>b</i>|]\n",
        "x is a's, y is b's before c's, and z is no one's"
    );
}

#[test]
fn a_stray_mark_becomes_a_replacement_character() {
    let options = say_with(vec![Fill {
        name: "a",
        key: "x",
        html: "<i>a</i>",
    }]);
    assert_eq!(html("say ~\n", &options), "\u{FFFD}\n");
    assert_eq!(html("say ~x\n", &options), "\u{FFFD}x\n");
    // Not a key: the first mark is a stray, the second opens `x`.
    assert_eq!(
        html("say ~not a key~x~\n", &options),
        "\u{FFFD}not a key<i>a</i>\n"
    );
    assert_eq!(html("say ~~x~\n", &options), "\u{FFFD}<i>a</i>\n");
}

#[test]
fn a_fillers_output_is_final() {
    let options = say_with(vec![
        Fill {
            name: "a",
            key: "x",
            html: "<b>\0y\0</b>",
        },
        Fill {
            name: "b",
            key: "y",
            html: "never",
        },
    ]);
    assert_eq!(html("say ~x~\n", &options), "<b>\u{FFFD}y\u{FFFD}</b>\n");
}

#[test]
fn without_a_filler_the_output_is_left_alone() {
    let mut options = Options::new();
    options.extension(Arc::new(Say));
    assert_eq!(html("say ~x~ ~\n", &options), "\0x\0 \0\n");
}

#[test]
fn slot_keys_are_short_and_plain() {
    for key in ["toc", "heading:12", "a-b_c.d/e", &"k".repeat(128)] {
        assert!(is_slot_key(key), "{key}");
        assert_eq!(slot(key).unwrap(), format!("\0{key}\0"));
    }
    for key in ["", "a b", "a\0", "<", "é", &"k".repeat(129)] {
        assert!(!is_slot_key(key), "{key:?}");
        assert_eq!(slot(key), None);
    }
}

// ---------------------------------------------------------------------------
// A render started from inside a hook.
// ---------------------------------------------------------------------------

/// Transclusion: a paragraph `/embed` renders another document with
/// options of its own, nested `max` deep at most.
struct Embed {
    depth: usize,
    max: usize,
}

impl Extension for Embed {
    fn name(&self) -> &str {
        "embed"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["paragraph".into()]
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        _children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        if node.source_text() != Some("/embed") {
            return false;
        }
        if self.depth == self.max {
            out.push_str("<p>too deep</p>\n");
            return true;
        }
        let mut inner = Options::new();
        inner.extension(Arc::new(Embed {
            depth: self.depth + 1,
            max: self.max,
        }));
        inner.extension(Arc::new(Contents::default()));
        let source = format!("[TOC]\n\n# Level {}\n\n/embed\n", self.depth + 1);
        let document = parse_with(&source, &inner);
        out.push_str("<section>\n");
        out.push_str(&render_with(&document, &inner));
        out.push_str("</section>\n");
        true
    }
}

#[test]
fn a_hook_renders_an_embedded_document_with_its_own_options() {
    let mut options = Options::new();
    options.extension(Arc::new(Embed { depth: 0, max: 2 }));
    options.extension(Arc::new(Contents::default()));
    let out = html("[TOC]\n\n# Top\n\n/embed\n", &options);
    assert_eq!(
        out,
        "<nav><ul>\n<li class=\"h1\"><a href=\"#top\">Top</a></li>\n</ul></nav>\n\
         <h1 id=\"top\">Top</h1>\n\
         <section>\n\
         <nav><ul>\n<li class=\"h1\"><a href=\"#level-1\">Level 1</a></li>\n</ul></nav>\n\
         <h1 id=\"level-1\">Level 1</h1>\n\
         <section>\n\
         <nav><ul>\n<li class=\"h1\"><a href=\"#level-2\">Level 2</a></li>\n</ul></nav>\n\
         <h1 id=\"level-2\">Level 2</h1>\n\
         <p>too deep</p>\n\
         </section>\n\
         </section>\n",
        "each render fills its own slots and lists only its own headings"
    );
}

/// Renders `/again` paragraphs by rendering a fixed document with the
/// very options this render uses, once.
struct Again {
    options: Mutex<Option<Options>>,
}

impl Extension for Again {
    fn name(&self) -> &str {
        "again"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["paragraph".into()]
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        _children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        if node.source_text() != Some("/again") {
            return false;
        }
        // Taken out for the nested render, so the nested `/again`
        // finds none and renders as a paragraph.
        let Some(options) = self.options.lock().unwrap().take() else {
            return false;
        };
        out.push_str(&html("*nested*\n\n/again\n", &options));
        *self.options.lock().unwrap() = Some(options);
        true
    }
}

#[test]
fn a_hook_renders_with_the_options_of_the_render_it_is_in() {
    let again = Arc::new(Again {
        options: Mutex::new(None),
    });
    let mut options = Options::new();
    options.extension(again.clone());
    *again.options.lock().unwrap() = Some(options.clone());
    assert_eq!(
        html("a\n\n/again\n\nb\n", &options),
        "<p>a</p>\n<p><em>nested</em></p>\n<p>/again</p>\n<p>b</p>\n"
    );
}
