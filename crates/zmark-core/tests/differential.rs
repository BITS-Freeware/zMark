//! Differential tests against the reference implementation.
//!
//! Inputs are generated deterministically from a Markdown vocabulary and
//! run through both engines; the HTML output must be byte-identical,
//! except in the ways `explained` checks: zMark's URL policy, and places
//! where cmark 0.31.2 departs from the specification. The
//! tests skip themselves when cmark 0.31.2 is not on PATH, unless
//! `ZMARK_REQUIRE_CMARK` is set, which makes that a failure. CI builds
//! that version on Linux and macOS and sets it, so a skip there cannot
//! pass for a comparison.

use std::path::PathBuf;
use std::process::Command;

/// The seed for the deterministic generator; fixed so failures reproduce.
const SEED: u64 = 0x4745_4953_5434; // "ZMARK"

/// Deterministic xorshift64* generator.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// The vocabulary: tokens that exercise block structure, emphasis,
/// links, code, HTML and escapes.
const TOKENS: &[&str] = &[
    "# ",
    "## ",
    "### ",
    ">",
    ">>",
    "- ",
    "* ",
    "1. ",
    "2) ",
    "    ",
    "```",
    "```rust",
    "~~~",
    "\n",
    "\n\n",
    " ",
    "\t",
    "a",
    "b",
    "foo",
    "bar",
    "*",
    "**",
    "***",
    "_",
    "__",
    "`",
    "``",
    "[",
    "]",
    "[a]",
    "[a]:",
    "[a]: /u",
    "[a]: /u \"t\"",
    "(",
    ")",
    "(/u)",
    "(\"t\")",
    "!",
    "![a]",
    "<",
    ">",
    "<b>",
    "</b>",
    "<!--",
    "-->",
    "&amp;",
    "&",
    "\\",
    "\\*",
    "\\`",
    "|",
    "---",
    "===",
    "___",
    "___\n",
    "x\n===",
    "a  \n",
    "\r\n",
    "0",
    "1",
    ".",
    ":",
    "\"",
    "'",
    "\u{00E9}",
    "\u{4E2D}",
    "\u{0301}",
    "\u{FFFD}",
    "<http://x.y>",
    "http://x.y",
    "www.x.y",
];

fn generate(rng: &mut Rng, token_count: usize) -> String {
    let mut out = String::new();
    for _ in 0..token_count {
        out.push_str(TOKENS[rng.below(TOKENS.len())]);
    }
    out
}

/// Whether the reference implementation is there to compare with. Only
/// 0.31.2 output matches this suite: other versions differ by spec
/// changes, so they must not be compared.
///
/// # Panics
///
/// When it is not and `ZMARK_REQUIRE_CMARK` is set.
fn reference_available() -> bool {
    let found = cmark_version();
    if found.as_deref() == Some("0.31.2") {
        return true;
    }
    let found = found.map_or("no cmark".to_owned(), |version| format!("cmark {version}"));
    assert!(
        std::env::var_os("ZMARK_REQUIRE_CMARK").is_none(),
        "this suite needs cmark 0.31.2 on PATH and found {found}"
    );
    eprintln!("skipping: this suite needs cmark 0.31.2 on PATH and found {found}");
    false
}

/// The version of the `cmark` on PATH, or `None` when there is none.
fn cmark_version() -> Option<String> {
    let out = Command::new("cmark").arg("--version").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    // The first line looks like `cmark 0.31.2 - CommonMark converter`;
    // pick the token that is a dotted triple of numbers rather than
    // counting positions, which vary between builds.
    text.split_whitespace()
        .find(|token| is_version_token(token))
        .map(|version| version.trim().to_owned())
}

fn is_version_token(token: &str) -> bool {
    let all_digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let mut parts = token.split('.');
    all_digits(parts.next().unwrap_or(""))
        && all_digits(parts.next().unwrap_or(""))
        && all_digits(parts.next().unwrap_or(""))
        && parts.next().is_none()
}

fn reference_html(src: &str) -> String {
    reference_html_with(src, true)
}

/// The reference's output in its default safe mode, which replaces
/// raw HTML with a marker: the reference for the `omit` policy.
fn reference_safe_html(src: &str) -> String {
    reference_html_with(src, false)
}

fn reference_html_with(src: &str, allow_raw_html: bool) -> String {
    use std::io::Write;
    let mut args = vec!["--to", "html", "--width", "0"];
    if allow_raw_html {
        args.push("--unsafe");
    }
    let mut child = Command::new("cmark")
        .args(&args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn cmark");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(src.as_bytes())
        .expect("write stdin");
    let out = child.wait_with_output().expect("wait for cmark");
    assert!(out.status.success(), "cmark failed");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn ours_html(src: &str) -> String {
    zmark_core::basic_html::render(&zmark_core::parser::parse_document(src))
}

/// The reference CLI's output and our own now agree exactly, including
/// the trailing newline every document ends with.
fn theirs_html(theirs: &str) -> &str {
    theirs
}

/// Every value of an `href` or `src` attribute in rendered HTML.
fn url_attributes(html: &str) -> impl Iterator<Item = &str> {
    ["href=\"", "src=\""]
        .into_iter()
        .flat_map(move |attribute| {
            html.match_indices(attribute).filter_map(move |(at, _)| {
                let value = &html[at + attribute.len()..];
                value.find('"').map(|end| &value[..end])
            })
        })
}

/// `html` without its `title` attributes.
fn without_titles(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find(" title=\"") {
        out.push_str(&rest[..at]);
        let value = &rest[at + " title=\"".len()..];
        match value.find('"') {
            Some(end) => rest = &value[end + 1..],
            None => {
                rest = &rest[at..];
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `html` with the whitespace a lazy continuation line can carry taken
/// out, outside code blocks: spaces and tabs at the start of a line or
/// right after a tag go, and other runs of them shrink to one space (a
/// code span turns the line ending before a lazy line into a space).
fn without_lazy_whitespace(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    loop {
        let (prose, code) = match rest.find("<pre>") {
            Some(at) => rest.split_at(at),
            None => (rest, ""),
        };
        let mut after_break = true;
        let mut in_run = false;
        for c in prose.chars() {
            if c == ' ' || c == '\t' {
                in_run = true;
                continue;
            }
            if in_run && !after_break {
                out.push(' ');
            }
            in_run = false;
            out.push(c);
            after_break = c == '\n' || c == '>';
        }
        if code.is_empty() {
            break;
        }
        let end = code
            .find("</pre>")
            .map_or(code.len(), |at| at + "</pre>".len());
        out.push_str(&code[..end]);
        rest = &code[end..];
    }
    out
}

/// `html` without the escaped whitespace at the ends of each URL.
fn without_url_edges(html: &str) -> String {
    const SPACES: [&str; 4] = ["%20", "%09", "%0B", "%0C"];
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = ["href=\"", "src=\""]
        .iter()
        .filter_map(|attribute| rest.find(attribute).map(|at| at + attribute.len()))
        .min()
    {
        let (before, value) = rest.split_at(at);
        out.push_str(before);
        let end = value.find('"').unwrap_or(value.len());
        let mut url = &value[..end];
        while let Some(inner) = SPACES
            .iter()
            .find_map(|space| url.strip_prefix(space).or_else(|| url.strip_suffix(space)))
        {
            url = inner;
        }
        out.push_str(url);
        rest = &value[end..];
    }
    out.push_str(rest);
    out
}

/// `input` with the text cmark 0.31.2 misreads written another way that
/// means the same, or nearly so, to both engines (decision 0096), `None`
/// when it holds none:
///
/// - Dashes before a comment's `-->`, question marks before an
///   instruction's `?>` and brackets before a CDATA section's `]]>`:
///   cmark steps past them two or three at a time and misses the closer.
/// - An escaped `&` that a reference's name follows: cmark decodes the
///   reference first, and the backslash with it.
fn respelled(input: &str) -> Option<String> {
    let mut out = input.to_owned();
    for (misread, instead) in [
        ("--->", "-x-->"),
        ("??>", "?x?>"),
        ("]]]>", "]x]]>"),
        ("\\&amp;", "&amp;amp;"),
    ] {
        // One pass can leave another: `---->` becomes `--x-->`, but
        // `----->` and the like overlap.
        while out.contains(misread) {
            out = out.replace(misread, instead);
        }
    }
    (out != input).then_some(out)
}

/// Whether a link reference definition of `input` stands in a list item.
fn defines_in_an_item(input: &str) -> bool {
    let document = zmark_core::parser::parse_document(input);
    let arena = &document.arena;
    arena.iter().any(|id| {
        let item = arena.span(id);
        matches!(arena.kind(id), zmark_core::node::Node::Item(_))
            && document
                .defs
                .iter()
                .any(|def| item.start <= def.span.start && def.span.end <= item.end)
    })
}

/// Whether `input` contains a `]` immediately followed by brackets that
/// hold only whitespace (at least one ASCII whitespace byte, allowing
/// `>` prefixes inside block quotes). cmark 0.31.2 trims those brackets
/// to empty and treats them as a collapsed reference `[]`, dropping them.
fn has_whitespace_bracket_pair(input: &str) -> bool {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == b']' && bytes[i + 1] == b'[' {
            let mut j = i + 2;
            let mut has_ws = false;
            while j < bytes.len() && (bytes[j].is_ascii_whitespace() || bytes[j] == b'>') {
                has_ws |= bytes[j].is_ascii_whitespace();
                j += 1;
            }
            if has_ws && bytes.get(j) == Some(&b']') {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// `html` with any literal whitespace-only `[...]` (including a `<br />\n`
/// from trailing spaces before a newline) stripped immediately after a
/// link (`</a>`) or image (` />`), matching what cmark 0.31.2 drops when
/// it misreads `[a][ ]` as collapsed `[a][]`.
fn without_collapsed_ws_brackets(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some((at, marker_len)) = ["</a>[", " />["]
        .iter()
        .filter_map(|marker| rest.find(marker).map(|at| (at, marker.len())))
        .min_by_key(|&(at, _)| at)
    {
        let bracket = at + marker_len - 1;
        out.push_str(&rest[..bracket]);
        let inside = &rest[bracket + 1..];
        if let Some(close) = inside.find(']') {
            let body = &inside[..close];
            let only_ws = !body.is_empty() && {
                let mut cur = body;
                loop {
                    if let Some(next) = cur.strip_prefix("<br />\n") {
                        cur = next;
                    } else if let Some(first) = cur.as_bytes().first()
                        && first.is_ascii_whitespace()
                    {
                        cur = &cur[1..];
                    } else {
                        break cur.is_empty();
                    }
                }
            };
            if only_ws {
                rest = &inside[close + 1..];
                continue;
            }
        }
        out.push('[');
        rest = inside;
    }
    out.push_str(rest);
    out
}

/// `html` without paragraph tags and the line endings around them, so a
/// loose list and a tight one with the same items read alike.
fn without_looseness(html: &str) -> String {
    html.replace("<p>", "")
        .replace("</p>", "")
        .replace('\n', "")
}

/// Whether `html` has a link's opening tag inside a link.
fn links_in_links(html: &str) -> bool {
    let mut depth = 0u32;
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        rest = &rest[at + 1..];
        if rest.starts_with("a href=") {
            depth += 1;
            if depth > 1 {
                return true;
            }
        } else if rest.starts_with("/a>") {
            depth = depth.saturating_sub(1);
        }
    }
    false
}

/// `html` without the tags that open and close its links.
fn without_link_tags(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let tag = &rest[at..];
        let end = if tag.starts_with("<a href=") || tag.starts_with("</a>") {
            tag.find('>').map_or(tag.len(), |end| end + 1)
        } else {
            out.push('<');
            1
        };
        rest = &tag[end..];
    }
    out + rest
}

/// Whether zMark's output for `input` is right where it differs from
/// the reference's in one of the known, explained ways:
///
/// - The source links to a dangerous URL. zMark's renderer writes an
///   empty destination (decision 0010) where `cmark --unsafe` writes
///   the URL, so the two are compared in their safe forms instead: the
///   `omit` raw HTML policy against cmark's safe mode, which apply the
///   same URL policy.
/// - A link reference definition's title has more text after it on its
///   line. That title is not part of the definition, as the
///   specification, commonmark.js and cmark after 0.31.2 agree; cmark
///   0.31.2 as released still resolves links with it. The outputs must
///   then differ in `title` attributes only, and zMark must have dropped
///   such a title.
/// - A lazy continuation line starts with spaces or tabs. It is
///   paragraph continuation text, so they are not content, as the
///   specification and commonmark.js agree; cmark 0.31.2 keeps them
///   (decision 0066). zMark's output must then be shorter, and the two
///   must agree once that whitespace is taken out of both.
/// - An angle-bracket link destination holds a backslash before a line
///   ending. The backslash escapes nothing there and a destination
///   holds no line ending, so the group is no link, as the
///   specification, commonmark.js and cmark after 0.31.2 agree; cmark
///   0.31.2 steps over the line ending and writes it into the link. Its
///   output then has a destination with an escaped backslash and line
///   ending that zMark's has not.
/// - A code span follows a run of backticks that has no closer. cmark
///   0.31.2 overwrites its memo of the furthest run of each length
///   while scanning for that span's closer, so later spans of the same
///   length stay literal; the specification and commonmark.js form
///   them (decision 0082). See [`code_span_memo`].
/// - An angle-bracket link destination has whitespace at an end, which
///   belongs to it by the specification and commonmark.js; cmark trims
///   it (decision 0096). The two must agree once it is taken out of
///   both.
/// - A comment, an instruction or a CDATA section ends in one more of
///   its closer's characters, or an escaped `&` stands before a
///   reference's name (decision 0096). The two must agree, or differ in
///   an explained way, once that text is [`respelled`].
/// - A list item holds a link reference definition. It is a block of
///   the item, so a blank line beside it makes the list loose, as the
///   specification and commonmark.js have it; cmark removes it before
///   it looks (decision 0071). The two must agree once the paragraph
///   tags that tell a loose list from a tight one are taken out of both.
/// - A bracket around a link becomes a link too. No link holds another
///   at any depth, as the specification and commonmark.js have it;
///   cmark 0.31.2 lets a `[` before a link open one again once another
///   `[` has stood after that link (decision 0096). Its output then has
///   a link in a link that zMark's has not, and what it reads apart
///   from link tags must be in zMark's, in order, among the brackets
///   and destinations zMark leaves as text.
/// - A shortcut reference link or image is followed by whitespace-only
///   brackets (`[a][ ]`, `[a][\t]`, `[a][\n]`, `![a][ ]`). By CommonMark
///   0.31.2, whitespace-only brackets are neither a link label nor the
///   literal `[]` of a collapsed reference link, so `[a]` resolves as a
///   shortcut reference and `[ ]` stays literal; cmark 0.31.2 trims the
///   label before checking emptiness and drops `[ ]`.
fn explained(input: &str, ours: &str, theirs: &str) -> bool {
    if let Some(respelled) = respelled(input) {
        let (ours, theirs) = (ours_html(&respelled), reference_html(&respelled));
        return ours == theirs || explained(&respelled, &ours, &theirs);
    }
    if has_whitespace_bracket_pair(input)
        && ours.len() > theirs.len()
        && without_collapsed_ws_brackets(ours) == theirs
    {
        return true;
    }
    if input.contains('<') && without_url_edges(ours) == without_url_edges(theirs) {
        return true;
    }
    if code_span_memo(input, theirs, false) {
        return true;
    }
    if input.contains("\\\n")
        && url_attributes(theirs).any(|url| url.contains("%5C%0A"))
        && !url_attributes(ours).any(|url| url.contains("%5C%0A"))
    {
        return true;
    }
    if url_attributes(theirs).any(zmark_core::basic_html::is_dangerous_url) {
        let mut options = zmark_core::extension::Options::new();
        options.raw_html(zmark_core::extension::RawHtml::Omit);
        let safe = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(input, &options),
            &options,
        );
        return safe == reference_safe_html(input);
    }
    if defines_in_an_item(input) && without_looseness(ours) == without_looseness(theirs) {
        return true;
    }
    if links_in_links(theirs) && !links_in_links(ours) {
        let (ours, theirs) = (without_link_tags(ours), without_link_tags(theirs));
        let mut left = ours.chars();
        return theirs.chars().all(|c| left.any(|ours| ours == c));
    }
    let lazy_whitespace = input.lines().any(|line| line.starts_with([' ', '\t']));
    if lazy_whitespace
        && ours.len() < theirs.len()
        && without_lazy_whitespace(ours) == without_lazy_whitespace(theirs)
    {
        return true;
    }
    let dropped_title = zmark_core::parser::parse_document(input)
        .defs
        .iter()
        .any(|def| !def.titled);
    dropped_title && without_titles(ours) == without_titles(theirs)
}

/// Whether `input` renders as `theirs` once zMark follows cmark
/// 0.31.2's backtick memo, so the code spans that bug leaves literal
/// are the whole difference. `omit` selects the raw HTML policy the
/// comparison uses.
fn code_span_memo(input: &str, theirs: &str, omit: bool) -> bool {
    let mut options = zmark_core::extension::Options::new();
    options.reference_code_span_memo(true);
    if omit {
        options.raw_html(zmark_core::extension::RawHtml::Omit);
    }
    let html = zmark_core::basic_html::render_with(
        &zmark_core::parser::parse_with(input, &options),
        &options,
    );
    html == theirs
}

#[test]
fn differential_against_reference() {
    if !reference_available() {
        return;
    }
    let mut rng = Rng(SEED);
    let mut failures = 0usize;
    let mut first_difference: Option<(String, String, String)> = None;
    for _case in 0..400 {
        let token_count = 8 + rng.below(40);
        let input = generate(&mut rng, token_count);
        let theirs = reference_html(&input);
        let ours = ours_html(&input);
        // The outputs now agree byte for byte, trailing newline
        // included, except where `explained` says why not.
        if ours != theirs_html(&theirs) && !explained(&input, &ours, &theirs) {
            failures += 1;
            if first_difference.is_none() {
                first_difference = Some((input, ours, theirs));
            }
        }
    }
    if let Some((input, ours, theirs)) = first_difference {
        panic!(
            "{failures} of 400 differential cases differ\ninput: {input:?}\nours:   {ours}\ntheirs: {theirs}"
        );
    }
}

/// The `omit` raw HTML policy against the reference's safe mode, on
/// the same generated inputs: raw HTML of every kind becomes the same
/// marker in both, and nothing else changes (decision 0054).
#[test]
fn omit_policy_against_reference_safe_mode() {
    if !reference_available() {
        return;
    }
    let mut options = zmark_core::extension::Options::new();
    options.raw_html(zmark_core::extension::RawHtml::Omit);
    let mut rng = Rng(SEED ^ 0x4f4d_4954); // "OMIT"
    let mut failures = 0usize;
    let mut first_difference: Option<(String, String, String)> = None;
    for _case in 0..400 {
        let token_count = 8 + rng.below(40);
        let input = generate(&mut rng, token_count);
        // The text cmark misreads goes the way `explained` takes it.
        let input = respelled(&input).unwrap_or(input);
        let theirs = reference_safe_html(&input);
        let ours = zmark_core::basic_html::render_with(
            &zmark_core::parser::parse_with(&input, &options),
            &options,
        );
        if ours != theirs
            && !code_span_memo(&input, &theirs, true)
            && !(has_whitespace_bracket_pair(&input)
                && ours.len() > theirs.len()
                && without_collapsed_ws_brackets(&ours) == theirs)
        {
            failures += 1;
            if first_difference.is_none() {
                first_difference = Some((input, ours, theirs));
            }
        }
    }
    if let Some((input, ours, theirs)) = first_difference {
        panic!(
            "{failures} of 400 omit cases differ\ninput: {input:?}\nours:   {ours}\ntheirs: {theirs}"
        );
    }
}

/// The fuzzer's minimized corpus, double-checked against the reference
/// implementation: every input the fuzzer found interesting must render
/// identically, not merely without crashing. Runs only where the
/// reference binary exists at the pinned version; skips when the corpus
/// has not been checked out.
#[test]
fn differential_over_fuzz_corpus() {
    if !reference_available() {
        return;
    }
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds");
    let Ok(corpus_dirs) = std::fs::read_dir(&dir) else {
        eprintln!("skipping: no fuzz seed corpus directory");
        return;
    };
    let mut files: Vec<PathBuf> = corpus_dirs
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.is_dir())
        .flat_map(|sub| std::fs::read_dir(sub).expect("read corpus subdirectory"))
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    if files.is_empty() {
        eprintln!("skipping: the fuzz corpus is empty");
        return;
    }
    let mut failures = 0usize;
    let mut checked = 0usize;
    let mut first_difference: Option<(PathBuf, String, String, String)> = None;
    for path in files {
        let bytes = std::fs::read(&path).expect("read corpus input");
        if bytes.len() > 256 * 1024 {
            continue;
        }
        let input = String::from_utf8_lossy(&bytes).into_owned();
        let theirs = reference_html(&input);
        let ours = ours_html(&input);
        checked += 1;
        if ours != theirs_html(&theirs) && !explained(&input, &ours, &theirs) {
            failures += 1;
            if std::env::var_os("ZMARK_DIFF_DUMP").is_some() {
                let name = format!("{:04}", failures);
                let dir = std::path::PathBuf::from(
                    std::env::var_os("ZMARK_DIFF_DUMP").expect("dump dir"),
                );
                std::fs::write(dir.join(format!("{name}.md")), &input).ok();
                std::fs::write(dir.join(format!("{name}.ours")), &ours).ok();
                std::fs::write(dir.join(format!("{name}.theirs")), &theirs).ok();
            }
            if first_difference.is_none() {
                first_difference = Some((path, input, ours, theirs));
            }
        }
    }
    assert!(checked > 0, "no corpus inputs were checked");
    if let Some((path, input, ours, theirs)) = first_difference {
        panic!(
            "{failures} of {checked} fuzz-corpus inputs differ\nfile: {}\ninput: {input:?}\nours:   {ours}\ntheirs: {theirs}",
            path.display()
        );
    }
}

/// A definition in a list item explains a loose list where cmark has a
/// tight one, and nothing else.
#[test]
fn a_definition_in_an_item_explains_looseness_alone() {
    let input = "- a\n- b\n\n  [r]: /u\n";
    let ours = ours_html(input);
    assert_eq!(
        ours,
        "<ul>\n<li>\n<p>a</p>\n</li>\n<li>\n<p>b</p>\n</li>\n</ul>\n"
    );
    let tight = "<ul>\n<li>a</li>\n<li>b</li>\n</ul>\n";
    assert!(explained(input, &ours, tight));
    assert!(!explained(input, &ours, &tight.replace('b', "c")));
    let bare = "- a\n- b\n\n[r]: /u\n";
    assert!(!explained(bare, &ours_html(bare), &ours));
}

/// A link in a link explains a bracket zMark leaves as text where
/// cmark 0.31.2 has an outer link, and nothing else.
#[test]
fn a_link_in_a_link_explains_the_outer_brackets_alone() {
    let input = "[[a](b)[x]](c)\n";
    let ours = ours_html(input);
    assert_eq!(ours, "<p>[<a href=\"b\">a</a>[x]](c)</p>\n");
    let nested = "<p><a href=\"c\"><a href=\"b\">a</a>[x]</a></p>\n";
    assert!(explained(input, &ours, nested));
    assert!(!explained(input, &ours, &nested.replace("[x]", "[y]")));
    assert!(!explained(
        input,
        &ours,
        "<p>[<a href=\"b\">b</a>[x]](c)</p>\n"
    ));
    if reference_available() {
        assert_eq!(reference_html(input), nested);
    }
}

#[test]
fn whitespace_brackets_after_shortcut_link_explain_cmark_collapse_alone() {
    for (input, cmark_out) in [
        ("[a]: /u\n\n[a][ ]\n", "<p><a href=\"/u\">a</a></p>\n"),
        ("[a]: /u\n\n[a][\t]\n", "<p><a href=\"/u\">a</a></p>\n"),
        ("[a]: /u\n\n[a][\n]\n", "<p><a href=\"/u\">a</a></p>\n"),
        (
            "[a]: /u\n\n![a][ ]\n",
            "<p><img src=\"/u\" alt=\"a\" /></p>\n",
        ),
        ("[a]: /u\n\n[a][  \n]\n", "<p><a href=\"/u\">a</a></p>\n"),
    ] {
        let ours = ours_html(input);
        assert_ne!(ours, cmark_out, "{input:?}");
        assert!(explained(input, &ours, cmark_out), "{input:?}");
        assert!(
            !explained(input, &ours, &cmark_out.replace("/u", "/v")),
            "unrelated difference must not be explained: {input:?}"
        );
    }
    let spaced = "[a]: /u\n\n[a] [ ]\n";
    assert!(!explained(
        spaced,
        &ours_html(spaced),
        "<p><a href=\"/u\">a</a></p>\n"
    ));
}
