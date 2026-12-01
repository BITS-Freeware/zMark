//! The zMark command-line tool: `render`, `check`, `ast`, `format`,
//! `ext check`, `ext manifest`.
//!
//! Loading files is the CLI's job: the core itself takes a `&str` and touches nothing
//! outside its caller.

mod check;
mod ext_check;
mod format;
mod manifest_check;
mod packages;
mod render;

use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::process::ExitCode;

/// The zMark command-line tool.
#[derive(Debug, Parser)]
#[command(name = "zmark", version, about = "The zMark Markdown tool")]
struct Cli {
    /// The subcommand to run.
    #[command(subcommand)]
    command: Command,
}

/// The subcommands the tool knows.
#[derive(Debug, Subcommand)]
enum Command {
    /// Work with extension packages.
    Ext {
        /// The extension subcommand to run.
        #[command(subcommand)]
        command: ExtCommand,
    },
    /// Render a document as HTML, the JSON tree, mdast or normalized
    /// Markdown.
    Render {
        /// The Markdown file to render.
        file: PathBuf,
        /// The output format.
        #[arg(long = "format", value_enum, default_value_t = render::Format::Html)]
        format: render::Format,
        /// Extension packages to load and register for the parse.
        #[arg(long = "ext")]
        ext: Vec<PathBuf>,
        /// Built-in extensions to enable by name (`gfm`, `all`, `math`,
        /// ...); repeatable, applied before any `--ext` package.
        #[arg(long = "builtin", value_name = "NAME")]
        builtin: Vec<String>,
        /// Highlight fenced code blocks in HTML output (off by
        /// default, so plain output stays byte-identical).
        #[arg(long)]
        highlight: bool,
        /// Pretty-print JSON output.
        #[arg(long)]
        pretty: bool,
        /// The limits and the raw HTML policy.
        #[command(flatten)]
        safety: render::Safety,
    },
    /// Print the document's tree as pretty JSON, the JSON tree format.
    Ast {
        /// The Markdown file to print.
        file: PathBuf,
        /// Extension packages to load and register for the parse.
        #[arg(long = "ext")]
        ext: Vec<PathBuf>,
        /// Built-in extensions to enable by name (`gfm`, `all`, `math`,
        /// ...); repeatable, applied before any `--ext` package.
        #[arg(long = "builtin", value_name = "NAME")]
        builtin: Vec<String>,
    },
    /// Write a document back as normalized Markdown, keeping every
    /// extension's syntax.
    Format {
        /// The Markdown file to format.
        file: PathBuf,
        /// Replace the file with the formatted text instead of printing
        /// it.
        #[arg(long)]
        write: bool,
        /// Extension packages to load and register for the parse.
        #[arg(long = "ext")]
        ext: Vec<PathBuf>,
        /// Built-in extensions to enable by name (`gfm`, `all`, `math`,
        /// ...); repeatable, applied before any `--ext` package.
        #[arg(long = "builtin", value_name = "NAME")]
        builtin: Vec<String>,
    },
    /// Check a Markdown document for problems.
    Check {
        /// The Markdown file to check.
        file: PathBuf,
        /// Extension packages to load and register for the parse.
        #[arg(long = "ext")]
        ext: Vec<PathBuf>,
        /// Built-in extensions to enable by name (`gfm`, `all`, `math`,
        /// ...); repeatable, applied before any `--ext` package.
        #[arg(long = "builtin", value_name = "NAME")]
        builtin: Vec<String>,
    },
}

/// The extension package subcommands.
#[derive(Debug, Subcommand)]
enum ExtCommand {
    /// Run a package's conformance examples against the engine.
    Check {
        /// The extension package directory to check.
        path: PathBuf,
        /// Additional extension packages to load alongside it.
        #[arg(long = "ext")]
        ext: Vec<PathBuf>,
    },
    /// Validate a package's manifest and behavior without running
    /// its spec.
    Manifest {
        /// The extension package directory to validate.
        path: PathBuf,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Ext {
            command: ExtCommand::Check { path, ext },
        } => ext_check::run(&path, &ext),
        Command::Ext {
            command: ExtCommand::Manifest { path },
        } => manifest_check::run(&path),
        Command::Render {
            file,
            format,
            ext,
            builtin,
            highlight,
            pretty,
            safety,
        } => render::run(&file, format, pretty, &ext, &builtin, highlight, &safety),
        Command::Ast { file, ext, builtin } => render::run(
            &file,
            render::Format::Json,
            true,
            &ext,
            &builtin,
            false,
            &render::Safety::default(),
        ),
        Command::Format {
            file,
            write,
            ext,
            builtin,
        } => format::run(&file, write, &ext, &builtin),
        Command::Check { file, ext, builtin } => check::run(&file, &ext, &builtin),
    }
}
