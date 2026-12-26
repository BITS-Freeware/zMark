//! Exhaustive Unicode 16.0.0 C+F equivalence and footnote label normalization
//! tests for [`zmark_ext::fold_u16::case_fold_str`].

use std::collections::HashMap;

use zmark_core::basic_html::render_with;
use zmark_core::extension::Options;
use zmark_core::parser::parse_with;
use zmark_ext::fold_u16::case_fold_str;

const CASE_FOLDING_16: &str = include_str!("../../../tools/data/CaseFolding-16.0.0.txt");

fn parse_unicode_16_cf() -> HashMap<u32, String> {
    let mut map = HashMap::new();
    for raw_line in CASE_FOLDING_16.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut fields = line.split(';').map(str::trim);
        let cp = u32::from_str_radix(fields.next().expect("codepoint"), 16)
            .expect("valid hex codepoint");
        let status = fields.next().expect("status");
        if status != "C" && status != "F" {
            continue;
        }
        let mapping: String = fields
            .next()
            .expect("mapping")
            .split_whitespace()
            .map(|tok| {
                let target = u32::from_str_radix(tok, 16).expect("valid hex target");
                char::from_u32(target).expect("valid Unicode scalar")
            })
            .collect();
        let prev = map.insert(cp, mapping);
        assert!(prev.is_none(), "duplicate C/F mapping for U+{cp:04X}");
    }
    map
}

fn footnotes_html(src: &str) -> String {
    let mut options = Options::new();
    options.extension(zmark_ext::footnotes());
    render_with(&parse_with(src, &options), &options)
}

#[test]
fn matches_unicode_16_cf_across_all_1_112_064_scalars() {
    let expected = parse_unicode_16_cf();
    assert_eq!(expected.len(), 1_557);

    let mut checked = 0usize;
    let mut buf = [0u8; 4];
    for cp in 0u32..=0x10FFFF {
        let Some(ch) = char::from_u32(cp) else {
            continue;
        };
        let input: &str = ch.encode_utf8(&mut buf);
        let got = case_fold_str(input);
        match expected.get(&cp) {
            Some(want) => assert_eq!(&got, want, "mismatch at U+{cp:04X}"),
            None => assert_eq!(got, input, "unexpected fold at U+{cp:04X}"),
        }
        checked += 1;
    }
    assert_eq!(checked, 1_112_064);
}

#[test]
fn adversarial_scalars_and_multi_scalar_folds() {
    // Post-Unicode-16.0.0 additions stay identity under the pinned 16.0.0 table.
    assert_eq!(case_fold_str("\u{A7CE}"), "\u{A7CE}");
    assert_eq!(case_fold_str("\u{16EA0}"), "\u{16EA0}");

    // German sharp s (both lowercase and uppercase) fold to "ss".
    assert_eq!(case_fold_str("ß"), "ss");
    assert_eq!(case_fold_str("ẞ"), "ss");
    assert_eq!(case_fold_str("Maße"), "masse");
    assert_eq!(case_fold_str("MASSE"), "masse");

    // Default C+F excludes Turkic T mappings: ASCII 'I' -> 'i', 'İ' -> "i\u{0307}".
    assert_eq!(case_fold_str("I"), "i");
    assert_eq!(case_fold_str("\u{0130}"), "i\u{0307}");

    // Greek final sigma, tonos+dialytika, and ypogegrammeni multi-scalar folds.
    assert_eq!(case_fold_str("Σ"), "σ");
    assert_eq!(case_fold_str("ς"), "σ");
    assert_eq!(case_fold_str("\u{0390}"), "\u{03B9}\u{0308}\u{0301}");
    assert_eq!(case_fold_str("\u{1F88}"), "\u{1F00}\u{03B9}");

    // Ligatures and Armenian multi-scalar folds.
    assert_eq!(
        case_fold_str("\u{FB00}\u{FB01}\u{FB02}\u{FB03}\u{FB04}"),
        "fffiflffiffl"
    );
    assert_eq!(case_fold_str("\u{FB05}\u{FB06}"), "stst");
    assert_eq!(case_fold_str("\u{0587}"), "\u{0565}\u{0582}");
    assert_eq!(
        case_fold_str("\u{FB13}\u{FB17}"),
        "\u{0574}\u{0576}\u{0574}\u{056D}"
    );

    // Astral runs (Deseret and Adlam) and sequence-order preservation across mixed scripts.
    let mixed = "Aßİ\u{0390}\u{A7CE}\u{10400}\u{1E900}\u{16EA0}Z";
    assert_eq!(
        case_fold_str(mixed),
        "assi\u{0307}\u{03B9}\u{0308}\u{0301}\u{A7CE}\u{10428}\u{1E922}\u{16EA0}z"
    );
}

#[test]
fn footnote_label_normalization_preserves_whitespace_and_fold_order() {
    // Multi-scalar case folding matches footnote definitions while preserving
    // the definition's normalized spelling in generated IDs and hrefs.
    let out = footnotes_html("x[^Maße]\n\n[^MASSE]: note\n");
    assert!(
        out.contains("href=\"#fn-MASSE\""),
        "unexpected output: {out}"
    );
    assert!(out.contains("id=\"fn-MASSE\""), "unexpected output: {out}");
    let rev = footnotes_html("x[^MASSE]\n\n[^Maße]: note\n");
    assert!(
        rev.contains("href=\"#fn-Ma%C3%9Fe\""),
        "unexpected output: {rev}"
    );
    assert!(
        rev.contains("id=\"fn-Ma%C3%9Fe\""),
        "unexpected output: {rev}"
    );

    // Greek sigma variants and ligatures fold identically.
    let greek = footnotes_html("x[^ΟΔΟΣ]\n\n[^οδος]: road\n");
    assert!(
        greek.contains("data-footnote-ref"),
        "unexpected output: {greek}"
    );

    let ligature = footnotes_html("x[^\u{FB01}le]\n\n[^FILE]: ok\n");
    assert!(
        ligature.contains("data-footnote-ref"),
        "unexpected output: {ligature}"
    );

    // Turkish dotted I folds to i + combining dot above; ASCII I folds to i.
    let turkish = footnotes_html("x[^\u{0130}]\n\n[^i\u{0307}]: dot\n");
    assert!(
        turkish.contains("data-footnote-ref"),
        "unexpected output: {turkish}"
    );
    let non_turkic = footnotes_html("x[^I]\n\n[^\u{0131}]: dotless\n");
    assert!(
        !non_turkic.contains("data-footnote-ref"),
        "unexpected output: {non_turkic}"
    );

    // Unicode whitespace runs still collapse to one ASCII space and stay a separator.
    let ws_match = footnotes_html("x[^Ma\u{00A0}\u{3000}ße]\n\n[^ma\u{2003}sse]: space\n");
    assert!(
        ws_match.contains("data-footnote-ref"),
        "unexpected output: {ws_match}"
    );
    let ws_nomatch = footnotes_html("x[^Ma\u{00A0}ße]\n\n[^masse]: no-space\n");
    assert!(
        !ws_nomatch.contains("data-footnote-ref"),
        "unexpected output: {ws_nomatch}"
    );

    // Post-Unicode-16.0.0 scalar U+A7CE does not fold to U+A7CF.
    let u18_diff = footnotes_html("x[^\u{A7CE}]\n\n[^\u{A7CF}]: later-unicode\n");
    assert!(
        !u18_diff.contains("data-footnote-ref"),
        "unexpected output: {u18_diff}"
    );
}
