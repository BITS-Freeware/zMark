//! Regression tests for definition labels and table cell bounds in `zmark-mdast`:
//! - Raw definition labels stripped of container prefixes, normalized `\r`,
//!   and `\0 -> \u{FFFD}`.
//! - `cell_bounds` immediate-preceding-backslash pipe rule and exact
//!   source positions.

use zmark_core::extension::Options;
use zmark_core::parser::parse_with;
use zmark_ext::tables;
use zmark_mdast::{Mdast, to_mdast};

fn first_def_label(node: &Mdast) -> Option<String> {
    match node {
        Mdast::Root(r) => r.children.iter().find_map(first_def_label),
        Mdast::BlockQuote(b) => b.children.iter().find_map(first_def_label),
        Mdast::List(l) => l.children.iter().find_map(first_def_label),
        Mdast::ListItem(i) => i.children.iter().find_map(first_def_label),
        Mdast::Definition(d) => Some(d.label.clone()),
        _ => None,
    }
}

#[test]
fn mdast_definition_labels_clean_prefixes_cr_and_nul() {
    let options = Options::new();
    let cases = [
        ("> [a\n> b]: /u\n", "a\nb"),
        ("- [a\n  b]: /u\n", "a\nb"),
        ("[a\0b]: /u\n", "a\u{FFFD}b"),
        ("[a\n  b\0c]: /a\n", "a\n  b\u{FFFD}c"),
        ("[a\r\nb]: /u\n", "a\nb"),
        ("[a\rb]: /u\n", "a\nb"),
    ];
    for (src, expected_label) in cases {
        let doc = parse_with(src, &options);
        let mdast = to_mdast(src, &doc);
        assert_eq!(
            first_def_label(&mdast).as_deref(),
            Some(expected_label),
            "wrong Definition.label for {src:?}"
        );
    }

    // Many consecutive multiline definitions in one paragraph must all
    // preserve continuation indentation with linear anchor traversal.
    let mut many = String::new();
    for i in 0..500 {
        many.push_str(&format!("[d{i}\n  line{i}]: /u{i}\n"));
    }
    let doc = parse_with(&many, &options);
    let mdast = to_mdast(&many, &doc);
    let Mdast::Root(ref root) = mdast else {
        panic!("expected root");
    };
    assert_eq!(root.children.len(), 500);
    for (i, child) in root.children.iter().enumerate() {
        let Mdast::Definition(def) = child else {
            panic!("expected definition #{i}");
        };
        assert_eq!(def.label, format!("d{i}\n  line{i}"));
    }
}

#[test]
fn mdast_table_cell_bounds_escaped_pipe_after_backslash() {
    let mut options = Options::new();
    options.extension(tables());

    // `\\|` is an escaped pipe in GFM tables (single cell, not two cells).
    let src = "| a \\\\| b |\n| --- |\n| c |\n";
    let doc = parse_with(src, &options);
    let mdast = to_mdast(src, &doc);

    let Mdast::Root(ref root) = mdast else {
        panic!("expected root");
    };
    let Mdast::Table(table) = &root.children[0] else {
        panic!("expected table, got {:?}", root.children);
    };
    assert_eq!(table.children.len(), 2);

    let Mdast::TableRow(header) = &table.children[0] else {
        panic!("expected header row");
    };
    assert_eq!(
        header.children.len(),
        1,
        "expected 1 header cell for `| a \\\\| b |`, got {:?}",
        header.children
    );
    let Mdast::TableCell(cell) = &header.children[0] else {
        panic!("expected table cell");
    };
    assert_eq!(cell.position.start.offset, 0);
    assert_eq!(cell.position.end.offset, 11);
}
