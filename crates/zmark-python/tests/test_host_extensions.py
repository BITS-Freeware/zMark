"""The host-extension surface's contract, mirroring the Rust battery in
`zmark-ffi/tests/host_extension.rs`: Python callbacks run through a
real parse and render exactly as the Rust closures do, every failure
path declines instead of raising through the engine, and the declared
data is validated when the extension is enabled, as a manifest would
be. It runs against the wheel the gate builds and installs, so it
tests exactly what a pip user gets.
"""

import unittest

import zmark


class FencedBlock(unittest.TestCase):
    def test_starts_continues_and_renders(self):
        def block_start(line, indented, column, container):
            if line.strip("::: \t") == "note":
                return {
                    "consume": "whole_line",
                    "kind": "note",
                    "attrs": {"class": "tip"},
                }
            return None

        def block_continue(line, indented, column, blank):
            if line.strip() == ":::":
                return {"consume": "close_line"}
            return {"consume": "rest"}

        def render(kind, attrs, children):
            self.assertEqual(kind, "note")
            self.assertEqual(attrs, {"class": "tip"})
            return f'<aside class="tip">{children}</aside>\n'

        ext = zmark.HostExtension(
            "notes",
            {"note": {"container": True, "attrs": ["class"]}},
            block_start=block_start,
            block_continue=block_continue,
            render=render,
        )
        options = zmark.Options()
        options.enable_host(ext)
        html = zmark.render_html(":::note\nhello *world*\n:::\n", options)
        self.assertEqual(
            html,
            '<aside class="tip"><p>hello <em>world</em></p>\n</aside>\n',
            "the render hook owns the block's output with its children inside",
        )


class BlockClose(unittest.TestCase):
    def test_close_html_replaces_the_children(self):
        def block_start(line, indented, column, container):
            if line.startswith("%%%"):
                return {"consume": "whole_line", "kind": "sign"}
            return None

        def block_continue(line, indented, column, blank):
            if line.startswith("%%%"):
                return None
            return {"consume": "rest"}

        ext = zmark.HostExtension(
            "signs",
            {"sign": {"container": True}},
            block_start=block_start,
            block_continue=block_continue,
            block_close=lambda: '<hr class="sign">\n',
        )
        options = zmark.Options()
        options.enable_host(ext)
        html = zmark.render_html("%%%\nhidden\n%%%\n", options)
        self.assertEqual(
            html,
            '<hr class="sign">\n',
            "the close hook's HTML is the whole output; the children render nowhere",
        )


class Claim(unittest.TestCase):
    def test_marks_the_container_and_the_override_renders(self):
        def block_start(line, indented, column, container):
            if line.startswith("TODO: "):
                return {
                    "consume": ("claim", 6),
                    "kind": "",
                    "attrs": {"data-todo": True},
                }
            return None

        def render_override(kind, attrs, children):
            self.assertEqual(attrs, {"data-todo": True})
            return f'<div class="todo">{"".join(children)}</div>'

        ext = zmark.HostExtension(
            "todos", block_start=block_start, render_override=render_override
        )
        options = zmark.Options()
        options.enable_host(ext)
        html = zmark.render_html("- TODO: buy milk\n", options)
        self.assertEqual(
            html,
            '<ul>\n<div class="todo">buy milk</div></ul>\n',
            "the claimed item renders only through the override; a tight "
            "list's paragraphs render bare",
        )

    def test_claim_utf8_bytes_omitting_kind(self):
        def block_start(line, indented, column, container):
            if line.startswith("✓ "):
                return {
                    "consume": ("claim", 4),
                    "attrs": {"data-checked": True},
                }
            return None

        def render_override(kind, attrs, children):
            if kind != "item" or attrs.get("data-checked") is not True:
                return None
            return f'<li class="checked">{"".join(children)}</li>\n'

        ext = zmark.HostExtension(
            "check-claim", block_start=block_start, render_override=render_override
        )
        options = zmark.Options()
        options.enable_host(ext)
        html = zmark.render_html("- ✓ rest\n", options)
        self.assertEqual(
            html,
            '<ul>\n<li class="checked">rest</li>\n</ul>\n',
            "claim(4) consumes the 3-byte checkmark plus space without requiring kind",
        )


class InlineTrigger(unittest.TestCase):
    def test_tags_a_run_and_renders(self):
        ext = zmark.HostExtension(
            "marks",
            {"mark": []},
            ["="],
            inline_trigger=lambda text, column: "mark",
            render=lambda kind, attrs, children: (
                f"<mark>{children}</mark>" if kind == "mark" else None
            ),
        )
        options = zmark.Options()
        options.enable_host(ext)
        html = zmark.render_html("a ==bold== b\n", options)
        self.assertEqual(
            html,
            "<p>a <mark>bold</mark> b</p>\n",
            "the paired runs wrapped their content through the hook",
        )
        html = zmark.render_html("a ==x b\n", options)
        self.assertEqual(html, "<p>a ==x b</p>\n", "an unclosed run stays literal text")


class InlineBracket(unittest.TestCase):
    def test_claims_an_unmatched_group(self):
        def inline_bracket(text):
            if text == "note":
                return {"kind": "note-ref", "end": 4294967295}
            return None

        ext = zmark.HostExtension(
            "refs",
            {"note-ref": []},
            inline_bracket=inline_bracket,
            render=lambda kind, attrs, children: (
                f'<a class="note-ref">{children}</a>' if kind == "note-ref" else None
            ),
        )
        options = zmark.Options()
        options.enable_host(ext)
        html = zmark.render_html("see [note] here\n", options)
        self.assertEqual(
            html,
            '<p>see <a class="note-ref">note</a> here</p>\n',
            "the unmatched bracket group rendered through the claim",
        )


class PostProcess(unittest.TestCase):
    def test_rewrites_text_only(self):
        ext = zmark.HostExtension(
            "zones", post_process=lambda text: text.replace("GMT", "UTC")
        )
        options = zmark.Options()
        options.enable_host(ext)
        html = zmark.render_html("Time GMT, see `GMT` code\n\n    GMT in code\n", options)
        self.assertEqual(
            html,
            "<p>Time UTC, see <code>GMT</code> code</p>\n"
            "<pre><code>GMT in code\n</code></pre>\n",
            "text nodes are offered; code is not",
        )


class FailureLatch(unittest.TestCase):
    def test_raises_and_surfaces_once(self):
        def post_process(text):
            raise RuntimeError("host callback exploded")

        ext = zmark.HostExtension("boom", post_process=post_process)
        options = zmark.Options()
        options.enable_host(ext)
        document = zmark.Document("hello GMT\n", options)
        html = document.html()
        self.assertEqual(html, "<p>hello GMT</p>\n", "the failed hook declined")
        problems = document.problems()
        self.assertEqual(len(problems), 1, "the latched message surfaces")
        self.assertEqual(
            problems[0].message,
            "extension 'boom': RuntimeError: host callback exploded",
            "a raised exception's type name prefixes its message",
        )
        self.assertEqual(problems[0].start, 0, "host errors carry no span")
        self.assertEqual(len(document.problems()), 1, "problems is a view")


class Validation(unittest.TestCase):
    def test_bad_name_is_rejected_when_enabled(self):
        options = zmark.Options()
        with self.assertRaises(zmark.ZMarkError) as caught:
            options.enable_host(zmark.HostExtension("Bad Name"))
        self.assertIn("host extension:", str(caught.exception))

    def test_builtin_name_is_rejected_when_enabled(self):
        options = zmark.Options()
        with self.assertRaises(zmark.ZMarkError) as caught:
            options.enable_host(zmark.HostExtension("tables"))
        self.assertIn("reserved for a built-in", str(caught.exception))

    def test_bad_kind_is_rejected_when_enabled(self):
        options = zmark.Options()
        with self.assertRaises(zmark.ZMarkError) as caught:
            options.enable_host(zmark.HostExtension("ok", {"Nope": []}))
        self.assertIn('host extension kind "Nope"', str(caught.exception))

    def test_bad_attr_is_rejected_when_enabled(self):
        options = zmark.Options()
        with self.assertRaises(zmark.ZMarkError) as caught:
            options.enable_host(zmark.HostExtension("ok", {"fine": ["bad name"]}))
        self.assertIn('attribute "bad name"', str(caught.exception))

    def test_too_many_triggers_is_rejected_when_enabled(self):
        options = zmark.Options()
        with self.assertRaises(zmark.ZMarkError) as caught:
            options.enable_host(zmark.HostExtension("ok", triggers=["a"] * 33))
        self.assertIn("host extension triggers:", str(caught.exception))

    def test_multibyte_trigger_is_rejected_at_construction(self):
        with self.assertRaises(zmark.ZMarkError) as caught:
            zmark.HostExtension("ok", triggers=["ab"])
        self.assertIn("must be one byte", str(caught.exception))

    def test_non_callable_callback_is_rejected_at_construction(self):
        with self.assertRaises(zmark.ZMarkError) as caught:
            zmark.HostExtension("ok", post_process=42)
        self.assertIn("is not callable", str(caught.exception))

    def test_bad_kind_shape_is_rejected_at_construction(self):
        with self.assertRaises(zmark.ZMarkError) as caught:
            zmark.HostExtension("ok", {"note": 3})
        self.assertIn("must be a list of attribute names or a mapping", str(caught.exception))


class Duplicates(unittest.TestCase):
    def test_a_second_registration_with_the_same_name_is_rejected(self):
        options = zmark.Options()
        options.enable_host(zmark.HostExtension("dup"))
        with self.assertRaises(zmark.ZMarkError) as caught:
            options.enable_host(zmark.HostExtension("dup"))
        self.assertIn('"dup" is already registered', str(caught.exception))


class GenericHooks(unittest.TestCase):
    """The generic hooks (decision 0061): a trigger claims a whole span
    as one node, render_kind renders core and extension kinds or
    declines, the begin and suffix hooks bracket every render, and an
    extension claims a front matter delimiter."""

    def site(self):
        collected = []

        def inline_trigger(line, pos):
            rest = line[pos:]
            if not rest.startswith("{{") or "}}" not in rest:
                return None
            end = rest.index("}}")
            return {"kind": "variable", "take": end + 2, "attrs": {"name": rest[2:end]}}

        def render_kind(kind, attrs, children, span):
            if kind == "variable":
                collected.append(attrs["name"])
                return f"<var>{attrs['name']}</var>"
            if kind == "link" and attrs["destination"].endswith(".md"):
                text = "".join(html for _, html in children)
                return f'<a href="/p/{attrs["destination"][:-3]}">{text}</a>'
            if kind == "paragraph" and len(children) == 1:
                child_kind, html = children[0]
                if child_kind == "text" and html.startswith("/"):
                    return f'<div data-embed="{html}"></div>\n'
            return None

        def document_suffix():
            return f"<!-- {len(collected)} -->\n" if collected else None

        return zmark.HostExtension(
            "site",
            {"variable": ["name"]},
            ["{"],
            inline_trigger=inline_trigger,
            front_matter="+++",
            render_kinds=["variable", "link", "paragraph"],
            render_kind=render_kind,
            begin_render=collected.clear,
            document_suffix=document_suffix,
        )

    def test_one_extension_uses_every_generic_hook(self):
        options = zmark.Options()
        options.enable_host(self.site())
        source = "+++\na = 1\n+++\nHi {{user}} [a](x.md) [b](y.html) {{site}}\n\n/Folder/Doc\n"
        expected = (
            '<p>Hi <var>user</var> <a href="/p/x">a</a> <a href="y.html">b</a> '
            '<var>site</var></p>\n<div data-embed="/Folder/Doc"></div>\n<!-- 2 -->\n'
        )
        self.assertEqual(zmark.render_html(source, options), expected)
        self.assertEqual(
            zmark.render_html(source, options), expected, "a second render starts afresh"
        )
        self.assertEqual(zmark.render_html("plain {x}\n", options), "<p>plain {x}</p>\n")

    def test_a_trigger_opens_a_bracket_across_lines(self):
        # Decision 0082: the content up to the matching `]` becomes the
        # node's children, inline markup and line breaks included.
        ext = zmark.HostExtension(
            "notes",
            {"note": []},
            ["^"],
            inline_trigger=lambda line, pos: (
                {"kind": "note", "open": 2} if line.startswith("^[", pos) else None
            ),
            render_kinds=["note"],
            render_kind=lambda kind, attrs, children, span: (
                "<aside>" + "".join(html for _, html in children) + "</aside>"
            ),
        )
        options = zmark.Options()
        options.enable_host(ext)
        self.assertEqual(
            zmark.render_html("é ^[line one\nline two *em* [^1]] here\n", options),
            "<p>é <aside>line one\nline two <em>em</em> [^1]</aside> here</p>\n",
        )
        self.assertEqual(zmark.render_html("a ^[b\n", options), "<p>a ^[b</p>\n")

    def test_a_trigger_claim_cannot_both_take_and_open(self):
        ext = zmark.HostExtension(
            "both",
            {"note": []},
            ["^"],
            inline_trigger=lambda line, pos: {"kind": "note", "take": 2, "open": 2},
        )
        options = zmark.Options()
        options.enable_host(ext)
        document = zmark.Document("^[a]\n", options)
        self.assertEqual(document.html(), "<p>^[a]</p>\n")
        self.assertTrue(
            any("both 'take' and 'open'" in problem.message for problem in document.problems()),
            document.problems(),
        )

    def test_a_trigger_claim_needs_a_declared_kind(self):
        ext = zmark.HostExtension(
            "loose",
            {},
            ["@"],
            inline_trigger=lambda line, pos: {"kind": "mention", "take": 2},
        )
        options = zmark.Options()
        options.enable_host(ext)
        document = zmark.Document("a @ b\n", options)
        self.assertEqual(document.html(), "<p>a @ b</p>\n", "the claim declined")
        self.assertTrue(
            any("undeclared kind `mention`" in p.message for p in document.problems()),
            [p.message for p in document.problems()],
        )

    def test_offsets_count_characters(self):
        ext = zmark.HostExtension(
            "tags",
            {"tag": ["name"]},
            ["#"],
            inline_trigger=lambda line, pos: {
                "kind": "tag",
                "take": 1 + len(line[pos + 1 :].split(" ")[0]),
                "attrs": {"name": line[pos + 1 :].split(" ")[0]},
            },
            render_kinds=["tag"],
            render_kind=lambda kind, attrs, children, span: f"<a>#{attrs['name']}</a>",
        )
        options = zmark.Options()
        options.enable_host(ext)
        self.assertEqual(
            zmark.render_html("ü 😀 #café b\n", options), "<p>ü 😀 <a>#café</a> b</p>\n"
        )

    def test_render_kinds_and_front_matter_are_validated(self):
        for bad in (["Link"], ["document"], ["link", "link"]):
            with self.assertRaises(zmark.ZMarkError, msg=repr(bad)):
                zmark.Options().enable_host(
                    zmark.HostExtension("bad", render_kinds=bad, render_kind=lambda *a: None)
                )
        for bad in ("", "- -", "12345678901234567"):
            with self.assertRaises(zmark.ZMarkError, msg=repr(bad)):
                zmark.Options().enable_host(zmark.HostExtension("bad", front_matter=bad))


class WholeDocumentHooks(unittest.TestCase):
    """What a step over the whole rendered document needs (decision
    0081): each node's span, slots filled after the render, and a
    render started from inside a hook."""

    def test_spans_count_characters(self):
        source = "ü 😀 `x`\n\n# Café {{name}} #\n"
        seen = []

        def render_kind(kind, attrs, children, span):
            seen.append((kind, source[span[0] : span[1]]))
            return None

        options = zmark.Options()
        options.enable_host(
            zmark.HostExtension(
                "spans", render_kinds=["code_span", "heading"], render_kind=render_kind
            )
        )
        zmark.render_html(source, options)
        self.assertEqual(seen, [("code_span", "`x`"), ("heading", "# Café {{name}} #")])

    def test_slots_are_filled_after_the_render(self):
        count = [0]

        def render_kind(kind, attrs, children, span):
            count[0] += 1
            return f"{count[0]}/\0of\0"

        def begin_render():
            count[0] = 0

        options = zmark.Options()
        options.enable_host(
            zmark.HostExtension(
                "count",
                render_kinds=["code_span"],
                render_kind=render_kind,
                begin_render=begin_render,
                fill_slot=lambda key: str(count[0]) if key == "of" else None,
            )
        )
        self.assertEqual(
            zmark.render_html("`a` `b`\n\n`c`\n", options), "<p>1/3 2/3</p>\n<p>3/3</p>\n"
        )

    def test_a_hook_renders_another_document(self):
        inner = zmark.Options()
        inner.enable_builtin("strikethrough")
        outer = zmark.Options()

        def render_kind(kind, attrs, children, span):
            if children != [("text", "/embed")]:
                return None
            embedded = zmark.Document("~~x~~ /embed\n", inner).html()
            again = zmark.render_html("*same options*\n", outer)
            return f"<section>{embedded}{again}</section>\n"

        outer.enable_host(
            zmark.HostExtension("embed", render_kinds=["paragraph"], render_kind=render_kind)
        )
        self.assertEqual(
            zmark.render_html("/embed\n", outer),
            "<section><p><del>x</del> /embed</p>\n<p><em>same options</em></p>\n</section>\n",
        )


class IdPrefix(unittest.TestCase):
    def test_heading_and_footnote_ids_take_a_prefix(self):
        options = zmark.Options()
        options.enable_builtin("heading_identifiers")
        options.enable_builtin("footnotes")
        options.set_extension_option("heading_identifiers", "id_prefix", "user-content-")
        options.set_extension_option("footnotes", "id_prefix", "user-content-")
        html = zmark.render_html("# Hi\n\nA[^1]\n\n[^1]: n\n", options)
        self.assertIn('<h1 id="user-content-hi">', html)
        self.assertIn('href="#user-content-fn-1"', html)
        self.assertIn('id="user-content-fn-1"', html)


if __name__ == "__main__":
    unittest.main()
