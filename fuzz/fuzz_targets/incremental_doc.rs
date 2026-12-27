//! Fuzz target: persistent B-tree `IncrementalDoc` against full `parse_with +
//! render_with`.
//!
//! Exercises eager UTF-8 byte edits, eager UTF-16 code-unit edits, lazy edits
//! with on-demand `render_block_range`, `EagerEditReport::apply_to` exact HTML
//! splice reconstruction, `problems()` parity, `O(1)` `snapshot`/`restore`
//! monotonic revisions, and atomic rollback on invalid ranges.

#![no_main]

use libfuzzer_sys::fuzz_target;
use zmark_core::basic_html::render_with;
use zmark_core::extension::Options;
use zmark_core::parser::parse_with;
use zmark_incremental::IncrementalDoc;

fn options_for(pick: u8) -> Options {
    let mut options = Options::new();
    let set = match pick % 4 {
        0 => Some("all"),
        1 => Some("gfm"),
        2 => {
            for name in ["gfm", "footnotes", "heading_identifiers"] {
                for ext in zmark_ext::by_name(name).expect("built-in exists") {
                    options.extension(ext);
                }
            }
            None
        }
        _ => None,
    };
    if let Some(set) = set {
        for extension in zmark_ext::by_name(set).expect("the bundle exists") {
            options.extension(extension);
        }
    }
    options
}

fn snap_char_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn byte_to_utf16(text: &str, byte_off: usize) -> usize {
    text[..byte_off].encode_utf16().count()
}

fuzz_target!(|data: &[u8]| {
    let Some((&pick, rest)) = data.split_first() else {
        return;
    };
    let mut parts = rest.split(|&b| b == 0xFF);
    let mut source = String::from_utf8_lossy(parts.next().unwrap_or_default()).into_owned();
    let options = options_for(pick);

    let Ok(mut doc) = IncrementalDoc::parse(&source, options_for(pick)) else {
        return;
    };
    let mut html_shadow: Option<String> = None;
    let mut saved: Option<(zmark_incremental::IncrementalSnapshot, String)> = None;

    for raw_op in parts.take(20) {
        let Some((&mode, payload)) = raw_op.split_first() else {
            continue;
        };
        let (head, insert_bytes) = payload.split_at(payload.len().min(3));
        let pos = match head {
            [hi, lo, ..] => (usize::from(*hi) << 8) | usize::from(*lo),
            [lo] => usize::from(*lo),
            [] => 0,
        };
        let del = head.get(2).map_or(0, |&n| usize::from(n));
        let inserted = String::from_utf8_lossy(insert_bytes);

        match mode % 6 {
            // 0: Eager UTF-8 byte edit + exact splice reconstruction.
            0 => {
                let start = snap_char_boundary(&source, pos % (source.len() + 1));
                let end = snap_char_boundary(&source, start.saturating_add(del)).max(start);
                if html_shadow.is_none() {
                    html_shadow = Some(doc.try_html().expect("valid html"));
                }
                let base_rev = doc.revision();
                let report = doc
                    .apply_edit_eager(start..end, &inserted)
                    .expect("valid byte edit");
                assert_eq!(report.base_revision, base_rev);
                if start == end && inserted.is_empty() {
                    assert_eq!(report.new_revision, base_rev);
                } else {
                    assert_eq!(report.new_revision, base_rev + 1);
                }
                let shadow = html_shadow.as_mut().expect("materialized");
                report.apply_to(shadow);
                source.replace_range(start..end, &inserted);
                let full_doc = parse_with(&source, &options);
                let expected_html = render_with(&full_doc, &options);
                assert_eq!(*shadow, expected_html, "eager byte splice mismatch");
                assert_eq!(doc.try_html().expect("valid html"), expected_html);
                assert_eq!(doc.problems(), full_doc.problems);
            }
            // 1: Eager UTF-16 edit + exact splice reconstruction.
            1 => {
                let start_b = snap_char_boundary(&source, pos % (source.len() + 1));
                let end_b = snap_char_boundary(&source, start_b.saturating_add(del)).max(start_b);
                let start_u16 = byte_to_utf16(&source, start_b);
                let end_u16 = byte_to_utf16(&source, end_b);
                if html_shadow.is_none() {
                    html_shadow = Some(doc.try_html().expect("valid html"));
                }
                let base_rev = doc.revision();
                let report = doc
                    .apply_edit_utf16_eager(start_u16..end_u16, &inserted)
                    .expect("valid utf16 edit");
                assert_eq!(report.base_revision, base_rev);
                if start_u16 == end_u16 && inserted.is_empty() {
                    assert_eq!(report.new_revision, base_rev);
                } else {
                    assert_eq!(report.new_revision, base_rev + 1);
                }
                let shadow = html_shadow.as_mut().expect("materialized");
                report.apply_to(shadow);
                source.replace_range(start_b..end_b, &inserted);
                let full_doc = parse_with(&source, &options);
                let expected_html = render_with(&full_doc, &options);
                assert_eq!(*shadow, expected_html, "eager utf16 splice mismatch");
                assert_eq!(doc.try_html().expect("valid html"), expected_html);
                assert_eq!(doc.problems(), full_doc.problems);
            }
            // 2: Lazy byte edit + viewport render_block_range + full parity.
            2 => {
                let start = snap_char_boundary(&source, pos % (source.len() + 1));
                let end = snap_char_boundary(&source, start.saturating_add(del)).max(start);
                let _lazy = doc
                    .apply_edit_lazy(start..end, &inserted)
                    .expect("valid lazy byte edit");
                source.replace_range(start..end, &inserted);
                html_shadow = None;
                let blocks = doc.block_count();
                if blocks > 0 {
                    let b_start = pos % blocks;
                    let b_end = (b_start + 3).min(blocks);
                    let _ = doc
                        .try_render_block_range(b_start..b_end)
                        .expect("valid viewport render");
                }
                let full_doc = parse_with(&source, &options);
                assert_eq!(doc.problems(), full_doc.problems);
                if mode & 0x08 != 0 {
                    let expected_html = render_with(&full_doc, &options);
                    let got = doc.try_html().expect("valid html");
                    assert_eq!(got, expected_html, "lazy byte html mismatch");
                    html_shadow = Some(got);
                }
            }
            // 3: Lazy UTF-16 edit.
            3 => {
                let start_b = snap_char_boundary(&source, pos % (source.len() + 1));
                let end_b = snap_char_boundary(&source, start_b.saturating_add(del)).max(start_b);
                let start_u16 = byte_to_utf16(&source, start_b);
                let end_u16 = byte_to_utf16(&source, end_b);
                let _lazy = doc
                    .apply_edit_utf16_lazy(start_u16..end_u16, &inserted)
                    .expect("valid lazy utf16 edit");
                source.replace_range(start_b..end_b, &inserted);
                html_shadow = None;
            }
            // 4: Take snapshot or restore saved snapshot.
            4 => {
                if let Some((snap, snap_src)) = saved.take() {
                    let prev_rev = doc.revision();
                    doc.restore(&snap).expect("own snapshot restores");
                    assert!(doc.revision() > prev_rev);
                    source = snap_src;
                    let full_doc = parse_with(&source, &options);
                    let expected_html = render_with(&full_doc, &options);
                    let got = doc.try_html().expect("valid html");
                    assert_eq!(got, expected_html, "restored html mismatch");
                    assert_eq!(doc.problems(), full_doc.problems);
                    html_shadow = Some(got);
                } else {
                    saved = Some((doc.snapshot(), source.clone()));
                }
            }
            // 5: Invalid range -> must error and leave doc unchanged.
            _ => {
                let before_rev = doc.revision();
                let bad_start = source.len().saturating_add(1);
                let bad_end = bad_start.saturating_add(4);
                assert!(doc.apply_edit_eager(bad_start..bad_end, &inserted).is_err());
                assert_eq!(doc.revision(), before_rev);
            }
        }
    }

    // Final oracle check.
    let full_doc = parse_with(&source, &options);
    let expected_html = render_with(&full_doc, &options);
    assert_eq!(doc.try_html().expect("final html"), expected_html);
    assert_eq!(doc.problems(), full_doc.problems);
});
