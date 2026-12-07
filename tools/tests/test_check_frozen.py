"""Tests for tools/check_frozen.py: what the frozen formats allow."""

import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import check_frozen  # noqa: E402


class CheckFrozenTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        (self.root / "docs/schema").mkdir(parents=True)
        self.schema = self.root / "docs/schema/tree.json"
        self.schema.write_bytes(b'{"format": 1}\n')
        case = self.root / "conformance/manifest/01-case"
        case.mkdir(parents=True)
        self.expected = case / "expected.txt"
        self.expected.write_bytes(b"error\nreason: bad-name\nthe loader's message\n")
        (self.root / "conformance/behavior").mkdir(parents=True)
        self.entries = {
            "docs/schema/tree.json": check_frozen.digest(self.schema),
            "conformance/manifest/01-case/expected.txt": check_frozen.digest(self.expected),
        }

    def tearDown(self):
        self.tmp.cleanup()

    def compare(self):
        return check_frozen.compare(self.root, self.entries)

    def test_unchanged_files_pass(self):
        self.assertEqual(self.compare(), ([], []))

    def test_a_changed_file_breaks(self):
        self.schema.write_bytes(b'{"format": 2}\n')
        self.assertEqual(self.compare(), (["changed: docs/schema/tree.json"], []))

    def test_a_removed_file_breaks(self):
        self.schema.unlink()
        self.assertEqual(self.compare(), (["removed: docs/schema/tree.json"], []))

    def test_line_endings_do_not_matter(self):
        self.schema.write_bytes(b'{"format": 1}\r\n')
        self.assertEqual(self.compare(), ([], []))

    def test_a_clearer_loader_message_is_not_a_format_change(self):
        self.expected.write_bytes(b"error\nreason: bad-name\na clearer message\n")
        self.assertEqual(self.compare(), ([], []))

    def test_a_changed_outcome_breaks(self):
        self.expected.write_bytes(b"error\nreason: reserved-name\nthe loader's message\n")
        self.assertEqual(self.compare()[0],
                         ["changed: conformance/manifest/01-case/expected.txt"])

    def test_a_new_kit_case_must_be_recorded(self):
        new = self.root / "conformance/behavior/new-case/spec.md"
        new.parent.mkdir(parents=True)
        new.write_bytes(b"# a case\n")
        self.assertEqual(self.compare(), ([], ["conformance/behavior/new-case/spec.md"]))


if __name__ == "__main__":
    unittest.main()
