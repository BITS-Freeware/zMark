"""Every output format and a Python highlighter (decision 0060): the
JSON tree, mdast and the CommonMark writer through a document and in
one call, and a code highlighter callback. The cross-binding suite
compares the outputs byte for byte with the core. Runs against the
installed wheel.
"""

import json
import unittest

import zmark

SOURCE = "# Hi\n\n*a*  b\n"


class Formats(unittest.TestCase):
    def test_commonmark_writes_normalized_markdown(self):
        self.assertEqual(zmark.Document(SOURCE).commonmark(), "# Hi\n\n*a*  b\n")

    def test_json_is_the_tree_format(self):
        tree = zmark.Document(SOURCE).json()
        self.assertNotIn("\n", tree)
        self.assertEqual(json.loads(tree)["format"], "zmark/tree@1")
        self.assertIn("\n  ", zmark.Document(SOURCE).json(pretty=True))

    def test_mdast_is_the_unist_root(self):
        mdast = zmark.Document(SOURCE).mdast()
        self.assertEqual(json.loads(mdast)["type"], "root")
        self.assertIn("\n  ", zmark.Document(SOURCE).mdast(True))

    def test_render_matches_the_document(self):
        document = zmark.Document(SOURCE)
        self.assertEqual(zmark.render(SOURCE, "html"), document.html())
        self.assertEqual(zmark.render(SOURCE, "json", pretty=True), document.json(True))
        self.assertEqual(zmark.render(SOURCE, "mdast"), document.mdast())
        self.assertEqual(zmark.render(SOURCE, "commonmark"), document.commonmark())

    def test_render_takes_options(self):
        options = zmark.Options()
        options.enable_builtin("gfm")
        self.assertEqual(zmark.render("~~x~~\n", "html", options), "<p><del>x</del></p>\n")
        self.assertEqual(zmark.render("~~x~~\n", "commonmark", options), "~~x~~\n")

    def test_an_unknown_format_is_refused(self):
        with self.assertRaises(zmark.ZMarkError) as raised:
            zmark.render(SOURCE, "pdf")
        self.assertIn("unknown format", str(raised.exception))

    def test_an_updated_document_renders_like_a_fresh_parse(self):
        edited = "# Hi\n\n*a*  c\n"
        updated = zmark.Document(SOURCE).update(edited)
        fresh = zmark.Document(edited)
        self.assertEqual(updated.json(), fresh.json())
        self.assertEqual(updated.mdast(), fresh.mdast())
        self.assertEqual(updated.commonmark(), fresh.commonmark())


class Highlighter(unittest.TestCase):
    def test_fenced_code_goes_through_the_callback(self):
        calls = []

        def highlight(code, language):
            calls.append(language)
            if language != "py":
                return None
            return "<b>" + code.rstrip() + "</b>"

        options = zmark.Options()
        options.set_highlighter(highlight)
        html = zmark.render_html("```py\nx = 1\n```\n\n```text\n<x>\n```\n\n    plain\n", options)
        self.assertEqual(
            html,
            '<pre><code class="language-py"><b>x = 1</b></code></pre>\n'
            '<pre><code class="language-text">&lt;x&gt;\n</code></pre>\n'
            "<pre><code>plain\n</code></pre>\n",
        )
        self.assertEqual(calls, ["py", "text"])

    def test_a_raising_highlighter_renders_plain_code_and_reports_it(self):
        def highlight(code, language):
            raise ValueError("highlighter exploded")

        options = zmark.Options()
        options.set_highlighter(highlight)
        document = zmark.Document("```py\nx\n```\n", options)
        self.assertEqual(document.html(), '<pre><code class="language-py">x\n</code></pre>\n')
        messages = [problem.message for problem in document.problems()]
        self.assertEqual(len(messages), 1)
        self.assertIn("highlighter", messages[0])
        self.assertIn("exploded", messages[0])

    def test_a_non_string_answer_is_reported(self):
        options = zmark.Options()
        options.set_highlighter(lambda code, language: 42)
        document = zmark.Document("```py\nx\n```\n", options)
        document.html()
        self.assertTrue(
            any("must return a str" in problem.message for problem in document.problems())
        )

    def test_a_block_over_the_budget_is_plain_and_never_offered(self):
        calls = []

        def highlight(code, language):
            calls.append(code)
            return "<b>" + code.rstrip() + "</b>"

        options = zmark.Options()
        self.assertIsNone(options.max_highlight_bytes)
        options.set_highlighter(highlight)
        # "abc\n" is 4 bytes; "é" is two bytes of UTF-8, so "éé\n" is 5.
        options.set_max_highlight_bytes(4)
        self.assertEqual(options.max_highlight_bytes, 4)
        html = zmark.render_html("```py\nabc\n```\n\n```py\néé\n```\n", options)
        self.assertEqual(
            html,
            '<pre><code class="language-py"><b>abc</b></code></pre>\n'
            '<pre><code class="language-py">éé\n</code></pre>\n',
        )
        self.assertEqual(calls, ["abc\n"])

    def test_the_last_highlighter_wins(self):
        options = zmark.Options()
        options.enable_highlighting()
        options.set_highlighter(lambda code, language: "mine")
        self.assertEqual(
            zmark.render_html("```py\nx\n```\n", options),
            '<pre><code class="language-py">mine</code></pre>\n',
        )


if __name__ == "__main__":
    unittest.main()
