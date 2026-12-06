"""Portable extensions in the Python binding (decision 0059): a
declarative package loaded from memory renders as the Rust loader
renders it, extension options reach a host extension's `init`, and a
host extension declares its incremental class. Runs against the
installed wheel.
"""

import os
import unittest

import zmark

ROOT = os.path.join(os.path.dirname(__file__), "..", "..", "..")


def package(name):
    directory = os.path.join(ROOT, "conformance", "behavior", name)
    with open(os.path.join(directory, "extension.toml"), encoding="utf-8") as manifest:
        with open(os.path.join(directory, "spec.md"), encoding="utf-8") as spec:
            return manifest.read(), spec.read()


class Packages(unittest.TestCase):
    def test_a_package_from_memory_renders(self):
        options = zmark.Options()
        options.enable_package(*package("wiki-links"))
        self.assertEqual(
            zmark.render_html("[[Page]]\n", options),
            '<p><a href="Page" class="wikilink">Page</a></p>\n',
        )

    def test_a_second_load_is_refused(self):
        options = zmark.Options()
        options.enable_package(*package("wiki-links"))
        with self.assertRaises(zmark.ZMarkError) as caught:
            options.enable_package(*package("wiki-links"))
        self.assertIn("already registered", str(caught.exception))

    def test_an_invalid_manifest_raises_the_loaders_message(self):
        with self.assertRaises(zmark.ZMarkError) as caught:
            zmark.Options().enable_package("[extension]\n", "# spec\n")
        self.assertTrue(str(caught.exception).startswith("extension."))

    def test_an_empty_spec_is_refused(self):
        manifest, _ = package("wiki-links")
        with self.assertRaises(zmark.ZMarkError) as caught:
            zmark.Options().enable_package(manifest, "")
        self.assertTrue(str(caught.exception).startswith("spec.md: empty"))


class HostOptions(unittest.TestCase):
    def labels(self, seen):
        def init(options):
            seen.append(dict(options))

        return zmark.HostExtension(
            "labels",
            options={"label": "bar", "strict": False, "ratio": 0.5},
            incremental="block_local_pass",
            init=init,
            post_process=lambda text: text.replace("foo", seen[-1]["label"]),
        )

    def test_init_receives_the_defaults_then_the_values_set(self):
        seen = []
        options = zmark.Options()
        options.enable_host(self.labels(seen))
        self.assertEqual(zmark.render_html("foo\n", options), "<p>bar</p>\n")
        self.assertEqual(seen[-1], {"label": "bar", "strict": False, "ratio": 0.5})
        options.set_extension_option("labels", "label", "qux")
        options.set_extension_option("labels", "strict", True)
        options.set_extension_option("labels", "ratio", 2)
        self.assertEqual(zmark.render_html("foo\n", options), "<p>qux</p>\n")
        self.assertEqual(seen[-1], {"label": "qux", "strict": True, "ratio": 2.0})

    def test_a_value_of_another_type_is_refused(self):
        options = zmark.Options()
        options.enable_host(self.labels([]))
        with self.assertRaises(zmark.ZMarkError) as caught:
            options.set_extension_option("labels", "strict", "yes")
        self.assertIn("is a bool, not a string", str(caught.exception))
        with self.assertRaises(zmark.ZMarkError):
            options.set_extension_option("labels", "missing", 1)
        with self.assertRaises(zmark.ZMarkError):
            options.set_extension_option("nobody", "label", "x")

    def test_an_update_matches_a_full_parse(self):
        options = zmark.Options()
        options.enable_host(self.labels([]))
        old = "foo one\n\nfoo two\n"
        new = "foo one\n\nfoo two and foo\n"
        updated = zmark.Document(old, options).update(new)
        self.assertEqual(updated.html(), zmark.Document(new, options).html())

    def test_an_unknown_incremental_class_is_refused(self):
        with self.assertRaises(zmark.ZMarkError) as caught:
            zmark.HostExtension("bad", incremental="sometimes")
        self.assertIn("unknown incremental class", str(caught.exception))


class Updates(unittest.TestCase):
    def test_an_update_renders_as_a_fresh_parse_and_reports_its_spans(self):
        options = zmark.Options()
        options.enable_builtin("gfm")
        old = "# One\n\nAlpha.\n\nBeta.\n"
        new = "# One\n\nAlpha!\n\nBeta.\n"
        document = zmark.Document(old, options)
        self.assertEqual(document.changed_spans(), [])
        updated = document.update(new)
        self.assertEqual(updated.html(), zmark.Document(new, options).html())
        spans = updated.changed_spans()
        self.assertTrue(spans, "an edit changes something")
        self.assertTrue(all(0 <= start <= end <= len(new) for start, end in spans))
        self.assertNotEqual(spans, [(0, len(new))], "a paragraph edit is incremental")

    def test_an_update_in_place_matches_a_copying_update(self):
        options = zmark.Options()
        options.enable_builtin("all")
        old = "# One\n\nAlpha.[^n]\n\nBeta.\n\n[^n]: note\n"
        new = "# One\n\nAlpha!![^n]\n\nBeta.\n\n[^n]: note\n"
        updated = zmark.Document(old, options).update(new)
        document = zmark.Document(old, options)
        self.assertIsNone(document.update_in_place(new))
        self.assertEqual(document.html(), updated.html())
        self.assertEqual(document.changed_spans(), updated.changed_spans())
        self.assertEqual(
            [(p.start, p.end, p.message) for p in document.problems()],
            [(p.start, p.end, p.message) for p in updated.problems()],
        )

    def test_a_refused_update_in_place_changes_nothing(self):
        options = zmark.Options()
        options.set_max_input_bytes(8)
        document = zmark.Document("hey\n", options)
        with self.assertRaises(zmark.ZMarkError):
            document.update_in_place("far too long\n")
        self.assertEqual(document.html(), "<p>hey</p>\n")
        self.assertEqual(document.changed_spans(), [])


if __name__ == "__main__":
    unittest.main()
