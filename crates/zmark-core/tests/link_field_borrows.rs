//! A link's destination, title and label borrow the source wherever
//! they read as its bytes, also when the paragraph's text is a copy
//! of its lines (decision 0068).
//!
//! A paragraph behind container prefixes, or with `\r\n` line endings,
//! gathers its lines into a copy. A field cut from that copy sits at a
//! known place in it, and the copy's map says where that place is in
//! the source, so the field is found there by one comparison.

use std::borrow::Cow;
use zmark_core::arena::NodeId;
use zmark_core::node::{LinkData, Node};
use zmark_core::{Document, parse_document};

/// Every link in the document, in document order.
fn links<'d, 'a>(doc: &'d Document<'a>) -> Vec<&'d LinkData<'a>> {
    fn walk<'d, 'a>(doc: &'d Document<'a>, id: NodeId, out: &mut Vec<&'d LinkData<'a>>) {
        if let Node::Link(link) = doc.arena.kind(id) {
            out.push(link);
        }
        for &child in doc.arena.children(id) {
            walk(doc, child, out);
        }
    }
    let mut out = Vec::new();
    walk(doc, doc.root, &mut out);
    out
}

/// Where in `src` a borrowed `field` points, or `None` for a field
/// that owns its bytes or points elsewhere.
// Whether the field borrows is the question, so it comes as the `Cow`.
#[allow(clippy::ptr_arg)]
fn place(src: &str, field: &Cow<'_, str>) -> Option<usize> {
    let Cow::Borrowed(text) = field else {
        return None;
    };
    let at = (text.as_ptr() as usize).checked_sub(src.as_ptr() as usize)?;
    (at + text.len() <= src.len()).then_some(at)
}

#[test]
fn fields_cut_from_a_copied_paragraph_borrow_the_source() {
    for src in [
        // A quoted paragraph of two lines.
        "> a [b](/url 'title')\n> c [d][Ref]\n\n[ref]: /x\n",
        // A list item's paragraph with an indented second line.
        "- a [b](/url 'title')\n  c [d][Ref]\n\n[ref]: /x\n",
        // `\r\n` line endings.
        "a [b](/url 'title')\r\nc [d][Ref]\r\n\r\n[ref]: /x\r\n",
    ] {
        let doc = parse_document(src);
        let links = links(&doc);
        assert_eq!(links.len(), 2, "{src:?}");
        assert_eq!(place(src, &links[0].url), src.find("/url"), "{src:?}");
        let title = links[0].title.as_ref().expect("the link has a title");
        assert_eq!(place(src, title), src.find("title"), "{src:?}");
        let reference = links[1].reference.as_ref().expect("a reference link");
        assert_eq!(reference.label, "Ref", "{src:?}");
        assert_eq!(place(src, &reference.label), src.find("Ref"), "{src:?}");
    }
}

#[test]
fn a_field_borrows_its_own_place_not_an_equal_text_before_it() {
    // The link text reads as the destination does. The destination
    // borrows the bytes between the parentheses.
    let src = "> [/url](/url)\n> x\n";
    let doc = parse_document(src);
    let links = links(&doc);
    assert_eq!(place(src, &links[0].url), src.rfind("/url"));
}

#[test]
fn a_field_the_parse_changed_owns_its_bytes() {
    for (src, url) in [
        ("> [b](/u\\*rl)\n> x\n", "/u*rl"),
        ("> [b](/a&amp;b)\n> x\n", "/a&b"),
        ("[b](/u\\*rl)\n", "/u*rl"),
    ] {
        let doc = parse_document(src);
        let links = links(&doc);
        assert_eq!(links[0].url, url, "{src:?}");
        assert_eq!(place(src, &links[0].url), None, "{src:?}");
    }
}

#[test]
fn a_title_across_copied_lines_owns_its_bytes() {
    // The title's two lines stand apart in the source, with the
    // marker between them, so no stretch of the source reads as it.
    let src = "> [b](/url 'ti\n> tle')\n";
    let doc = parse_document(src);
    let links = links(&doc);
    let title = links[0].title.as_ref().expect("the link has a title");
    assert_eq!(title, "ti\ntle");
    assert_eq!(place(src, title), None);
    // The destination sits on one line and borrows it.
    assert_eq!(place(src, &links[0].url), src.find("/url"));
}

#[test]
fn a_title_across_lines_of_one_stretch_borrows_it() {
    let src = "[b](/url 'ti\ntle')\n";
    let doc = parse_document(src);
    let links = links(&doc);
    let title = links[0].title.as_ref().expect("the link has a title");
    assert_eq!(place(src, title), src.find("ti\ntle"));
}
