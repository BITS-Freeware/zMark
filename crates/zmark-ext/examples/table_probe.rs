//! A differential probe: reads a document on stdin, parses and renders
//! it with the tables and strikethrough extensions, and prints the
//! HTML for comparison against the reference binary.
use std::io::Read;

fn main() {
    let mut source = String::new();
    std::io::stdin()
        .read_to_string(&mut source)
        .expect("read stdin");
    let mut options = zmark_core::extension::Options::new();
    options.extension(zmark_ext::tables::Tables::extension());
    options.extension(zmark_ext::strikethrough());
    let document = zmark_core::parser::parse_with(&source, &options);
    print!(
        "{}",
        zmark_core::basic_html::render_with(&document, &options)
    );
}
