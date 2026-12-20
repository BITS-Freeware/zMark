//! Two kinds of line take a short path past the container walk: a
//! line inside a fenced code block that sits in the document itself,
//! and a blank line when the document holds nothing open but a
//! paragraph. These inputs cover what those paths do themselves. For
//! fenced code: the closing fence and its rules, the fence's
//! indentation stripped from each line (tabs included), blank lines,
//! NUL bytes, line endings, and the end of the input; the same blocks
//! inside a list item take the walk. For blank lines: whitespace-only
//! lines, a paragraph of link reference definitions closed by one, a
//! setext underline after one, and blank lines in containers, which
//! take the walk.

use zmark_core::basic_html::render;
use zmark_core::parser::parse_document;

/// Each fenced code input with its HTML, as the walk renders it.
const FENCED: &[(&str, &str)] = &[
    (
        "  ```\n  a\n   b\n c\nd\n  ```\n",
        "<pre><code>a\n b\nc\nd\n</code></pre>\n",
    ),
    (
        "```\n\tx\n  \ty\n```\n",
        "<pre><code>\tx\n  \ty\n</code></pre>\n",
    ),
    (
        "  ```\n\tx\n \ty\n  \tz\n```\n",
        "<pre><code>  x\n  y\n\tz\n</code></pre>\n",
    ),
    ("```\na\0b\n```\n", "<pre><code>a\u{fffd}b\n</code></pre>\n"),
    (
        "~~~~\n~~~\n```\n~~~~~ \n",
        "<pre><code>~~~\n```\n</code></pre>\n",
    ),
    (
        "```\n\n  \n\t\n```\n",
        "<pre><code>\n  \n\t\n</code></pre>\n",
    ),
    ("```\nx\r\ny\r\n```\r\n", "<pre><code>x\ny\n</code></pre>\n"),
    ("```\nunclosed\n", "<pre><code>unclosed\n</code></pre>\n"),
    (
        "   ```\n    ```\n   ```\n",
        "<pre><code> ```\n</code></pre>\n",
    ),
    (
        "```\na\n```\nb\n",
        "<pre><code>a\n</code></pre>\n<p>b</p>\n",
    ),
    (
        "```rust\n- a\n> b\n# c\n```\n",
        "<pre><code class=\"language-rust\">- a\n&gt; b\n# c\n</code></pre>\n",
    ),
    ("``` \n```   \n", "<pre><code></code></pre>\n"),
    ("````\n```\n````\n", "<pre><code>```\n</code></pre>\n"),
    (
        "- ```\n  a\n```\n",
        "<ul>\n<li>\n<pre><code>a\n</code></pre>\n</li>\n</ul>\n<pre><code></code></pre>\n",
    ),
    ("```\na", "<pre><code>a\n</code></pre>\n"),
    (
        "\t```\n```\n",
        "<pre><code>```\n</code></pre>\n<pre><code></code></pre>\n",
    ),
    (
        "  ~~~ x\n   a\n  ~~~\n",
        "<pre><code class=\"language-x\"> a\n</code></pre>\n",
    ),
];

/// Each blank line input with its HTML, as the walk renders it.
const BLANK: &[(&str, &str)] = &[
    ("a\n\nb\n", "<p>a</p>\n<p>b</p>\n"),
    ("a\n \t \n\nb\n", "<p>a</p>\n<p>b</p>\n"),
    ("[x]: /u\n\n[x]\n", "<p><a href=\"/u\">x</a></p>\n"),
    (
        "[x]: /u\n  \n[y]: /v\n\t\n[x] [y]\n",
        "<p><a href=\"/u\">x</a> <a href=\"/v\">y</a></p>\n",
    ),
    ("\n\n\na\n", "<p>a</p>\n"),
    ("a\n\n", "<p>a</p>\n"),
    (
        "a\nb\n   \nc\n===\n\nd\n",
        "<p>a\nb</p>\n<h1>c</h1>\n<p>d</p>\n",
    ),
    (
        "- a\n\n- b\n\n\nc\n",
        "<ul>\n<li>\n<p>a</p>\n</li>\n<li>\n<p>b</p>\n</li>\n</ul>\n<p>c</p>\n",
    ),
    (
        "> a\n\n> b\n",
        "<blockquote>\n<p>a</p>\n</blockquote>\n<blockquote>\n<p>b</p>\n</blockquote>\n",
    ),
    (
        "    code\n\n    more\n\n\npara\n",
        "<pre><code>code\n\nmore\n</code></pre>\n<p>para</p>\n",
    ),
    ("a  \n\nb\\\n\nc\n", "<p>a</p>\n<p>b\\</p>\n<p>c</p>\n"),
    ("<div>\n\na\n", "<div>\n<p>a</p>\n"),
];

#[test]
fn fenced_code_lines_render_as_the_walk_renders_them() {
    for (source, html) in FENCED {
        assert_eq!(render(&parse_document(source)), *html, "{source:?}");
    }
}

#[test]
fn blank_lines_render_as_the_walk_renders_them() {
    for (source, html) in BLANK {
        assert_eq!(render(&parse_document(source)), *html, "{source:?}");
    }
}
