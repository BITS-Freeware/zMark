"""Tests of TESTING.md itself: what it names exists, and what it counts is so.

A guide that nothing checks keeps the names and numbers of the day it was
written.
"""

import json
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
GUIDE = (ROOT / "TESTING.md").read_text(encoding="utf-8")


def lines(path):
    return len((ROOT / path).read_text(encoding="utf-8").splitlines())


class TestingGuideTests(unittest.TestCase):
    def test_every_path_it_names_exists(self):
        prose = re.sub(r"^```.*?^```", "", GUIDE, flags=re.M | re.S)
        # The first word of a code span is a path when it has a slash
        # with no space around it.
        spans = re.findall(r"`([^`\s]+)[^`]*`", prose)
        paths = [s for s in spans if "/" in s and not s.startswith(("//", "-"))]
        self.assertGreater(len(paths), 50)
        self.assertEqual([p for p in paths if not (ROOT / p).exists()], [])

    def test_every_test_file_it_names_exists(self):
        names = set(re.findall(r"`(\w+\.rs)`", GUIDE))
        self.assertGreater(len(names), 5)
        known = {path.name for path in ROOT.glob("crates/*/tests/*.rs")}
        self.assertEqual(names - known, set())

    def test_every_script_its_commands_run_exists(self):
        blocks = re.findall(r"^```sh\n(.*?)^```", GUIDE, flags=re.M | re.S)
        scripts = set(re.findall(r"(?:sh|node|python3) ([\w./-]+/[\w.-]+)", "".join(blocks)))
        self.assertGreater(len(scripts), 5)
        self.assertEqual({s for s in scripts if not (ROOT / s).is_file()}, set())

    def test_it_counts_every_list_of_known_differences(self):
        files = [*ROOT.glob("tests/**/differences.json")]
        files += ROOT.glob("crates/*/tests/**/differences.json")
        self.assertGreater(len(files), 2)
        for case_file in files:
            relative = case_file.relative_to(ROOT).as_posix()
            found = json.loads(case_file.read_text(encoding="utf-8"))
            text = f"{len(found['cases'])} cases in {len(found['groups'])} groups, in `{relative}`"
            self.assertIn(text, GUIDE)

    def test_its_counts_of_recorded_cases_are_current(self):
        fixtures = [path.name for path in (ROOT / "crates/zmark-mdast/tests/fixtures").iterdir()]
        extended = sum(name.startswith("ext-") for name in fixtures)
        for text in (
            f"`tests/cmark-gfm/cases.jsonl`: {lines('tests/cmark-gfm/cases.jsonl'):,} cases",
            "`crates/zmark-ext/tests/micromark/cases.jsonl`: "
            f"{lines('crates/zmark-ext/tests/micromark/cases.jsonl'):,} cases",
            f"{len(fixtures) - extended} trees for CommonMark and the probes, "
            f"and {extended} `ext-*` trees",
            f"outlines of {lines('crates/zmark-mdast/tests/generated.jsonl'):,} generated",
            f"It is {lines('tests/bindings/cases.jsonl'):,} cases",
        ):
            self.assertIn(text, GUIDE)

    def test_every_fuzz_target_is_listed_seeded_and_run(self):
        targets = {path.stem for path in (ROOT / "fuzz/fuzz_targets").glob("*.rs")}
        section = GUIDE[GUIDE.index("## Fuzzing") : GUIDE.index("## Mutation Testing")]
        self.assertEqual(set(re.findall(r"^\| `(\w+)` \|", section, flags=re.M)), targets)
        self.assertEqual({path.name for path in (ROOT / "fuzz/seeds").iterdir()}, targets)
        smoke = (ROOT / ".github/workflows/fuzz.yml").read_text(encoding="utf-8")
        self.assertEqual(set(re.findall(r"^          - (\w+)$", smoke, flags=re.M)), targets)
        deep = (ROOT / ".github/workflows/deep.yml").read_text(encoding="utf-8")
        listed = re.search(r"^ +targets = \[\n(.*?)\]", deep, flags=re.M | re.S)
        self.assertEqual(set(re.findall(r'"(\w+)"', listed.group(1))), targets)


if __name__ == "__main__":
    unittest.main()
