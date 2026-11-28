//! Renders stdin with only the footnotes extension enabled, for
//! generating and checking the footnotes spec file.
fn main() {
    use std::io::Read;
    use zmark_core::extension::Options;
    let mut source = String::new();
    std::io::stdin().read_to_string(&mut source).expect("stdin");
    let mut options = Options::new();
    options.extension(zmark_ext::footnotes());
    let doc = zmark_core::parser::parse_with(&source, &options);
    print!("{}", zmark_core::basic_html::render_with(&doc, &options));
}
