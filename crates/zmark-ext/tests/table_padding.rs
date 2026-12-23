//! A short body row is padded with empty cells to the header's width, so
//! a wide header over many one-cell rows asks for rows x columns cells
//! from rows + columns bytes. A table stops taking rows once its padding
//! passes a limit that grows with its own bytes and never exceeds the
//! reference's 524,288 cells (cmark-gfm's `MAX_AUTOCOMPLETED_CELLS`);
//! the rest of the lines become a paragraph, as in the reference
//! (decision 0070).

use zmark_core::basic_html::render_with;
use zmark_core::extension::Options;
use zmark_core::parser::parse_with;

fn gfm() -> Options {
    let mut options = Options::new();
    for extension in zmark_ext::by_name("gfm").expect("the gfm set") {
        options.extension(extension);
    }
    options
}

/// A header of `columns` cells, its delimiter row, then `rows` one-cell
/// body rows, a blank line and a closing line of text.
fn wide(columns: usize, rows: usize) -> String {
    wide_with(columns, rows, "x")
}

/// [`wide`] with `cell` as every body row's one cell.
fn wide_with(columns: usize, rows: usize, cell: &str) -> String {
    let mut src = "|a".repeat(columns);
    src.push('\n');
    src.push_str(&"|-".repeat(columns));
    src.push('\n');
    src.push_str(&format!("|{cell}\n").repeat(rows));
    src.push_str("\nafter\n");
    src
}

#[test]
fn padding_stops_where_the_reference_stops() {
    // 800 columns pad 799 cells a row. Rows of 62 bytes pay for more
    // than that, so the reference's ceiling is what binds: after 657
    // body rows the table has padded 524,943 cells, past 524,288, and
    // the 658th row line starts a paragraph, exactly as cmark-gfm
    // 0.29.0.gfm.13 renders it.
    let cell = "x".repeat(60);
    let html = render_with(&parse_with(&wide_with(800, 800, &cell), &gfm()), &gfm());
    assert_eq!(html.matches("<tr>").count(), 1 + 657);
    let tail = html
        .split("</table>\n")
        .nth(1)
        .expect("text after the table");
    let rest = format!("|{cell}\n").repeat(800 - 657);
    let expected = format!("<p>{}</p>\n<p>after</p>\n", rest.trim_end());
    assert_eq!(tail, expected);
}

#[test]
fn padding_below_the_limit_is_unchanged() {
    // 100 columns over 1,000 rows pad 99,000 cells: every row stays.
    let html = render_with(&parse_with(&wide(100, 1_000), &gfm()), &gfm());
    assert_eq!(html.matches("<tr>").count(), 1 + 1_000);
    assert_eq!(html.matches("<td></td>").count(), 99_000);
    assert!(html.ends_with("</table>\n<p>after</p>\n"));
}

#[test]
fn a_wide_table_cannot_amplify_without_bound() {
    // 24 KiB of input used to render 90 MB of HTML and 9 million nodes.
    let src = wide(3_000, 3_000);
    let html = render_with(&parse_with(&src, &gfm()), &gfm());
    assert!(
        html.len() < 6_000_000,
        "{} bytes of HTML from {} bytes of Markdown",
        html.len(),
        src.len()
    );
}

#[test]
fn many_wide_tables_stay_linear_together() {
    // Each table alone stays under the reference's limit, so only a
    // limit that grows with the table's own bytes bounds them together:
    // 24 KiB of 725 x 725 tables would pad 2.6 million cells unbounded.
    let table = {
        let mut src = wide(725, 725);
        src.push('\n');
        src
    };
    let src = table.repeat(24_576 / table.len() + 1);
    let options = gfm();
    let html = render_with(&parse_with(&src, &options), &options);
    let padded = html.matches("<td></td>").count();
    assert!(
        padded < 53 * src.len(),
        "{padded} padded cells from {} bytes",
        src.len()
    );
}

#[test]
fn the_limit_grows_with_the_table() {
    // 300 columns over one-cell rows: each row pads 299 cells and adds
    // three bytes, so the table takes rows until its padding passes 32
    // cells per byte it has read. Larger tables get more padding.
    let src = wide(300, 4_000);
    let options = gfm();
    let html = render_with(&parse_with(&src, &options), &options);
    let rows = html.matches("<tr>").count() - 1;
    let header = 2 * 300 + 1 + 2 * 300 + 1;
    let expected = (0..4_000)
        .find(|&r| 299 * r > zmark_ext::tables::padding_limit(header + 3 * r))
        .unwrap_or(4_000);
    assert_eq!(expected, 190);
    assert_eq!(rows, expected);
}

#[test]
fn padding_scales_with_the_input() {
    // Ten times the columns and rows is ten times the input. Unbounded,
    // the padding grew a hundredfold; bounded, it grows at most tenfold.
    let options = gfm();
    let padded = |n: usize| {
        let html = render_with(&parse_with(&wide(n, n), &options), &options);
        html.matches("<td></td>").count()
    };
    let (small, big) = (padded(300), padded(3_000));
    assert!(big <= 10 * small, "{small} padded cells at n, {big} at 10n");
}

#[test]
fn a_row_may_follow_padding_right_at_the_limit() {
    // 1,025 columns pad 1,024 cells a row, so 512 rows pad the limit's
    // 524,288 cells exactly: one more row joins, and passes it.
    let source = wide_with(1_025, 600, &"x".repeat(60));
    let html = render_with(&parse_with(&source, &gfm()), &gfm());
    assert_eq!(html.matches("<tr>").count(), 1 + 513);
}
