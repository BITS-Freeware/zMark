//! Lines inside a fenced code block that sits in the document itself
//! take a short path past the container walk. These inputs cover what
//! that path does itself: the closing fence and its rules, the fence's
//! indentation stripped from each line (tabs included), blank lines,
//! NUL bytes, line endings, and the end of the input. The same blocks
//! inside a list item take the walk.

use zmark_core::basic_html::render;
use zmark_core::parser::parse_document;

/// Each input with its HTML, as the walk renders it.
const CASES: &[(&str, &str)] = &[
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

#[test]
fn fenced_code_lines_render_as_the_walk_renders_them() {
    for (source, html) in CASES {
        assert_eq!(render(&parse_document(source)), *html, "{source:?}");
    }
}
