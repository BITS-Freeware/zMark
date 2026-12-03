//! `zmark format`: a document written back as normalized Markdown.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Runs `zmark format FILE [--write]`.
///
/// The file is parsed with the `--builtin` extensions and every `--ext`
/// package registered, then written back by the CommonMark writer:
/// to standard output, or over the file itself with `write`. The file
/// is left untouched when it is already in normalized form. A package
/// that cannot load, a file that cannot be read and a file that cannot
/// be written each exit two.
pub(crate) fn run(file: &Path, write: bool, extra: &[PathBuf], builtins: &[String]) -> ExitCode {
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
    let document = zmark_core::parser::parse_with(&text, &options);
    let output = zmark_writer::to_common_mark_with(&document, &text, &options);
    if !write {
        print!("{output}");
        return ExitCode::SUCCESS;
    }
    if output == text {
        return ExitCode::SUCCESS;
    }
    match std::fs::write(file, output) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cannot write {}: {error}", file.display());
            ExitCode::from(2)
        }
    }
}
