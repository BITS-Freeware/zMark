//! The line-diff contract: the regions `diff_regions` returns are
//! whole-line byte ranges whose union covers exactly the changed
//! lines, confirmed by byte comparison, with common prefix and suffix
//! trimmed so a single keystroke yields one region.

use zmark_incremental::test_support::{diff_regions, line_starts};

fn bytes_of(src: &str, start: usize, end: usize) -> &str {
    &src[start..end]
}

#[test]
fn identical_sources_yield_no_regions() {
    let src = "# one\n\ntwo\n";
    assert!(diff_regions(src, src).is_empty());
}

#[test]
fn a_one_word_edit_yields_one_region_of_two_lines() {
    // Editing a paragraph line makes that paragraph's two lines change
    // (its second line reflows into the first edit? no — line diff is
    // line-granular: only the edited line differs).
    let old = "para one here\nstill para one\n\nnext block\n";
    let new = "para one HERE\nstill para one\n\nnext block\n";
    let regions = diff_regions(old, new);
    assert_eq!(regions.len(), 1);
    let region = &regions[0];
    assert_eq!(
        bytes_of(old, region.old_start, region.old_end),
        "para one here\n"
    );
    assert_eq!(
        bytes_of(new, region.new_start, region.new_end),
        "para one HERE\n"
    );
}

#[test]
fn an_inserted_line_extends_the_region_over_the_insert_point() {
    let old = "a\nb\n";
    let new = "a\ninserted\nb\n";
    let regions = diff_regions(old, new);
    assert_eq!(regions.len(), 1);
    let region = &regions[0];
    // The common prefix is line 0 ("a\n"); the old region is empty at
    // the end, the new region is the inserted line.
    assert_eq!(region.old_start, region.old_end);
    assert_eq!(
        bytes_of(new, region.new_start, region.new_end),
        "inserted\n"
    );
}

#[test]
fn a_deleted_line_leaves_an_empty_new_region() {
    let old = "a\ngone\nb\n";
    let new = "a\nb\n";
    let regions = diff_regions(old, new);
    assert_eq!(regions.len(), 1);
    let region = &regions[0];
    assert_eq!(bytes_of(old, region.old_start, region.old_end), "gone\n");
    assert_eq!(region.new_start, region.new_end);
}

#[test]
fn a_trailing_edit_without_a_final_newline_still_bounds() {
    let old = "a\nend";
    let new = "a\nEND";
    let regions = diff_regions(old, new);
    assert_eq!(regions.len(), 1);
    let region = &regions[0];
    assert_eq!(bytes_of(old, region.old_start, region.old_end), "end");
    assert_eq!(bytes_of(new, region.new_start, region.new_end), "END");
}

#[test]
fn crlf_sources_diff_on_line_boundaries() {
    let old = "a\r\nkeep\r\nb\r\n";
    let new = "a\r\nKEEP\r\nb\r\n";
    let regions = diff_regions(old, new);
    assert_eq!(regions.len(), 1);
    let region = &regions[0];
    assert_eq!(bytes_of(old, region.old_start, region.old_end), "keep\r\n");
    assert_eq!(bytes_of(new, region.new_start, region.new_end), "KEEP\r\n");
}

#[test]
fn an_empty_source_against_content_diffs_everything() {
    let regions = diff_regions("", "hello\n");
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].old_start, 0);
    assert_eq!(regions[0].old_end, 0);
    assert_eq!(regions[0].new_start, 0);
    assert_eq!(regions[0].new_end, 6);
    let back = diff_regions("hello\n", "");
    assert_eq!(back[0].old_start, 0);
    assert_eq!(back[0].old_end, 6);
    assert_eq!(back[0].new_start, 0);
    assert_eq!(back[0].new_end, 0);
}

#[test]
fn line_starts_handles_every_ending_shape() {
    assert_eq!(line_starts("a\r\nb\nc\rd"), vec![0, 3, 5, 7]);
    assert_eq!(line_starts(""), vec![0]);
    assert_eq!(line_starts("\n"), vec![0, 1]);
}

#[test]
fn edits_at_both_ends_yield_the_middle_region() {
    // A pathological case for a naive prefix trim: the changed middle
    // is bounded by shared lines on both sides.
    let old = "x\nA\nB\nC\ny\n";
    let new = "x\nA\nB!\nC\ny\n";
    let regions = diff_regions(old, new);
    assert_eq!(regions.len(), 1);
    let region = &regions[0];
    assert_eq!(bytes_of(old, region.old_start, region.old_end), "B\n");
    assert_eq!(bytes_of(new, region.new_start, region.new_end), "B!\n");
}

/// The lines of `src` as the diff splits them: each with its ending
/// (`\n`, `\r\n` or a lone `\r`), the last one possibly without.
fn lines(src: &str) -> Vec<&str> {
    let bytes = src.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        let end = match bytes[i] {
            b'\n' => i + 1,
            b'\r' if bytes.get(i + 1) == Some(&b'\n') => i + 2,
            b'\r' => i + 1,
            _ => {
                i += 1;
                continue;
            }
        };
        out.push(&src[start..end]);
        start = end;
        i = end;
    }
    if start < src.len() {
        out.push(&src[start..]);
    }
    out
}

/// The diff's contract restated plainly: trim the common leading
/// lines, then the common trailing lines without reaching back into
/// the leading ones, and report what is left on each side.
fn reference(old: &str, new: &str) -> Vec<(usize, usize, usize, usize)> {
    if old == new {
        return Vec::new();
    }
    let (a, b) = (lines(old), lines(new));
    let lead = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let room = a.len().min(b.len()) - lead;
    let trail = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take(room)
        .take_while(|(x, y)| x == y)
        .count();
    let offset = |lines: &[&str], count: usize| lines[..count].iter().map(|l| l.len()).sum();
    vec![(
        offset(&a, lead),
        offset(&a, a.len() - trail),
        offset(&b, lead),
        offset(&b, b.len() - trail),
    )]
}

/// Every pair of short sources over a vocabulary of line endings
/// (lone `\r`, `\r\n`, `\n`, a final line without one) diffs as the
/// plain restatement says.
#[test]
fn the_diff_matches_its_contract_on_every_line_ending_shape() {
    const PIECES: &[&str] = &["a", "b", "\n", "\r", "\r\n"];
    let mut sources = vec![String::new()];
    let mut layer = vec![String::new()];
    for _ in 0..4 {
        layer = layer
            .iter()
            .flat_map(|prefix| PIECES.iter().map(move |piece| format!("{prefix}{piece}")))
            .collect();
        sources.extend(layer.iter().cloned());
    }
    let mut checked = 0usize;
    for old in &sources {
        for new in &sources {
            let got: Vec<_> = diff_regions(old, new)
                .iter()
                .map(|r| (r.old_start, r.old_end, r.new_start, r.new_end))
                .collect();
            assert_eq!(got, reference(old, new), "old {old:?}, new {new:?}");
            checked += 1;
        }
    }
    assert!(checked > 600_000);
}

/// The same contract with long common ends around the short sources:
/// the diff skips common bytes a chunk at a time before it walks
/// lines, so the ends here run past a chunk and stop on every line
/// ending shape, a lone `\r` right before the short source included.
#[test]
fn long_common_ends_diff_as_the_contract_says() {
    const PIECES: &[&str] = &["a", "b", "\n", "\r", "\r\n"];
    let mut sources = vec![String::new()];
    let mut layer = vec![String::new()];
    for _ in 0..3 {
        layer = layer
            .iter()
            .flat_map(|prefix| PIECES.iter().map(move |piece| format!("{prefix}{piece}")))
            .collect();
        sources.extend(layer.iter().cloned());
    }
    let body = "line one\nline two\r\nline three\rline four\n".repeat(4);
    let mut checked = 0usize;
    for lead in ["", "\n", "\r", "\r\n", "x"] {
        for trail in ["", "\n", "\r", "\r\n", "x"] {
            let before = format!("{body}{lead}");
            let after = format!("{trail}{body}");
            for old in &sources {
                for new in &sources {
                    let old = format!("{before}{old}{after}");
                    let new = format!("{before}{new}{after}");
                    let got: Vec<_> = diff_regions(&old, &new)
                        .iter()
                        .map(|r| (r.old_start, r.old_end, r.new_start, r.new_end))
                        .collect();
                    assert_eq!(got, reference(&old, &new), "old {old:?}, new {new:?}");
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 500_000);
}

/// The region as the definition gives it: the lines both sources start
/// with and, of the rest, those both end with are common.
fn region_by_lines(old: &str, new: &str) -> Option<[usize; 4]> {
    let lines = |source: &str| -> Vec<std::ops::Range<usize>> {
        let mut starts = line_starts(source);
        if starts.last() != Some(&source.len()) {
            starts.push(source.len());
        }
        starts.windows(2).map(|pair| pair[0]..pair[1]).collect()
    };
    let (a, b) = (lines(old), lines(new));
    let same = |x: usize, y: usize| old[a[x].clone()] == new[b[y].clone()];
    let shorter = a.len().min(b.len());
    let before = (0..shorter).take_while(|&at| same(at, at)).count();
    let after = (1..=shorter - before)
        .take_while(|&back| same(a.len() - back, b.len() - back))
        .count();
    let edge = |lines: &[std::ops::Range<usize>], at: usize, source: &str| {
        lines.get(at).map_or(source.len(), |line| line.start)
    };
    (old != new).then(|| {
        [
            edge(&a, before, old),
            edge(&a, a.len() - after, old),
            edge(&b, before, new),
            edge(&b, b.len() - after, new),
        ]
    })
}

#[track_caller]
fn check_region(old: &str, new: &str) {
    let regions: Vec<[usize; 4]> = diff_regions(old, new)
        .iter()
        .map(|r| [r.old_start, r.old_end, r.new_start, r.new_end])
        .collect();
    let expected: Vec<[usize; 4]> = region_by_lines(old, new).into_iter().collect();
    assert_eq!(regions, expected, "{old:?} to {new:?}");
}

#[test]
fn every_short_pair_differs_in_the_lines_that_differ() {
    let mut sources = vec![String::new()];
    let mut from = 0;
    for _ in 0..4 {
        let to = sources.len();
        for at in from..to {
            for c in ['a', '\n', '\r'] {
                sources.push(format!("{}{c}", sources[at]));
            }
        }
        from = to;
    }
    for old in &sources {
        for new in &sources {
            check_region(old, new);
        }
    }
}

#[test]
fn an_edit_anywhere_in_a_long_source_bounds_its_own_line() {
    // Longer than a few of the chunks the comparison takes at a time.
    let old: String = (0..45).map(|n| format!("{}\n", n % 7 + 10)).collect();
    let old = format!("{old}{}\n{old}", "long ".repeat(30));
    for at in 0..=old.len() {
        for (delete, insert) in [(0, "x"), (0, "\n"), (1, ""), (1, "y"), (4, "\r\n")] {
            let end = (at + delete).min(old.len());
            let new = format!("{}{insert}{}", &old[..at], &old[end..]);
            check_region(&old, &new);
        }
    }
}
