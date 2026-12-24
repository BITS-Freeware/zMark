//! Integration tests for the `zmark` binary's `check` and `ext check`
//! subcommands. Each test builds its fixture packages in a unique
//! temporary directory and runs the compiled binary against them, the
//! way a user would.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The next unique suffix for the temporary fixture directories.
static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(0);

/// A unique temporary directory, removed when the test ends.
struct TempDir(PathBuf);

impl TempDir {
    /// Creates the directory.
    fn new(tag: &str) -> Self {
        let unique = NEXT_DIRECTORY.fetch_add(1, Ordering::SeqCst);
        let path =
            std::env::temp_dir().join(format!("zmark-cli-{tag}-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&path).expect("the temporary directory is created");
        Self(path)
    }

    /// The directory's path.
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs the `zmark` binary with `args` and returns its output.
fn run_cli<I, S>(args: I) -> std::process::Output
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    std::process::Command::new(env!("CARGO_BIN_EXE_zmark"))
        .args(args)
        .output()
        .expect("the zmark binary runs")
}

/// The stderr as text.
fn stderr_of(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The stdout as text.
fn stdout_of(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The fence line the spec example format opens and closes examples
/// with: exactly thirty-two backticks.
fn fence() -> String {
    "`".repeat(32)
}

/// One spec example in the CommonMark example format.
fn example(markdown: &str, expected: &str) -> String {
    format!(
        "{} example\n{markdown}\n.\n{expected}\n{}\n",
        fence(),
        fence()
    )
}

/// A spec file holding `examples` under one section heading.
fn spec(examples: &str) -> String {
    format!("# Examples\n\n{examples}")
}

/// The manifest text for a package whose behavior is one inline span,
/// with `extra` added to the `[extension]` table.
fn manifest(name: &str, kind: &str, open: &str, close: &str, html: &str, extra: &str) -> String {
    format!(
        "[extension]\nname = \"{name}\"\nversion = \"1.0.0\"\nformat = \"1.0\"\n\
         description = \"A test extension\"\nlicense = \"MIT\"\n{extra}\
         [[kinds]]\nkind = \"{kind}\"\ninline_text = true\nattrs = [\"color\"]\n\
         [[inline_span]]\nkind = \"{kind}\"\nopen = \"{open}\"\nclose = \"{close}\"\n\
         html = \"{html}\"\n"
    )
}

/// The manifest for the `==highlight==` package named `name`.
fn highlight_manifest(name: &str, extra: &str) -> String {
    manifest(name, "hl", "==", "==", "<mark>{children}</mark>", extra)
}

/// Writes one fixture package into `root` and returns its directory.
fn package(root: &Path, name: &str, manifest_text: &str, spec_text: &str) -> PathBuf {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).expect("the package directory is created");
    std::fs::write(dir.join("extension.toml"), manifest_text).expect("the manifest is written");
    std::fs::write(dir.join("spec.md"), spec_text).expect("the spec is written");
    dir
}

#[test]
fn ext_check_passes_a_correct_package() {
    let temp = TempDir::new("pass");
    let alpha = package(
        temp.path(),
        "alpha",
        &highlight_manifest("alpha", ""),
        &spec(&example("a ==mark== b", "<p>a <mark>mark</mark> b</p>")),
    );
    let output = run_cli(["ext", "check", alpha.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr_of(&output));
    assert_eq!(stdout_of(&output), "", "success stays quiet");
}

#[test]
fn ext_check_runs_with_a_registered_dependency() {
    let temp = TempDir::new("dependency");
    let main = package(
        temp.path(),
        "main",
        &highlight_manifest("main", ""),
        &spec(
            &(example("a ==mark== b", "<p>a <mark>mark</mark> b</p>")
                + &example("a ++u++ b", "<p>a <u>u</u> b</p>")),
        ),
    );
    let other = package(
        temp.path(),
        "other",
        &manifest("other", "ul", "++", "++", "<u>{children}</u>", ""),
        &spec(&example("a ++u++ b", "<p>a <u>u</u> b</p>")),
    );
    let output = run_cli([
        "ext",
        "check",
        main.to_str().unwrap(),
        "--ext",
        other.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr_of(&output));
}

#[test]
fn ext_check_reports_failing_examples() {
    let temp = TempDir::new("failing");
    let alpha = package(
        temp.path(),
        "alpha",
        &highlight_manifest("alpha", ""),
        &spec(&example("a ==mark== b", "<p>wrong</p>")),
    );
    let output = run_cli(["ext", "check", alpha.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = stderr_of(&output);
    assert!(stderr.contains("passed 0 of 1"), "{stderr}");
    assert!(stderr.contains("example 1"), "{stderr}");
    assert!(stderr.contains("expected:"), "{stderr}");
    assert!(stderr.contains("<p>wrong</p>"), "{stderr}");
    assert!(stderr.contains("actual:"), "{stderr}");
    assert!(stderr.contains("<p>a <mark>mark</mark> b</p>"), "{stderr}");
}

#[test]
fn ext_check_reports_a_broken_manifest() {
    let temp = TempDir::new("manifest");
    let broken = temp.path().join("broken");
    std::fs::create_dir_all(&broken).expect("the package directory is created");
    std::fs::write(broken.join("extension.toml"), "not [ valid").expect("the manifest is written");
    std::fs::write(broken.join("spec.md"), spec(&example("x", "<p>x</p>")))
        .expect("the spec is written");
    let output = run_cli(["ext", "check", broken.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = stderr_of(&output);
    assert!(stderr.contains("broken"), "{stderr}");
}

#[test]
fn ext_manifest_validates_without_running_the_spec() {
    let temp = TempDir::new("manifestcheck");
    // A valid package passes even when its spec examples are wrong:
    // this command is the validation half of `ext check`.
    let alpha = package(
        temp.path(),
        "alpha",
        &highlight_manifest("alpha", ""),
        &spec(&example("a ==mark== b", "<p>wrong</p>")),
    );
    let output = run_cli(["ext", "manifest", alpha.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr_of(&output));
    assert_eq!(stdout_of(&output), "", "success stays quiet");

    // An unsupported format version is rejected with the loader's
    // one-line message.
    let old_manifest =
        highlight_manifest("old", "").replace("format = \"1.0\"", "format = \"2.0\"");
    let old = package(
        temp.path(),
        "old",
        &old_manifest,
        &spec(&example("x", "<p>x</p>")),
    );
    let output = run_cli(["ext", "manifest", old.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = stderr_of(&output);
    assert!(stderr.contains("extension.format"), "{stderr}");
    assert!(stderr.contains("not supported"), "{stderr}");
}

#[test]
fn ext_check_rejects_conflicting_packages() {
    let temp = TempDir::new("conflict");
    let alpha = package(
        temp.path(),
        "alpha",
        &highlight_manifest("alpha", "conflicts = [\"beta\"]\n"),
        &spec(&example("a ==mark== b", "<p>a <mark>mark</mark> b</p>")),
    );
    let beta = package(
        temp.path(),
        "beta",
        &manifest("beta", "ul", "++", "++", "<u>{children}</u>", ""),
        &spec(&example("a ++u++ b", "<p>a <u>u</u> b</p>")),
    );
    let output = run_cli([
        "ext",
        "check",
        alpha.to_str().unwrap(),
        "--ext",
        beta.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = stderr_of(&output);
    assert!(stderr.contains("conflicts"), "{stderr}");
    assert!(stderr.contains("alpha"), "{stderr}");
    assert!(stderr.contains("beta"), "{stderr}");
}

#[test]
fn ext_check_rejects_duplicate_names() {
    let temp = TempDir::new("duplicate");
    let first = package(
        temp.path(),
        "first",
        &highlight_manifest("dup", ""),
        &spec(&example("a ==mark== b", "<p>a <mark>mark</mark> b</p>")),
    );
    let second = package(
        temp.path(),
        "second",
        &highlight_manifest("dup", ""),
        &spec(&example("a ==mark== b", "<p>a <mark>mark</mark> b</p>")),
    );
    let output = run_cli([
        "ext",
        "check",
        first.to_str().unwrap(),
        "--ext",
        second.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = stderr_of(&output);
    assert!(
        stderr.contains("duplicate extension name 'dup'"),
        "{stderr}"
    );
}

/// The commands that render or check a document hold the loaded set to
/// the same rules as `ext check`.
#[test]
fn a_set_of_packages_that_conflict_is_refused_by_every_command() {
    let temp = TempDir::new("conflicting-set");
    let file = temp.path().join("doc.md");
    std::fs::write(&file, "a ==mark== b\n").expect("the document is written");
    let file = file.to_str().unwrap();
    let examples = spec(&example("a", "<p>a</p>"));
    let alpha = package(
        temp.path(),
        "alpha",
        &highlight_manifest("alpha", "conflicts = [\"beta\", \"math\"]\n"),
        &examples,
    );
    let beta = package(
        temp.path(),
        "beta",
        &manifest("beta", "other", "%%", "%%", "<b>{children}</b>", ""),
        &examples,
    );
    let gamma = package(
        temp.path(),
        "gamma",
        &manifest("gamma", "hl", "%%", "%%", "<b>{children}</b>", ""),
        &examples,
    );
    let marks = package(
        temp.path(),
        "marks",
        &manifest("marks", "mark", "%%", "%%", "<b>{children}</b>", ""),
        &examples,
    );
    let [alpha, beta, gamma, marks] =
        [&alpha, &beta, &gamma, &marks].map(|path| path.to_str().unwrap());
    let same_kind = "extensions 'alpha' and 'gamma' both declare the kind 'hl'";
    let cases: [(&[&str], &str); 4] = [
        (
            &["--ext", beta, "--ext", alpha],
            "extension 'alpha' conflicts with 'beta'",
        ),
        (
            &["--builtin", "math", "--ext", alpha],
            "extension 'alpha' conflicts with 'math'",
        ),
        (&["--ext", alpha, "--ext", gamma], same_kind),
        (
            &["--builtin", "highlight", "--ext", marks],
            "extensions 'highlight' and 'marks' both declare the kind 'mark'",
        ),
    ];
    for command in ["render", "check", "format"] {
        for (flags, expected) in &cases {
            let output = run_cli([command].iter().chain(*flags).chain([&file]));
            assert_eq!(output.status.code(), Some(2), "{command} {flags:?}");
            assert!(
                stderr_of(&output).contains(expected),
                "{command}: {}",
                stderr_of(&output)
            );
        }
        let output = run_cli([command, "--ext", beta, "--ext", gamma, file]);
        assert_ne!(output.status.code(), Some(2), "{}", stderr_of(&output));
    }
    let output = run_cli(["ext", "check", gamma, "--ext", alpha]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr_of(&output).contains("extensions 'gamma' and 'alpha' both declare the kind 'hl'"),
        "{}",
        stderr_of(&output)
    );
}

#[test]
fn ext_check_reports_a_spec_without_examples() {
    let temp = TempDir::new("empty-spec");
    let alpha = package(
        temp.path(),
        "alpha",
        &highlight_manifest("alpha", ""),
        "# A section with no examples\n",
    );
    let output = run_cli(["ext", "check", alpha.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = stderr_of(&output);
    assert!(stderr.contains("spec.md contains no examples"), "{stderr}");
}

#[test]
fn ext_check_prints_at_most_ten_failing_examples_in_full() {
    let checked = |count: usize| {
        let temp = TempDir::new(&format!("cap-{count}"));
        let mut examples = String::new();
        for number in 0..count {
            examples += &example(&format!("word {number}"), "<p>incorrect</p>");
        }
        let alpha = package(
            temp.path(),
            "alpha",
            &highlight_manifest("alpha", ""),
            &spec(&examples),
        );
        let output = run_cli(["ext", "check", alpha.to_str().unwrap()]);
        assert_eq!(output.status.code(), Some(1));
        stderr_of(&output)
    };
    let stderr = checked(10);
    assert!(stderr.contains("passed 0 of 10"), "{stderr}");
    assert!(stderr.contains("example 10"), "{stderr}");
    assert!(!stderr.contains("more"), "{stderr}");
    let stderr = checked(12);
    assert!(stderr.contains("passed 0 of 12"), "{stderr}");
    assert!(stderr.contains("... and 2 more"), "{stderr}");
    assert!(!stderr.contains("example 11"), "{stderr}");
    assert!(!stderr.contains("example 12"), "{stderr}");
}

#[test]
fn check_accepts_a_clean_document() {
    let temp = TempDir::new("clean");
    let file = temp.path().join("doc.md");
    std::fs::write(&file, "hello world\n").expect("the document is written");
    let output = run_cli(["check", file.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr_of(&output));
    assert_eq!(stdout_of(&output), "ok\n");
    assert_eq!(stderr_of(&output), "");
}

#[test]
fn check_reports_a_broken_reference_with_its_position() {
    let temp = TempDir::new("reference");
    let file = temp.path().join("doc.md");
    std::fs::write(&file, "[text][missing]\n").expect("the document is written");
    let output = run_cli(["check", file.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    // The parser records the failed group twice with the same message
    // and span; the report deduplicates the pair to one line.
    assert_eq!(
        stderr_of(&output),
        "1:1: no link reference definition for 'missing'\n"
    );
}

#[test]
fn check_reports_each_failing_line() {
    let temp = TempDir::new("lines");
    let file = temp.path().join("doc.md");
    std::fs::write(&file, "first\n\nsee [word] text\n").expect("the document is written");
    let output = run_cli(["check", file.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = stderr_of(&output);
    assert!(
        stderr.contains("3:1: no link reference definition for 'word'"),
        "{stderr}"
    );
}

#[test]
fn check_reports_a_missing_file() {
    let temp = TempDir::new("missing-file");
    let file = temp.path().join("absent.md");
    let output = run_cli(["check", file.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = stderr_of(&output);
    assert!(stderr.contains("cannot read"), "{stderr}");
}

#[test]
fn check_reports_an_extension_load_failure() {
    let temp = TempDir::new("load-failure");
    let broken = temp.path().join("broken");
    std::fs::create_dir_all(&broken).expect("the package directory is created");
    std::fs::write(broken.join("extension.toml"), "not [ valid").expect("the manifest is written");
    let file = temp.path().join("doc.md");
    std::fs::write(&file, "hello world\n").expect("the document is written");
    let output = run_cli([
        "check",
        file.to_str().unwrap(),
        "--ext",
        broken.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = stderr_of(&output);
    assert!(stderr.contains("broken"), "{stderr}");
}

#[test]
fn render_html_matches_the_renderer() {
    let temp = TempDir::new("render-html");
    let file = temp.path().join("doc.md");
    std::fs::write(&file, "# Hi\n\nSome *text*.\n").expect("the document is written");
    let output = run_cli(["render", file.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        stdout_of(&output),
        "<h1>Hi</h1>\n<p>Some <em>text</em>.</p>\n\n"
    );
}

#[test]
fn render_json_carries_the_format_tag() {
    let temp = TempDir::new("render-json");
    let file = temp.path().join("doc.md");
    std::fs::write(&file, "*a* [b](/u)\n\n[r]: /r\n").expect("the document is written");
    let output = run_cli(["render", file.to_str().unwrap(), "--format", "json"]);
    assert_eq!(output.status.code(), Some(0));
    let stdout = stdout_of(&output);
    let value: serde_json::Value = serde_json::from_str(&stdout).expect("the tree output is JSON");
    assert_eq!(value["format"], "zmark/tree@1");
    assert_eq!(value["root"]["children"][0]["type"], "paragraph");
    assert!(value["linkDefs"].as_array().expect("defs").len() == 1);
    assert!(value["problems"].as_array().expect("problems").is_empty());
}

#[test]
fn ast_prints_the_same_tree_pretty() {
    let temp = TempDir::new("ast");
    let file = temp.path().join("doc.md");
    std::fs::write(&file, "# One\n\n*two*.\n").expect("the document is written");
    let ast = run_cli(["ast", file.to_str().unwrap()]);
    assert_eq!(ast.status.code(), Some(0));
    let json = run_cli([
        "render",
        file.to_str().unwrap(),
        "--format",
        "json",
        "--pretty",
    ]);
    assert_eq!(json.status.code(), Some(0));
    assert_eq!(stdout_of(&ast), stdout_of(&json));
    let value: serde_json::Value =
        serde_json::from_str(&stdout_of(&ast)).expect("the ast output is JSON");
    assert_eq!(value["format"], "zmark/tree@1");
}

#[test]
fn render_mdast_exports_the_unist_shape() {
    let temp = TempDir::new("render-mdast");
    let file = temp.path().join("doc.md");
    std::fs::write(&file, "# One\n").expect("the document is written");
    let output = run_cli(["render", file.to_str().unwrap(), "--format", "mdast"]);
    assert_eq!(output.status.code(), Some(0));
    let stdout = stdout_of(&output);
    let value: serde_json::Value = serde_json::from_str(&stdout).expect("the mdast output is JSON");
    assert_eq!(value["type"], "root");
    assert_eq!(value["children"][0]["type"], "heading");
    assert_eq!(value["children"][0]["depth"], 1);
}

#[test]
fn render_reports_a_missing_file() {
    let temp = TempDir::new("render-missing");
    let file = temp.path().join("absent.md");
    let output = run_cli(["render", file.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr_of(&output).contains("cannot read"));
}

#[test]
fn render_enables_built_ins_by_name() {
    let temp = TempDir::new("render-builtin");
    let file = temp.path().join("doc.md");
    std::fs::write(&file, "$x$ [[Page]] ==m== ~~d~~\n").expect("the document is written");
    let output = run_cli([
        "render",
        file.to_str().unwrap(),
        "--builtin",
        "gfm",
        "--builtin",
        "math",
        "--builtin",
        "wiki_links",
        "--builtin",
        "highlight",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr_of(&output));
    assert_eq!(
        stdout_of(&output),
        "<p><span data-math-style=\"inline\">x</span> \
         <a href=\"Page\" class=\"wikilink\">Page</a> \
         <mark>m</mark> <del>d</del></p>\n\n"
    );
}

#[test]
fn render_without_built_ins_stays_plain_commonmark() {
    let temp = TempDir::new("render-plain");
    let file = temp.path().join("doc.md");
    std::fs::write(&file, "$x$ ==m==\n").expect("the document is written");
    let output = run_cli(["render", file.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(stdout_of(&output), "<p>$x$ ==m==</p>\n\n");
}

#[test]
fn check_and_ast_accept_built_ins() {
    let temp = TempDir::new("check-builtin");
    let file = temp.path().join("doc.md");
    std::fs::write(&file, "[^1]\n\n[^1]: note\n").expect("the document is written");
    let check = run_cli(["check", file.to_str().unwrap(), "--builtin", "footnotes"]);
    assert_eq!(check.status.code(), Some(0), "{}", stderr_of(&check));
    let ast = run_cli(["ast", file.to_str().unwrap(), "--builtin", "all"]);
    assert_eq!(ast.status.code(), Some(0), "{}", stderr_of(&ast));
    assert!(stdout_of(&ast).contains("footnote"));
}

#[test]
fn an_unknown_built_in_is_a_usage_error() {
    let temp = TempDir::new("render-unknown-builtin");
    let file = temp.path().join("doc.md");
    std::fs::write(&file, "a\n").expect("the document is written");
    let output = run_cli(["render", file.to_str().unwrap(), "--builtin", "nope"]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = stderr_of(&output);
    assert!(stderr.contains("unknown built-in 'nope'"), "{stderr}");
    assert!(stderr.contains("wiki_links"), "{stderr}");
}

#[test]
fn a_package_cannot_share_an_enabled_built_in_name() {
    let temp = TempDir::new("render-builtin-clash");
    let dir = package(
        temp.path(),
        "highlight",
        &highlight_manifest("highlight", ""),
        &spec(""),
    );
    let file = temp.path().join("doc.md");
    std::fs::write(&file, "==a==\n").expect("the document is written");
    let output = run_cli([
        "render",
        file.to_str().unwrap(),
        "--builtin",
        "highlight",
        "--ext",
        dir.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr_of(&output).contains("has the name of an enabled built-in"),
        "{}",
        stderr_of(&output)
    );
    let alone = run_cli([
        "render",
        file.to_str().unwrap(),
        "--ext",
        dir.to_str().unwrap(),
    ]);
    assert_eq!(alone.status.code(), Some(0), "{}", stderr_of(&alone));
}

// ---------------------------------------------------------------------------
// The raw HTML policy and the limits (decision 0054).
// ---------------------------------------------------------------------------

/// Renders `markdown` with `flags` and returns the exit code and the
/// standard output.
fn render_with_flags(tag: &str, markdown: &str, flags: &[&str]) -> (Option<i32>, String, String) {
    let temp = TempDir::new(tag);
    let file = temp.path().join("doc.md");
    std::fs::write(&file, markdown).expect("the document is written");
    let mut args = vec!["render", file.to_str().unwrap()];
    args.extend_from_slice(flags);
    let output = run_cli(args);
    (output.status.code(), stdout_of(&output), stderr_of(&output))
}

#[test]
fn render_raw_html_policies() {
    let source = "<div>x</div>\n\na <b>c</b>\n";
    let (code, allow, _) = render_with_flags("raw-allow", source, &[]);
    assert_eq!(code, Some(0));
    assert_eq!(allow, "<div>x</div>\n<p>a <b>c</b></p>\n\n");
    let (_, escape, _) = render_with_flags("raw-escape", source, &["--raw-html", "escape"]);
    assert_eq!(
        escape,
        "&lt;div&gt;x&lt;/div&gt;\n<p>a &lt;b&gt;c&lt;/b&gt;</p>\n\n"
    );
    let (_, omit, _) = render_with_flags("raw-omit", source, &["--raw-html", "omit"]);
    assert_eq!(
        omit,
        "<!-- raw HTML omitted -->\n<p>a <!-- raw HTML omitted -->c<!-- raw HTML omitted --></p>\n\n"
    );
    let (code, _, stderr) = render_with_flags("raw-bad", source, &["--raw-html", "strip"]);
    assert_eq!(code, Some(2));
    assert!(stderr.contains("allow"), "{stderr}");
}

#[test]
fn render_safe_preset_and_its_overrides() {
    let source = "<b>x</b>\n\n>>> deep\n";
    let (_, safe, _) = render_with_flags("safe", source, &["--safe"]);
    assert!(safe.starts_with("<p><!-- raw HTML omitted -->x"), "{safe}");
    assert_eq!(safe.matches("<blockquote>").count(), 3);
    let (_, overridden, _) = render_with_flags(
        "safe-override",
        source,
        &["--safe", "--raw-html", "allow", "--max-nesting", "1"],
    );
    assert_eq!(
        overridden,
        "<p><b>x</b></p>\n<blockquote>\n<p>&gt;&gt; deep</p>\n</blockquote>\n\n"
    );
}

#[test]
fn render_refuses_a_file_over_the_size_limit() {
    let (code, stdout, stderr) =
        render_with_flags("too-large", "0123456789\n", &["--max-input-bytes", "10"]);
    assert_eq!(code, Some(2));
    assert_eq!(stdout, "");
    assert!(stderr.contains("over the limit of 10 bytes"), "{stderr}");
    let (code, _, _) = render_with_flags("fits", "0123456789\n", &["--max-input-bytes", "11"]);
    assert_eq!(code, Some(0));
}

#[test]
fn render_refuses_oversized_file_before_utf8_decoding() {
    // 10 valid ASCII bytes followed by invalid UTF-8 bytes past the limit:
    // streaming Read::take(limit + 1) must reject the size limit before
    // attempting UTF-8 decoding on the rest of the file.
    let temp = TempDir::new("oversized-non-utf8");
    let file = temp.path().join("big.md");
    let mut bytes = b"0123456789".to_vec();
    bytes.extend_from_slice(&[0xff; 4096]);
    std::fs::write(&file, &bytes).expect("write oversized binary file");
    let output = run_cli(["render", file.to_str().unwrap(), "--max-input-bytes", "10"]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stdout_of(&output), "");
    let stderr = stderr_of(&output);
    assert!(
        stderr.contains("over the limit of 10 bytes"),
        "expected size-limit error before UTF-8 decode: {stderr}"
    );
}

#[test]
fn the_highlight_budget_leaves_a_longer_block_plain() {
    // "let x = 1;\n" is 11 bytes.
    let source = "```rust\nlet x = 1;\n```\n";
    let (code, highlighted, _) = render_with_flags(
        "budget-fits",
        source,
        &["--highlight", "--max-highlight-bytes", "11"],
    );
    assert_eq!(code, Some(0));
    assert!(highlighted.contains("<span"), "{highlighted}");
    let (code, plain, _) = render_with_flags(
        "budget-over",
        source,
        &["--highlight", "--max-highlight-bytes", "10"],
    );
    assert_eq!(code, Some(0));
    assert_eq!(
        plain,
        "<pre><code class=\"language-rust\">let x = 1;\n</code></pre>\n\n"
    );
}

#[test]
fn the_nesting_limit_shapes_every_format() {
    let (_, json, _) = render_with_flags(
        "nest-json",
        "> > x\n",
        &["--format", "json", "--max-nesting", "1"],
    );
    let value: serde_json::Value = serde_json::from_str(&json).expect("the tree output is JSON");
    let quote = &value["root"]["children"][0];
    assert_eq!(quote["type"], "block_quote");
    assert_eq!(quote["children"][0]["type"], "paragraph");
}

#[test]
fn format_prints_normalized_markdown_with_extensions() {
    let temp = TempDir::new("format");
    let file = temp.path().join("doc.md");
    let source = "Title\n=====\n\n* a ~~b~~\n\n|x|y|\n|:-|-:|\n|1|2|\n";
    std::fs::write(&file, source).expect("the document is written");
    let output = run_cli(["format", file.to_str().unwrap(), "--builtin", "gfm"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr_of(&output));
    assert_eq!(
        stdout_of(&output),
        "# Title\n\n- a ~~b~~\n\n| x | y |\n| :-- | --: |\n| 1 | 2 |\n"
    );
    let unchanged = std::fs::read_to_string(&file).expect("the document is read");
    assert_eq!(unchanged, source, "format without --write leaves the file");
}

#[test]
fn format_write_replaces_the_file() {
    let temp = TempDir::new("format-write");
    let file = temp.path().join("doc.md");
    std::fs::write(&file, "Title\n=====\n\nSee $x$.\n").expect("the document is written");
    let output = run_cli([
        "format",
        file.to_str().unwrap(),
        "--write",
        "--builtin",
        "math",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr_of(&output));
    assert_eq!(stdout_of(&output), "");
    let written = std::fs::read_to_string(&file).expect("the document is read");
    assert_eq!(written, "# Title\n\nSee $x$.\n");
}

#[test]
fn render_commonmark_matches_format() {
    let temp = TempDir::new("render-commonmark");
    let file = temp.path().join("doc.md");
    std::fs::write(&file, "Text[^n]\n\n[^n]: A *note*.\n").expect("the document is written");
    let path = file.to_str().unwrap();
    let render = run_cli([
        "render",
        path,
        "--format",
        "commonmark",
        "--builtin",
        "footnotes",
    ]);
    assert_eq!(render.status.code(), Some(0), "{}", stderr_of(&render));
    let format = run_cli(["format", path, "--builtin", "footnotes"]);
    assert_eq!(stdout_of(&render), stdout_of(&format));
    assert_eq!(stdout_of(&render), "Text[^n]\n\n[^n]: A *note*.\n");
}

#[test]
fn format_reports_a_missing_file() {
    let temp = TempDir::new("format-missing");
    let file = temp.path().join("absent.md");
    let output = run_cli(["format", file.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr_of(&output).contains("cannot read"));
}
