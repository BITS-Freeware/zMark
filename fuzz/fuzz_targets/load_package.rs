//! Fuzz target: loading an extension package from memory (decision
//! 0059), as a host with no file system does. The input splits at its
//! first NUL byte into the manifest's text and the spec's. Loading must
//! answer with a package or a one-line error, never a panic; a package
//! that loads must register, and parse and render its own spec.

#![no_main]

use libfuzzer_sys::fuzz_target;
use zmark_core::basic_html::render_with;
use zmark_core::extension::Options;
use zmark_core::parser::parse_with;

fuzz_target!(|data: &[u8]| {
    let at = data.iter().position(|&b| b == 0).unwrap_or(data.len());
    let manifest = String::from_utf8_lossy(&data[..at]);
    let spec = String::from_utf8_lossy(data.get(at + 1..).unwrap_or_default());
    match zmark_ext_loader::package::load_from_memory(&manifest, &spec) {
        Ok(package) => {
            let mut options = Options::new();
            options.extension(package.extension().clone());
            let document = parse_with(&spec, &options);
            let _ = render_with(&document, &options);
        }
        Err(error) => {
            assert!(
                !error.to_string().contains('\n'),
                "load error is not one line: {error}"
            );
        }
    }
});
