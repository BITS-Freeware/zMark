//! Fuzz target: the full pipeline, bytes to HTML. Every byte string
//! must parse and render without panicking, in time proportional to
//! its length (the pathological suite asserts the scaling property on
//! its families; the fuzzer explores everything else), and the
//! one-call path a session takes with no extensions must give the
//! tree path's HTML byte for byte (decision 0088), as must the one-call
//! path with the GFM extensions, which scans the leaves they leave out
//! of the tree (decision 0089). One session serves every input, under
//! both option sets in turn, so state one document leaves behind would
//! show too.

#![no_main]

use libfuzzer_sys::fuzz_target;
use std::cell::RefCell;

thread_local! {
    static SESSION: RefCell<zmark_core::Session> = RefCell::new(zmark_core::Session::new());
    static GFM: zmark_core::extension::Options = {
        let mut options = zmark_core::extension::Options::new();
        for extension in zmark_ext::by_name("gfm").expect("a built-in name") {
            options.extension(extension);
        }
        options
    };
}

fuzz_target!(|data: &[u8]| {
    let src = String::from_utf8_lossy(data);
    let document = zmark_core::parser::parse_document(&src);
    let html = zmark_core::basic_html::render(&document);
    let options = zmark_core::extension::Options::new();
    SESSION.with(|session| {
        let mut session = session.borrow_mut();
        let one_call = session.to_html(&src, &options).expect("no limit set");
        assert_eq!(one_call, html, "one-call HTML differs for {src:?}");
        GFM.with(|gfm| {
            let tree = zmark_core::basic_html::render_with(
                &zmark_core::parser::parse_with(&src, gfm),
                gfm,
            );
            let one_call = session.to_html(&src, gfm).expect("no limit set");
            assert_eq!(one_call, tree, "one-call GFM HTML differs for {src:?}");
        });
    });
});
