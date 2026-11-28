//! Renders stdin with front matter (and the other built-ins) enabled,
//! for the differential battery against the reference implementation.
//! An optional first argument overrides the front matter delimiter
//! (`---` by default).
fn main() {
    use std::io::Read;
    use zmark_core::extension::Options;
    let delimiter = std::env::args().nth(1).unwrap_or_else(|| "---".to_owned());
    let mut source = String::new();
    std::io::stdin().read_to_string(&mut source).expect("stdin");
    let mut options = Options::new();
    options.extension(zmark_ext::front_matter_with(delimiter));
    options.extension(zmark_ext::tables());
    options.extension(zmark_ext::strikethrough());
    options.extension(zmark_ext::autolink());
    options.extension(zmark_ext::tasklist());
    options.extension(zmark_ext::tagfilter());
    options.extension(zmark_ext::footnotes());
    let doc = zmark_core::parser::parse_with(&source, &options);
    print!("{}", zmark_core::basic_html::render_with(&doc, &options));
}
