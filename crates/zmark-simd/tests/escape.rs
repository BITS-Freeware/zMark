//! Exhaustive safety and differential tests for `zmark_simd::escape_html_into`:
//! exact-capacity destinations (`67 × '"'` with `cap == 400`),
//! boundary lengths `0..=129`, multi-byte UTF-8 scalars straddling 64-byte
//! seams across forced mid-loop reallocations, pre-filled strings, and
//! differential equivalence on CommonMark `spec.txt`'s 652 example fences.

#![cfg(feature = "alloc")]

use zmark_simd::escape_html_into;

fn naive_escape(src: &str, out: &mut String) {
    for ch in src.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}

fn check_case(src: &str, prefix: &str, exact_cap: Option<usize>) {
    let mut want = String::from(prefix);
    naive_escape(src, &mut want);

    let mut got = match exact_cap {
        Some(cap) => {
            let mut s = String::with_capacity(cap.max(prefix.len()));
            s.push_str(prefix);
            s
        }
        None => String::from(prefix),
    };
    escape_html_into(src, &mut got);
    assert_eq!(
        got,
        want,
        "mismatch for src_len={} prefix_len={} exact_cap={exact_cap:?}",
        src.len(),
        prefix.len()
    );
}

#[test]
fn exact_400_capacity_67_quotes_grows_before_tail() {
    // Exact-capacity boundary test: 64 quotes write 384 B into a 400 B buffer;
    // the remaining 3 quotes require 18 B (total 402 B), which must trigger a
    // UTF-8-safe growth commit before tail writes.
    let src = "\"".repeat(67);
    let mut out = String::with_capacity(400);
    assert_eq!(out.capacity(), 400);
    escape_html_into(&src, &mut out);
    assert_eq!(out.len(), 67 * 6);
    assert_eq!(out, "&quot;".repeat(67));
}

#[test]
fn boundary_lengths_all_quote_all_clean_alternating_prefilled_and_exact_cap() {
    const LENGTHS: &[usize] = &[
        0, 1, 2, 3, 4, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 66, 67, 127, 128, 129,
    ];
    let prefixes: &[&str] = &["", "pre", "prefix-é-€-😀-"];

    for &len in LENGTHS {
        let all_quotes = "\"".repeat(len);
        let all_amps = "&".repeat(len);
        let all_clean = "a".repeat(len);
        let alternating: String = (0..len)
            .map(|i| match i % 5 {
                0 => '<',
                1 => 'x',
                2 => '>',
                3 => '&',
                _ => '"',
            })
            .collect();
        let late_special: String = (0..len)
            .map(|i| if i + 1 == len { '"' } else { 'z' })
            .collect();

        for src in [
            all_quotes.as_str(),
            all_amps.as_str(),
            all_clean.as_str(),
            alternating.as_str(),
            late_special.as_str(),
        ] {
            let mut want = String::new();
            naive_escape(src, &mut want);
            let out_bytes = want.len();

            for &prefix in prefixes {
                let p = prefix.len();
                let caps: &[Option<usize>] = &[
                    None,
                    Some(p),
                    Some(p + src.len()),
                    Some(p + out_bytes),
                    Some(p + out_bytes.saturating_sub(1)),
                    Some(p + 399),
                    Some(p + 400),
                    Some(p + 401),
                ];
                for &cap in caps {
                    check_case(src, prefix, cap);
                }
            }
        }
    }
}

#[test]
fn multibyte_utf8_seams_across_64b_boundaries_with_forced_mid_loop_growth() {
    // 2-byte (`é`: C3 A9), 3-byte (`€`: E2 82 AC), 4-byte (`😀`: F0 9F 98 80)
    // placed so they straddle offset 64 at EVERY split point (61, 62, 63),
    // followed by a second 64-byte block and tail that force `grow_utf8_safe`
    // right when 1, 2, or 3 trailing UTF-8 bytes are uncommitted!
    let scalars = ["é", "€", "😀"];

    for scalar in scalars {
        let w = scalar.len();
        for start in (64 - w + 1)..64 {
            // Case 1: clean prefix before seam (`start` ASCII bytes) + scalar + 70 quotes.
            let mut s1 = "a".repeat(start);
            s1.push_str(scalar);
            s1.push_str(&"\"".repeat(70));
            assert!(s1.is_char_boundary(start));
            assert!(!s1.is_char_boundary(64));

            // Exact capacities right around the 400 B block slack threshold so
            // Block 0 succeeds WITHOUT growing, leaving 1..=3 split UTF-8 bytes
            // at the end of Block 0, and Block 1 MUST call `grow_utf8_safe`!
            for cap in [0, 64, 400, 401, 463, 464, 465, 500] {
                check_case(&s1, "", Some(cap));
                check_case(&s1, "😀", Some(cap + 4));
            }

            // Case 2: dense quotes in Block 0 ending with a split multi-byte
            // scalar at bytes `start..start+w` straddling 64, followed by more
            // quotes so Block 0 expands to `start * 6 + (64 - start)` bytes and
            // Block 1 triggers `grow_utf8_safe` with `stash_len = 64 - start`.
            let mut s2 = "\"".repeat(start);
            s2.push_str(scalar);
            s2.push_str(&"\"<&>".repeat(25));
            assert!(!s2.is_char_boundary(64));

            let block0_written = start * 6 + (64 - start);
            for cap in [
                0,
                400,
                block0_written + 16,
                block0_written + 399,
                block0_written + 400,
            ] {
                check_case(&s2, "", Some(cap));
                check_case(&s2, "pre€", Some(cap + 6));
            }

            // Case 3: split UTF-8 scalar straddling 64 followed immediately by
            // 6 trailing quotes (tail < 64 B, total output 406..=418 B > 400 B),
            // forcing `grow_utf8_safe` at the pre-tail reserve with
            // `stash_len = 64 - start` for every split point.
            let mut s3 = "\"".repeat(start);
            s3.push_str(scalar);
            s3.push_str("\"\"\"\"\"\"");
            assert!(!s3.is_char_boundary(64));
            assert!(s3.len() < 128);
            let mut want_s3 = String::new();
            naive_escape(&s3, &mut want_s3);
            assert!(
                want_s3.len() > 400,
                "Case 3 must exceed 400 B to force pre-tail growth"
            );
            for cap in [0, 400, block0_written + 10, block0_written + 16] {
                check_case(&s3, "", Some(cap));
            }
            let mut forced = String::with_capacity(400);
            assert_eq!(forced.capacity(), 400);
            escape_html_into(&s3, &mut forced);
            assert_eq!(forced, want_s3);
            assert!(forced.capacity() > 400);
        }
    }
}

#[test]
fn all_ascii_and_utf8_edges_and_sequential_appends() {
    let mut all_ascii = String::new();
    for b in 0u8..=127 {
        all_ascii.push(b as char);
    }
    check_case(&all_ascii, "", None);
    check_case(&all_ascii, "", Some(all_ascii.len()));

    // Verify all 4 special bytes at every lane `0..64` inside a 64-byte block
    // and inside a 65-byte block (triggering 1-byte tail).
    let lanes: Vec<usize> = if cfg!(miri) {
        vec![0, 1, 7, 8, 15, 16, 31, 32, 55, 56, 62, 63]
    } else {
        (0..64).collect()
    };
    for &lane in &lanes {
        for sp in ['&', '<', '>', '"'] {
            let mut s = vec![b'a'; 64];
            s[lane] = sp as u8;
            let s = core::str::from_utf8(&s).unwrap();
            check_case(s, "", None);
            check_case(s, "", Some(400));

            let mut s65 = String::from(s);
            s65.push(sp);
            check_case(&s65, "", Some(400));
        }
    }

    // Sequential appends into one reused destination String.
    let mut got = String::new();
    let mut want = String::new();
    for piece in [
        "",
        "<",
        "plain",
        "a & b < c > \"d\"",
        &"x".repeat(64),
        &"\"<>&".repeat(33),
        "é€😀<>&\"end",
    ] {
        escape_html_into(piece, &mut got);
        naive_escape(piece, &mut want);
        assert_eq!(got, want);
    }
}

#[test]
fn differential_on_spec_txt_652_example_fences() {
    let spec = include_str!("../../../spec/spec.txt");
    let mut fences: Vec<String> = Vec::new();
    let mut in_example = false;
    let mut cur = String::new();
    for line in spec.lines() {
        if line == "```````````````````````````````` example" {
            in_example = true;
            cur.clear();
        } else if in_example && line == "````````````````````````````````" {
            in_example = false;
            fences.push(core::mem::take(&mut cur));
        } else if in_example {
            cur.push_str(line);
            cur.push('\n');
        }
    }
    assert_eq!(fences.len(), 652, "expected 652 example fences in spec.txt");

    let step = if cfg!(miri) { 37 } else { 1 };
    let mut reused_got = String::new();
    let mut reused_want = String::new();
    for (idx, fence) in fences.iter().enumerate().step_by(step) {
        let mut got = String::new();
        let mut want = String::new();
        escape_html_into(fence, &mut got);
        naive_escape(fence, &mut want);
        assert_eq!(got, want, "spec fence #{idx} mismatch");

        escape_html_into(fence, &mut reused_got);
        naive_escape(fence, &mut reused_want);
    }
    assert_eq!(reused_got, reused_want);
}
