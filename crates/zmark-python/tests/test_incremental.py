"""Contract tests for the persistent B-tree `IncrementalDoc` Python binding.

Covers lazy open, eager & lazy UTF-8 byte and UTF-16 code-unit edits,
astral emoji surrogate pairs, exact `EagerEditReport` HTML splice
reconstruction, footnote footer patches, heading-slug & link-def cascades,
lazy viewport `render_block_range`, `problems`, `O(1)` `snapshot`/`restore`
with monotonic revisions, foreign snapshot rejection, and atomic rollback
on every `ZMarkError` (invalid bounds, UTF-8 boundary, UTF-16 surrogate
split, and input size limit).
"""

import unittest

import zmark


def apply_report(html: str, report: zmark.EagerEditReport) -> str:
    """Applies `footer_patch` (if any) then `patches` in reverse order."""
    buf = html.encode("utf-8")
    if report.footer_patch is not None:
        fp = report.footer_patch
        s, e = fp.old_html_range
        buf = buf[:s] + fp.new_html.encode("utf-8") + buf[e:]
    for sp in reversed(report.patches):
        s, e = sp.old_html_range
        buf = buf[:s] + sp.new_html.encode("utf-8") + buf[e:]
    return buf.decode("utf-8")


class IncrementalDocContract(unittest.TestCase):
    def _full_options(self) -> zmark.Options:
        opts = zmark.Options()
        opts.enable_builtin("gfm")
        opts.enable_builtin("footnotes")
        opts.enable_builtin("heading_identifiers")
        return opts

    def test_eager_byte_and_utf16_edits_match_oracle_and_splices(self):
        opts = self._full_options()
        src = (
            "# Intro\n\n"
            "Hi \U0001f600 [link][r] and note[^1].\n\n"
            "[r]: https://example.com/1\n\n"
            "[^1]: Footnote one.\n"
        )
        doc = zmark.IncrementalDoc(src, options=opts)
        self.assertEqual(doc.revision(), 0)
        running_html = doc.html()
        self.assertEqual(running_html, zmark.render_html(src, opts))

        snap0 = doc.snapshot()
        self.assertEqual(snap0.revision(), 0)
        self.assertIn("IncrementalSnapshot", repr(snap0))

        # UTF-16 edit replacing astral emoji (2 code units at offset 12..14).
        prefix_u16 = len("# Intro\n\nHi ".encode("utf-16-le")) // 2
        emoji_u16 = len("\U0001f600".encode("utf-16-le")) // 2
        self.assertEqual(emoji_u16, 2)
        rep1 = doc.apply_edit_utf16(prefix_u16, prefix_u16 + emoji_u16, "\U0001f680!")
        self.assertEqual(rep1.base_revision, 0)
        self.assertEqual(rep1.new_revision, 1)
        self.assertEqual(doc.revision(), 1)
        self.assertGreaterEqual(len(rep1.patches), 1)
        self.assertIn("HtmlSplice", repr(rep1.patches[0]))
        self.assertIn("EagerEditReport", repr(rep1))
        running_html = apply_report(running_html, rep1)
        src = src.replace("\U0001f600", "\U0001f680!")
        self.assertEqual(running_html, doc.html())
        self.assertEqual(running_html, zmark.render_html(src, opts))

        # Byte edit updating link def -> cascades to reference link in body.
        old_url = "https://example.com/1"
        new_url = "https://example.com/updated"
        b_start = len(src[: src.index(old_url)].encode("utf-8"))
        b_end = b_start + len(old_url.encode("utf-8"))
        rep2 = doc.apply_edit(b_start, b_end, new_url)
        self.assertEqual(rep2.base_revision, 1)
        self.assertEqual(rep2.new_revision, 2)
        self.assertEqual(rep2.apply_to(running_html), apply_report(running_html, rep2))
        running_html = rep2.apply_to(running_html)
        src = src.replace(old_url, new_url)
        self.assertEqual(running_html, doc.html())
        self.assertEqual(running_html, zmark.render_html(src, opts))
        self.assertIn(new_url, running_html)

        # Byte edit updating footnote body -> emits footer_patch.
        old_fn = "Footnote one."
        new_fn = "Footnote two."
        fn_start = len(src[: src.index(old_fn)].encode("utf-8"))
        fn_end = fn_start + len(old_fn.encode("utf-8"))
        rep3 = doc.apply_edit(fn_start, fn_end, new_fn)
        self.assertIsNotNone(rep3.footer_patch)
        self.assertEqual(rep3.apply_to(running_html), apply_report(running_html, rep3))
        running_html = rep3.apply_to(running_html)
        src = src.replace(old_fn, new_fn)
        self.assertEqual(running_html, doc.html())
        self.assertEqual(running_html, zmark.render_html(src, opts))

        # Restore snap0 advances revision monotonically and restores exact HTML.
        doc.restore(snap0)
        self.assertEqual(doc.revision(), 4)
        self.assertIn("\U0001f600", doc.html())
        self.assertIn("Footnote one.", doc.html())

    def test_report_apply_to_non_ascii_and_invalid_html(self):
        opts = self._full_options()
        # Span past page 0 with non-ASCII paragraphs so the edited page starts
        # at a strictly positive UTF-8 byte offset larger than its Python str
        # character index.
        src = (
            'Café \U0001f389 日本語 <a href="x">ok</a>\n\n' * 36
            + "Second paragraph[^1].\n\n"
            + "[^1]: Footnote café \U0001f389.\n"
        )
        doc = zmark.IncrementalDoc(src, options=opts)
        running = doc.html()

        # Body edit after multi-byte UTF-8, astral emoji, CJK, and raw HTML.
        old_body = "Second"
        new_body = "Updated [t](https://example.com)"
        b_start = len(src[: src.index(old_body)].encode("utf-8"))
        b_end = b_start + len(old_body.encode("utf-8"))
        rep1 = doc.apply_edit(b_start, b_end, new_body)
        # UTF-8 byte offsets exceed Python str char offsets because of café/🎉/日本語.
        s0, _ = rep1.patches[0].old_html_range
        self.assertGreater(s0, 0)
        char_prefix_len = len(running.encode("utf-8")[:s0].decode("utf-8"))
        self.assertGreater(s0, char_prefix_len)

        # Invalid/mismatched HTML inputs raise ZMarkError cleanly.
        with self.assertRaises(zmark.ZMarkError):
            rep1.apply_to("short")
        # Construct HTML of sufficient byte length where splice start lands inside a multi-byte char.
        bad_boundary = ("a" * (s0 - 1)) + "\U0001f389" + ("b" * len(running.encode("utf-8")))
        with self.assertRaises(zmark.ZMarkError):
            rep1.apply_to(bad_boundary)

        running = rep1.apply_to(running)
        src = src.replace(old_body, new_body)
        self.assertEqual(running, doc.html())
        self.assertEqual(running, zmark.render_html(src, opts))

        # Footnote edit updates footer_patch cleanly via apply_to.
        old_fn = "Footnote café \U0001f389."
        new_fn = "Footnote 日本語 \U0001f680."
        fn_start = len(src[: src.index(old_fn)].encode("utf-8"))
        fn_end = fn_start + len(old_fn.encode("utf-8"))
        rep2 = doc.apply_edit(fn_start, fn_end, new_fn)
        self.assertIsNotNone(rep2.footer_patch)
        with self.assertRaises(zmark.ZMarkError):
            rep2.apply_to("too short")
        running = rep2.apply_to(running)
        src = src.replace(old_fn, new_fn)
        self.assertEqual(running, doc.html())
        self.assertEqual(running, zmark.render_html(src, opts))

    def test_lazy_edits_viewport_and_problems(self):
        opts = self._full_options()
        src = "# One\n\nPara A\n\n# One\n\nPara B\n"
        doc = zmark.IncrementalDoc(src, options=opts)
        lazy = doc.apply_edit_lazy(0, 5, "# First [broken][missing]")
        self.assertEqual(lazy.base_revision, 0)
        self.assertEqual(lazy.new_revision, 1)
        self.assertGreaterEqual(len(lazy.dirty_block_ranges), 1)
        self.assertIn("LazyInvalidation", repr(lazy))

        vp = doc.render_block_range(0, 1)
        self.assertIn("First", vp)
        probs = doc.problems()
        self.assertEqual(len(probs), 1)
        self.assertIn("missing", probs[0].message)

        lazy2 = doc.apply_edit_utf16_lazy(0, 25, "# One")
        self.assertEqual(lazy2.new_revision, 2)
        self.assertEqual(doc.problems(), [])
        self.assertEqual(doc.html(), zmark.render_html(src, opts))

    def test_atomic_rollback_and_foreign_snapshot_rejection(self):
        opts = zmark.Options()
        opts.set_max_input_bytes(20)
        src = "a\U0001f600b\n"  # bytes: a(1) + emoji(4) + b(1) + \n(1) = 7; utf16: 1+2+1+1 = 5
        doc = zmark.IncrementalDoc(src, options=opts)
        expected_html = doc.html()

        # Inverted / out-of-bounds byte range.
        with self.assertRaises(zmark.ZMarkError):
            doc.apply_edit(5, 2, "x")
        with self.assertRaises(zmark.ZMarkError):
            doc.apply_edit(0, 99, "x")
        # Non-UTF-8 char boundary inside emoji (byte 2).
        with self.assertRaises(zmark.ZMarkError):
            doc.apply_edit(2, 3, "x")
        # UTF-16 surrogate split inside emoji (code unit 2).
        with self.assertRaises(zmark.ZMarkError):
            doc.apply_edit_utf16(2, 3, "x")
        # Input too large.
        with self.assertRaises(zmark.ZMarkError):
            doc.apply_edit(0, 0, "x" * 30)
        # Negative index rejected by Python/PyO3 conversion.
        with self.assertRaises(OverflowError):
            doc.apply_edit(-1, 0, "x")

        self.assertEqual(doc.revision(), 0)
        self.assertEqual(doc.html(), expected_html)

        # Foreign snapshot rejected without mutating doc.
        other = zmark.IncrementalDoc("other\n", options=opts)
        foreign = other.snapshot()
        with self.assertRaises(zmark.ZMarkError):
            doc.restore(foreign)
        self.assertEqual(doc.revision(), 0)
        self.assertEqual(doc.html(), expected_html)

    def test_highlighter_and_host_extension_errors_and_isolation(self):
        # 1. Throwing highlighter drains into problems() and stays isolated per doc.
        hl_opts = zmark.Options()

        def highlight(code, lang):
            if lang == "boom":
                raise ValueError("py-hl-boom")
            if lang == "py":
                return f"<b>{code}</b>"
            return None

        hl_opts.set_highlighter(highlight)
        bad_src = "```boom\nx\n```\n"
        bad_doc = zmark.IncrementalDoc(bad_src, options=hl_opts)
        self.assertEqual(bad_doc.problems(), [])
        self.assertEqual(
            bad_doc.html(),
            '<pre><code class="language-boom">x\n</code></pre>\n',
        )
        probs = bad_doc.problems()
        self.assertEqual(len(probs), 1)
        self.assertIn("highlighter", probs[0].message)
        self.assertIn("py-hl-boom", probs[0].message)
        snap_bad = bad_doc.snapshot()

        # Sibling IncrementalDoc sharing the same Options stays clean.
        clean_doc = zmark.IncrementalDoc("```py\ny\n```\n", options=hl_opts)
        self.assertEqual(
            clean_doc.html(),
            '<pre><code class="language-py"><b>y\n</b></code></pre>\n',
        )
        self.assertEqual(clean_doc.problems(), [])

        # Eager edit clears error; restore brings it back.
        bad_doc.apply_edit(0, len(bad_src.encode("utf-8")), "plain\n")
        self.assertEqual(bad_doc.problems(), [])
        bad_doc.restore(snap_bad)
        self.assertEqual(len(bad_doc.problems()), 1)

        # 2. Failing HostExtension drains into problems() and stays isolated per doc.
        def post_process(text):
            if "fail" in text:
                raise RuntimeError("py-ext-boom")
            return None

        ext_opts = zmark.Options()
        ext_opts.enable_host(zmark.HostExtension("py-fail", post_process=post_process))
        ext_bad = zmark.IncrementalDoc("ok\n\nfail\n", options=ext_opts)
        ext_probs = ext_bad.problems()
        self.assertEqual(len(ext_probs), 1)
        self.assertIn("extension 'py-fail'", ext_probs[0].message)
        self.assertIn("py-ext-boom", ext_probs[0].message)

        ext_clean = zmark.IncrementalDoc("ok\n\nfine\n", options=ext_opts)
        self.assertEqual(ext_clean.html(), "<p>ok</p>\n<p>fine</p>\n")
        self.assertEqual(ext_clean.problems(), [])

    def test_callback_reentry_raises_runtime_error_without_deadlock(self):
        # Run inside a bounded subprocess so any future blocking-lock
        # regression fails fast instead of hanging the test runner.
        import subprocess
        import sys

        script = """
import zmark

holder = {}
reentry_errors = []

def reentrant_highlighter(code, lang):
    doc = holder["doc"]
    for fn in (doc.revision, doc.html):
        try:
            fn()
        except RuntimeError as exc:
            reentry_errors.append(str(exc))
    return f"<i>{code}</i>"

opts = zmark.Options()
opts.set_highlighter(reentrant_highlighter)
doc = zmark.IncrementalDoc("```py\\nx\\n```\\n", options=opts)
holder["doc"] = doc

html = doc.html()
assert html == '<pre><code class="language-py"><i>x\\n</i></code></pre>\\n', html
assert len(reentry_errors) == 2, reentry_errors
assert all("reentrant" in msg for msg in reentry_errors), reentry_errors
assert doc.revision() == 0
doc.apply_edit(0, 0, "hi\\n\\n")
assert doc.revision() == 1
"""
        proc = subprocess.run(
            [sys.executable, "-c", script],
            capture_output=True,
            text=True,
            timeout=10,
        )
        self.assertEqual(
            proc.returncode,
            0,
            f"reentry check failed (rc={proc.returncode}): {proc.stdout}\n{proc.stderr}",
        )


if __name__ == "__main__":
    unittest.main()
