//! `zmark check`: report the problems a parse records about a
//! document, and any error an extension latched during the parse.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use zmark_core::parser::parse_with;

/// Runs `zmark check FILE [--ext PATH]...`.
///
/// The file is parsed with every `--ext` extension registered; the
/// parse never fails, so the outcome is what the parse and the
/// extensions recorded: the document's problems, deduplicated by
/// message and position, then each extension's latched error in load
/// order. Nothing found prints `ok` and exits zero; anything found
/// prints to stderr and exits one.
pub(crate) fn run(file: &Path, extra: &[PathBuf], builtins: &[String]) -> ExitCode {
    let packages = match crate::packages::load(extra) {
        Ok(packages) => packages,
        Err((path, message)) => {
            crate::packages::report_load_failure(&path, &message);
            return ExitCode::from(2);
        }
    };
    let options = match crate::packages::options(builtins, &packages) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("cannot read {}: {error}", file.display());
            return ExitCode::from(2);
        }
    };

    let document = parse_with(&text, &options);

    let mut seen: HashSet<(&str, usize)> = HashSet::with_capacity(document.problems.len());
    let mut unique: Vec<(&str, usize)> = Vec::new();
    for problem in &document.problems {
        let key = (problem.message.as_str(), problem.span.start);
        if seen.insert(key) {
            unique.push(key);
        }
    }

    let offsets: Vec<usize> = unique.iter().map(|&(_, start)| start).collect();
    let coords = line_cols(&text, &offsets);
    let mut found = false;
    for ((message, _), (line, column)) in unique.iter().zip(coords) {
        eprintln!("{line}:{column}: {message}");
        found = true;
    }

    // Latched errors are read after the parse: a hook that could not
    // continue records one for the host to take now.
    for package in &packages {
        let name = &package.manifest().extension.name;
        if let Some(error) = package.extension().take_error() {
            eprintln!("{name}: {error}");
            found = true;
        }
    }

    if found {
        ExitCode::FAILURE
    } else {
        println!("ok");
        ExitCode::SUCCESS
    }
}

/// Computes one-based `(line, column)` pairs for every byte offset in
/// `offsets` in a single forward pass over `text` (sorted offsets),
/// preserving the input order of `offsets`.
///
/// A line ends as the parser ends it: at `\n`, at `\r\n`, or at a lone
/// `\r`. The column counts Unicode scalar values, not bytes, and an
/// offset inside a multibyte character rounds down to its start.
fn line_cols(text: &str, offsets: &[usize]) -> Vec<(usize, usize)> {
    if offsets.is_empty() {
        return Vec::new();
    }
    let mut queries: Vec<(usize, usize)> = offsets
        .iter()
        .enumerate()
        .map(|(idx, &raw)| {
            let mut at = raw.min(text.len());
            while at > 0 && !text.is_char_boundary(at) {
                at -= 1;
            }
            (at, idx)
        })
        .collect();
    queries.sort_unstable_by_key(|&(at, _)| at);

    let bytes = text.as_bytes();
    let mut out = vec![(1usize, 1usize); offsets.len()];
    let mut line = 1usize;
    let mut column = 1usize;
    let mut chars = text.char_indices().peekable();

    for (target, idx) in queries {
        while let Some(&(pos, ch)) = chars.peek() {
            if pos >= target {
                break;
            }
            chars.next();
            match ch {
                '\n' => {
                    line += 1;
                    column = 1;
                }
                '\r' if bytes.get(pos + 1) != Some(&b'\n') => {
                    line += 1;
                    column = 1;
                }
                _ => {
                    column += 1;
                }
            }
        }
        out[idx] = (line, column);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::line_cols;

    fn line_col(text: &str, offset: usize) -> (usize, usize) {
        line_cols(text, &[offset])[0]
    }

    #[test]
    fn every_line_end_the_parser_knows_counts_once() {
        for line_end in ["\n", "\r", "\r\n"] {
            let text = ["é a", "", "b c"].join(line_end);
            assert_eq!(line_col(&text, 0), (1, 1), "{line_end:?}");
            assert_eq!(line_col(&text, 3), (1, 3), "{line_end:?}");
            // Inside the character: where it starts.
            assert_eq!(line_col(&text, 1), (1, 1), "{line_end:?}");
            let second = 4 + line_end.len();
            assert_eq!(line_col(&text, second), (2, 1), "{line_end:?}");
            let third = second + line_end.len();
            assert_eq!(line_col(&text, third + 2), (3, 3), "{line_end:?}");
            assert_eq!(line_col(&text, 99), (3, 4), "{line_end:?}");
            // Batch query in unsorted order with duplicates preserves input order.
            let batch = line_cols(&text, &[99, third + 2, 1, second, 3, 0, third + 2]);
            assert_eq!(
                batch,
                vec![(3, 4), (3, 3), (1, 1), (2, 1), (1, 3), (1, 1), (3, 3)],
                "{line_end:?}"
            );
        }
    }

    #[test]
    fn many_offsets_on_one_long_line_compute_in_one_pass() {
        let line = "éa".repeat(5_000);
        // Query 5,000 offsets in reverse order; single-pass stays fast and exact.
        let offsets: Vec<usize> = (0..5_000).rev().map(|i| i * 3).collect();
        let coords = line_cols(&line, &offsets);
        assert_eq!(coords.len(), 5_000);
        assert_eq!(coords[0], (1, 9_999));
        assert_eq!(coords[4_999], (1, 1));
    }
}
