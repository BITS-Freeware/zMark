//! Renders stdin with footnotes (and the other built-ins) enabled, for
//! the differential battery against the reference implementation.
fn main() {
    use std::io::Read;
    use zmark_core::extension::Options;
    let mut source = String::new();
    std::io::stdin().read_to_string(&mut source).expect("stdin");
    let mut options = Options::new();
    options.extension(zmark_ext::tables());
    options.extension(zmark_ext::strikethrough());
    options.extension(zmark_ext::autolink());
    options.extension(zmark_ext::tasklist());
    options.extension(zmark_ext::tagfilter());
    options.extension(zmark_ext::footnotes());
    let doc = zmark_core::parser::parse_with(&source, &options);
    print!("{}", zmark_core::basic_html::render_with(&doc, &options));
}
