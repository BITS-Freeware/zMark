//! Which brackets become links and images, against the specification's
//! own procedure. "Look for link or image" is written here a second
//! time, in the plainest way: a stack of openers, each active or not,
//! and a link that sets every `[` before it inactive. Every short text
//! over a small alphabet goes through both. The engine keeps a count
//! where the procedure keeps a flag on each opener, and the reference
//! implementation's shortcut for that flag let a link hold a link
//! (decision 0096).

use zmark_core::basic_html::render;
use zmark_core::parser::parse_document;

/// What the procedure makes of a text.
enum Inline {
    Text(String),
    Link(&'static str, Vec<Inline>),
    Image(&'static str, Vec<Inline>),
}

/// An opener on the stack.
struct Opener {
    image: bool,
    active: bool,
    /// Where its literal text stands in the output.
    at: usize,
    /// Where its content starts in the source.
    content: usize,
}

/// The destination of the definition a label names. The documents
/// define `a` and `aa`.
fn defined(label: &str) -> Option<&'static str> {
    match label {
        "a" => Some("/a"),
        "aa" => Some("/aa"),
        _ => None,
    }
}

/// The specification's procedure, for texts of `[`, `]`, `!`, `(u)` and
/// `a`: nothing is escaped, and nothing else is special.
fn look_for_links(source: &str) -> Vec<Inline> {
    let bytes = source.as_bytes();
    let mut out: Vec<Inline> = Vec::new();
    let mut stack: Vec<Opener> = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'[' => {
                stack.push(Opener {
                    image: false,
                    active: true,
                    at: out.len(),
                    content: at + 1,
                });
                out.push(Inline::Text("[".into()));
                at += 1;
            }
            b'!' if bytes.get(at + 1) == Some(&b'[') => {
                stack.push(Opener {
                    image: true,
                    active: true,
                    at: out.len(),
                    content: at + 2,
                });
                out.push(Inline::Text("![".into()));
                at += 2;
            }
            b']' => {
                at += 1;
                let Some(opener) = stack.pop() else {
                    out.push(Inline::Text("]".into()));
                    continue;
                };
                if !opener.active {
                    out.push(Inline::Text("]".into()));
                    continue;
                }
                let text = &source[opener.content..at - 1];
                let rest = &source[at..];
                // An inline link, then a full reference, then a
                // collapsed or shortcut one, whose label is the text
                // and so holds no bracket.
                let found = if rest.starts_with("(u)") {
                    Some(("u", 3))
                } else {
                    let label = rest
                        .strip_prefix('[')
                        .and_then(|after| after.find(']').map(|end| &after[..end]))
                        .filter(|label| !label.contains('['));
                    match label {
                        Some(label) if !label.is_empty() => {
                            defined(label).map(|to| (to, label.len() + 2))
                        }
                        _ if text.contains('[') => None,
                        Some(_) => defined(text).map(|to| (to, 2)),
                        None => defined(text).map(|to| (to, 0)),
                    }
                };
                let Some((to, taken)) = found else {
                    out.push(Inline::Text("]".into()));
                    continue;
                };
                at += taken;
                let children = out.split_off(opener.at + 1);
                out.pop();
                if opener.image {
                    out.push(Inline::Image(to, children));
                } else {
                    out.push(Inline::Link(to, children));
                    for before in &mut stack {
                        if !before.image {
                            before.active = false;
                        }
                    }
                }
            }
            byte => {
                out.push(Inline::Text(char::from(byte).to_string()));
                at += 1;
            }
        }
    }
    out
}

/// The text of inlines with their markup taken away, as an image's
/// description has it.
fn plain(inlines: &[Inline], out: &mut String) {
    for inline in inlines {
        match inline {
            Inline::Text(text) => out.push_str(text),
            Inline::Link(_, children) | Inline::Image(_, children) => plain(children, out),
        }
    }
}

fn html(inlines: &[Inline], out: &mut String) {
    for inline in inlines {
        match inline {
            Inline::Text(text) => out.push_str(text),
            Inline::Link(to, children) => {
                out.push_str(&format!("<a href=\"{to}\">"));
                html(children, out);
                out.push_str("</a>");
            }
            Inline::Image(to, children) => {
                let mut alt = String::new();
                plain(children, &mut alt);
                out.push_str(&format!("<img src=\"{to}\" alt=\"{alt}\" />"));
            }
        }
    }
}

/// Whether any link of `inlines` holds a link, at any depth; `inside`
/// says whether these inlines stand in one.
fn link_in_link(inlines: &[Inline], inside: bool) -> bool {
    inlines.iter().any(|inline| match inline {
        Inline::Text(_) => false,
        Inline::Link(_, children) => inside || link_in_link(children, true),
        Inline::Image(_, children) => link_in_link(children, inside),
    })
}

/// Every text of up to `longest` of the pieces, each given to `check`.
fn every_text(pieces: &[&str], longest: usize, check: &mut impl FnMut(&str)) {
    fn extend(pieces: &[&str], left: usize, text: &mut String, check: &mut impl FnMut(&str)) {
        if !text.is_empty() {
            check(text);
        }
        if left == 0 {
            return;
        }
        for piece in pieces {
            text.push_str(piece);
            extend(pieces, left - 1, text, check);
            text.truncate(text.len() - piece.len());
        }
    }
    extend(pieces, longest, &mut String::new(), check);
}

#[test]
fn brackets_pair_as_the_procedure_says() {
    let mut texts = 0u32;
    let mut links = 0u32;
    every_text(&["[", "]", "!", "(u)", "a"], 8, &mut |text| {
        let inlines = look_for_links(text);
        assert!(
            !link_in_link(&inlines, false),
            "the procedure itself put a link in a link for {text:?}"
        );
        let mut expected = String::from("<p>");
        html(&inlines, &mut expected);
        expected.push_str("</p>\n");
        let source = format!("{text}\n\n[a]: /a\n[aa]: /aa\n");
        let ours = render(&parse_document(&source));
        assert_eq!(ours, expected, "{text:?}");
        texts += 1;
        links += u32::from(expected.contains("<a "));
    });
    // The alphabet reaches what it is meant to.
    assert!(
        texts > 480_000 && links > 50_000,
        "{texts} texts, {links} with a link"
    );
}

/// The texts that showed the fault, and their kin: after a link, a
/// bracket that matches nothing stands between the link and the `]`
/// of the bracket around both.
#[test]
fn a_link_stays_out_of_a_link_after_a_bracket() {
    for (text, expected) in [
        ("[[a](u)[x]](u)", "<p>[<a href=\"u\">a</a>[x]](u)</p>\n"),
        (
            "[[a](u)[x]][a]",
            "<p>[<a href=\"u\">a</a>[x]]<a href=\"/a\">a</a></p>\n",
        ),
        (
            "[![[a](u)[x]](u)](u)",
            "<p>[<img src=\"u\" alt=\"a[x]\" />](u)</p>\n",
        ),
        ("![[a](u)[x]](u)", "<p><img src=\"u\" alt=\"a[x]\" /></p>\n"),
        ("[[a](u)![x]](u)", "<p>[<a href=\"u\">a</a>![x]](u)</p>\n"),
    ] {
        let source = format!("{text}\n\n[a]: /a\n");
        assert_eq!(render(&parse_document(&source)), expected, "{text:?}");
    }
}
