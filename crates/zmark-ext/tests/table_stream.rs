//! Tables render as a stream (decision 0076): each row and cell writes
//! straight into the output. These tests hold the stream to the HTML the
//! capture rendering wrote before it, kept here as an extension that
//! parses as the built-in tables do and renders each node from its
//! children's collected HTML, so every table renders byte for byte as
//! it did, wherever it sits.

use std::sync::Arc;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    AttrValue, BlockContinueCtx, BlockStartCtx, CloseCtx, ContinueOutcome, ExtNode, Extension,
    Incremental, KindDecl, Options, RenderedChild,
};
use zmark_core::parser::parse_with;
use zmark_ext::tables::Tables;

/// The built-in tables, rendered through `render` with collected
/// children, as before decision 0076.
#[derive(Debug)]
struct Collected(Tables);

impl Extension for Collected {
    fn incremental(&self) -> Incremental {
        self.0.incremental()
    }

    fn name(&self) -> &str {
        self.0.name()
    }

    fn kinds(&self) -> Vec<KindDecl> {
        self.0.kinds()
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        self.0.try_start(ctx);
    }

    fn try_continue(&self, ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        self.0.try_continue(ctx)
    }

    fn close(&self, state: &mut dyn std::any::Any, ctx: &mut CloseCtx<'_, '_>) {
        self.0.close(state, ctx);
    }

    fn render(&self, node: &ExtNode, children: &[RenderedChild<'_>], out: &mut String) {
        match node.kind.as_str() {
            "table" => {
                out.push_str("<table>\n");
                let mut body_open = false;
                for child in children {
                    if child.node.is_some_and(head) {
                        out.push_str("<thead>\n");
                        out.push_str(&child.html);
                        out.push_str("\n</thead>");
                    } else {
                        out.push_str(if body_open { "\n" } else { "\n<tbody>\n" });
                        body_open = true;
                        out.push_str(&child.html);
                    }
                }
                out.push_str(if body_open { "\n</tbody>\n" } else { "\n" });
                out.push_str("</table>\n");
            }
            "table_row" => {
                out.push_str("<tr>\n");
                for (index, child) in children.iter().enumerate() {
                    if index > 0 {
                        out.push('\n');
                    }
                    out.push_str(&child.html);
                }
                out.push_str("\n</tr>");
            }
            "table_cell" => {
                let tag = if head(node) { "th" } else { "td" };
                out.push('<');
                out.push_str(tag);
                if let Some((_, AttrValue::Str(align))) =
                    node.attrs.iter().find(|(name, _)| name == "align")
                {
                    out.push_str(" align=\"");
                    out.push_str(align);
                    out.push('"');
                }
                out.push('>');
                for child in children {
                    out.push_str(&child.html);
                }
                out.push_str("</");
                out.push_str(tag);
                out.push('>');
            }
            _ => {}
        }
    }
}

fn head(node: &ExtNode) -> bool {
    node.attrs.iter().any(|(name, value)| {
        name == "head" && matches!(value, AttrValue::Str(text) if text == "true")
    })
}

/// A built-in set, and the same set with the collected tables in the
/// built-in tables' place.
fn option_pair(name: &str) -> (Options, Options) {
    let mut streamed = Options::new();
    let mut collected = Options::new();
    for extension in zmark_ext::by_name(name).expect("a built-in name") {
        streamed.extension(extension.clone());
        if extension.name() == "tables" {
            collected.extension(Arc::new(Collected(Tables)));
        } else {
            collected.extension(extension);
        }
    }
    (streamed, collected)
}

fn assert_same(markdown: &str, pairs: &[(Options, Options)]) -> bool {
    let mut had_table = false;
    for (streamed, collected) in pairs {
        let expected = render_with(&parse_with(markdown, collected), collected);
        let html = render_with(&parse_with(markdown, streamed), streamed);
        assert_eq!(html, expected, "input {markdown:?}");
        had_table |= html.contains("<table>");
    }
    had_table
}

fn pairs() -> Vec<(Options, Options)> {
    ["gfm", "all"].into_iter().map(option_pair).collect()
}

#[test]
fn spec_examples_render_as_before() {
    let pairs = pairs();
    let mut tables = 0;
    for spec in [
        include_str!("../spec/tables.md"),
        include_str!("../spec/strikethrough.md"),
        include_str!("../spec/autolink.md"),
        include_str!("../spec/tasklist.md"),
        include_str!("../spec/footnotes.md"),
        include_str!("../spec/description_lists.md"),
        include_str!("../spec/math.md"),
        include_str!("../spec/wiki_links.md"),
    ] {
        for example in zmark_spec_harness::parse(spec).expect("the spec parses") {
            tables += usize::from(assert_same(&example.markdown, &pairs));
        }
    }
    assert!(tables >= 10, "only {tables} examples held a table");
}

#[test]
fn tables_in_every_container_render_as_before() {
    let pairs = pairs();
    let table = "| a | b |\n|:-|-:|\n| *x* | `y` |\n| ~~z~~ \\| w |\n|\n";
    let cases = [
        table.to_owned(),
        // Header-only, padded, cut, and empty-cell tables.
        "| a | b | c |\n|---|:-:|---|\n".to_owned(),
        "| a | b | c |\n|---|---|---|\n| x |\n| x | y | z | extra |\n||\n".to_owned(),
        "a|b\n-|-\n\n\nx|y\n-|-\n1|2".to_owned(),
        // Containers: lists, ordered and task, quotes, footnotes,
        // description lists.
        format!("- {}", table.replace('\n', "\n  ")),
        format!("1. x\n\n   {}", table.replace('\n', "\n   ")),
        format!("- [ ] {}", table.replace('\n', "\n  ")),
        format!("> {}", table.replace('\n', "\n> ")),
        format!("> - {}", table.replace('\n', "\n>   ")),
        format!("x[^1]\n\n[^1]: {}", table.replace('\n', "\n    ")),
        format!("Term\n: {}", table.replace('\n', "\n  ")),
        // Neighbors: paragraphs, headings, code, and HTML around a table.
        format!("para\n\n{table}after\n\n# h\n{table}```\ncode\n```\n<div>\n\n{table}</div>\n"),
        // Inline content in cells: links, images, autolinks, footnote
        // references, math, raw HTML, breaks.
        "| [l](/u) | ![i](/s \"t\") | www.example.com | x[^n] | $m$ | <b>h</b> |\n\
         |---|---|---|---|---|---|\n| a\\\nb | <br> | `|` | \\| | &amp; | |\n\n[^n]: note\n"
            .to_owned(),
        // NUL bytes, which the parser replaces with three bytes, and
        // multi-byte text.
        "| a\0 | é |\n|---|---|\n| \0x | ü\\|ö |\n".to_owned(),
        // Tables back to back and one at the very end without a newline.
        format!("{table}{table}| q |\n|---|\n| r |"),
    ];
    for case in &cases {
        assert!(assert_same(case, &pairs), "no table in {case:?}");
    }
}

#[test]
fn the_repository_documents_render_as_before() {
    // The benchmark corpus and the repository's own documentation, whose
    // decision records and guides hold many tables.
    let pairs = pairs();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut paths = Vec::new();
    let mut dirs = vec![root.join("bench/corpus"), root.join("docs")];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("the directory is checked in") {
            let path = entry.expect("a directory entry").path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|ext| ext == "md") {
                paths.push(path);
            }
        }
    }
    paths.sort();
    let mut tables = 0;
    for path in &paths {
        let text = std::fs::read_to_string(path).expect("the documents are UTF-8");
        tables += usize::from(assert_same(&text, &pairs));
    }
    assert!(
        tables >= 10,
        "only {tables} of {} documents held a table",
        paths.len()
    );
}
