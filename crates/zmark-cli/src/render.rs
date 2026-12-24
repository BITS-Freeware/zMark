//! `zmark render`: a document as HTML, the JSON tree format, mdast or
//! normalized Markdown, and `zmark ast`: the tree as pretty JSON.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use zmark_core::extension::{Options, RawHtml, SAFE_MAX_NESTING};
use zmark_core::parser::try_parse_with;

/// The raw HTML policies `--raw-html` takes (decision 0054).
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub(crate) enum RawHtmlFlag {
    /// Pass raw HTML through byte for byte (the default).
    Allow,
    /// Render raw HTML as visible text.
    Escape,
    /// Replace raw HTML with `<!-- raw HTML omitted -->`.
    Omit,
}

/// The safety flags `render` takes: the raw HTML policy and the input
/// limits.
#[derive(Debug, Default, clap::Args)]
pub(crate) struct Safety {
    /// Use the preset for untrusted Markdown: raw HTML omitted and
    /// nesting limited to 100. `--raw-html` and `--max-nesting`
    /// override its parts.
    #[arg(long)]
    pub(crate) safe: bool,
    /// What to do with raw HTML in HTML output.
    #[arg(long = "raw-html", value_enum, value_name = "POLICY")]
    pub(crate) raw_html: Option<RawHtmlFlag>,
    /// The deepest nesting of block quotes, list items and
    /// block-holding extension blocks; a marker past it stays text.
    #[arg(long = "max-nesting", value_name = "DEPTH")]
    pub(crate) max_nesting: Option<usize>,
    /// Refuse a file larger than this many bytes (exit code 2).
    #[arg(long = "max-input-bytes", value_name = "BYTES")]
    pub(crate) max_input_bytes: Option<usize>,
    /// With `--highlight`, leave a fenced block whose code is longer
    /// than this many bytes plain.
    #[arg(long = "max-highlight-bytes", value_name = "BYTES")]
    pub(crate) max_highlight_bytes: Option<usize>,
}

impl Safety {
    /// Applies the flags to `options`: the preset first, then each
    /// explicit flag.
    pub(crate) fn apply(&self, options: &mut Options) {
        if self.safe {
            options
                .raw_html(RawHtml::Omit)
                .max_nesting(SAFE_MAX_NESTING);
        }
        if let Some(flag) = self.raw_html {
            options.raw_html(match flag {
                RawHtmlFlag::Allow => RawHtml::Allow,
                RawHtmlFlag::Escape => RawHtml::Escape,
                RawHtmlFlag::Omit => RawHtml::Omit,
            });
        }
        if let Some(depth) = self.max_nesting {
            options.max_nesting(depth);
        }
        if let Some(bytes) = self.max_input_bytes {
            options.max_input_bytes(bytes);
        }
        if let Some(bytes) = self.max_highlight_bytes {
            options.max_highlight_bytes(bytes);
        }
    }
}

/// The formats `render` writes.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub(crate) enum Format {
    /// The HTML the renderer produces, safety policy applied.
    Html,
    /// The JSON tree format, `zmark/tree@1`.
    Json,
    /// The mdast (unist) export.
    Mdast,
    /// Normalized Markdown from the CommonMark writer, as `zmark
    /// format` prints it.
    Commonmark,
}

/// Runs `zmark render FILE --format html|json|mdast|commonmark [--highlight]
/// [--pretty] [--safe] [--raw-html POLICY] [--max-nesting DEPTH]
/// [--max-input-bytes BYTES] [--max-highlight-bytes BYTES]`.
///
/// The file is parsed with every `--ext` extension registered, then
/// serialized in the chosen format to standard output. Loading a
/// package that cannot load exits two; reading the file that cannot be
/// read exits two, and so does a file over `--max-input-bytes`.
/// `highlight` and the raw HTML policy apply to HTML output only; the
/// other formats ignore them. The nesting limit shapes the tree, so
/// every format sees it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run(
    file: &Path,
    format: Format,
    pretty: bool,
    extra: &[PathBuf],
    builtins: &[String],
    highlight: bool,
    safety: &Safety,
) -> ExitCode {
    let packages = match crate::packages::load(extra) {
        Ok(packages) => packages,
        Err((path, message)) => {
            crate::packages::report_load_failure(&path, &message);
            return ExitCode::from(2);
        }
    };
    let mut options = match crate::packages::options(builtins, &packages) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    if highlight {
        options.highlighter(std::sync::Arc::new(zmark_highlight::SyntaxHighlighter));
    }
    safety.apply(&mut options);
    let text = match read_input(file, options.input_limit()) {
        Ok(text) => text,
        Err(code) => return code,
    };

    let document = match try_parse_with(&text, &options) {
        Ok(document) => document,
        Err(too_large) => {
            eprintln!("cannot render {}: {too_large}", file.display());
            return ExitCode::from(2);
        }
    };
    let output = match format {
        Format::Html => zmark_core::basic_html::render_with(&document, &options),
        Format::Json => zmark_json::to_json(&document, &text, pretty),
        Format::Mdast => {
            let mdast = zmark_mdast::to_mdast(&text, &document);
            zmark_mdast::to_json(&mdast, pretty)
        }
        Format::Commonmark => {
            // The writer's output ends with its own line ending.
            print!(
                "{}",
                zmark_writer::to_common_mark_with(&document, &text, &options)
            );
            return ExitCode::SUCCESS;
        }
    };
    println!("{output}");
    ExitCode::SUCCESS
}

/// Reads `file` as UTF-8 text, streaming at most `limit + 1` bytes
/// before UTF-8 decoding when `--max-input-bytes` is active so an
/// oversized file is rejected without reading it all into memory.
fn read_input(file: &Path, limit: Option<usize>) -> Result<String, ExitCode> {
    let Some(max) = limit else {
        return std::fs::read_to_string(file).map_err(|error| {
            eprintln!("cannot read {}: {error}", file.display());
            ExitCode::from(2)
        });
    };
    let opened = std::fs::File::open(file).map_err(|error| {
        eprintln!("cannot read {}: {error}", file.display());
        ExitCode::from(2)
    })?;
    let mut bytes = Vec::new();
    (&opened)
        .take((max as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| {
            eprintln!("cannot read {}: {error}", file.display());
            ExitCode::from(2)
        })?;
    if bytes.len() > max {
        let size = opened
            .metadata()
            .map(|meta| meta.len().max(bytes.len() as u64))
            .unwrap_or(bytes.len() as u64);
        eprintln!(
            "cannot render {}: the input is {size} bytes, over the limit of {max} bytes",
            file.display()
        );
        return Err(ExitCode::from(2));
    }
    String::from_utf8(bytes).map_err(|error| {
        eprintln!("cannot read {}: {error}", file.display());
        ExitCode::from(2)
    })
}
