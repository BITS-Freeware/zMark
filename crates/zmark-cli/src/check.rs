//! `zmark check`: report the problems a parse records about a
//! document, and any error an extension latched during the parse.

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

    let mut seen: Vec<(String, usize)> = Vec::new();
    let mut found = false;
    for problem in &document.problems {
        let key = (problem.message.clone(), problem.span.start);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let (line, column) = line_col(&text, problem.span.start);
        let message = &problem.message;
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

/// The one-based line and character column of a byte offset in `text`.
/// A line ends as the parser ends it: at a line feed, a carriage return,
/// or the two together. The column counts characters, not bytes, so
/// multibyte characters count as one.
fn line_col(text: &str, offset: usize) -> (usize, usize) {
    let mut offset = offset.min(text.len());
    while offset > 0 && !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let bytes = text.as_bytes();
    let ends = |at: &usize| match bytes[*at] {
        b'\n' => true,
        b'\r' => bytes.get(at + 1) != Some(&b'\n'),
        _ => false,
    };
    let line = 1 + (0..offset).filter(ends).count();
    let line_start = (0..offset).rev().find(ends).map_or(0, |at| at + 1);
    let column = text[line_start..offset].chars().count() + 1;
    (line, column)
}

#[cfg(test)]
mod tests {
    use super::line_col;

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
        }
    }
}
