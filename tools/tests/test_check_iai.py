"""Unit tests for tools/check_iai.py strict fail-closed enforcement."""

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
SCRIPT = ROOT / "tools" / "check_iai.py"

SAMPLE_OUTPUT = """\
iai::parse_to_html_group::spec_parse_to_html spec
  Instructions:                14300103|N/A                  (*********)
iai::parse_to_html_group::corpus_parse_to_html corpus:corpus_text()
  Instructions:                 5840153|N/A                  (*********)
"""

SAMPLE_BASELINE = """\
# comment line
iai::parse_to_html_group::spec_parse_to_html spec 14300103
iai::parse_to_html_group::corpus_parse_to_html corpus:corpus_text() 5840153
"""


def run_check(*args, env=None):
    run_env = os.environ.copy()
    run_env.pop("IAI_THRESHOLD", None)
    if env:
        run_env.update(env)
    return subprocess.run(
        [sys.executable, str(SCRIPT), *args],
        capture_output=True,
        text=True,
        env=run_env,
        check=False,
    )


class CheckIaiStrictTest(unittest.TestCase):
    def test_strict_fails_closed_when_baseline_missing(self):
        with tempfile.TemporaryDirectory() as tmp:
            out_path = Path(tmp) / "iai.log"
            out_path.write_text(SAMPLE_OUTPUT, encoding="utf-8")
            missing = Path(tmp) / "missing-baseline.txt"

            res = run_check("--strict", str(out_path), str(missing))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("strict mode requires baseline file", res.stderr)

    def test_non_strict_allows_bootstrap_when_baseline_missing(self):
        with tempfile.TemporaryDirectory() as tmp:
            out_path = Path(tmp) / "iai.log"
            out_path.write_text(SAMPLE_OUTPUT, encoding="utf-8")
            missing = Path(tmp) / "missing-baseline.txt"

            res = run_check(str(out_path), str(missing))
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertIn("bootstrap mode", res.stdout)

    def test_strict_fails_closed_on_empty_baseline(self):
        with tempfile.TemporaryDirectory() as tmp:
            out_path = Path(tmp) / "iai.log"
            base_path = Path(tmp) / "baseline.txt"
            out_path.write_text(SAMPLE_OUTPUT, encoding="utf-8")
            base_path.write_text("# empty baseline\n", encoding="utf-8")

            res = run_check("--strict", str(out_path), str(base_path))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("contains no benchmark entries", res.stderr)

    def test_strict_fails_on_missing_or_extra_case(self):
        with tempfile.TemporaryDirectory() as tmp:
            out_path = Path(tmp) / "iai.log"
            base_path = Path(tmp) / "baseline.txt"
            out_path.write_text(
                "iai::parse_to_html_group::spec_parse_to_html spec\n"
                "  Instructions: 14300103\n",
                encoding="utf-8",
            )
            base_path.write_text(SAMPLE_BASELINE, encoding="utf-8")

            res = run_check("--strict", str(out_path), str(base_path))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("in the baseline but not in this run", res.stdout)

            # Extra case in run not present in baseline.
            out_path.write_text(
                SAMPLE_OUTPUT
                + "iai::extra::unexpected case\n  Instructions: 1000\n",
                encoding="utf-8",
            )
            res_extra = run_check("--strict", str(out_path), str(base_path))
            self.assertNotEqual(res_extra.returncode, 0)
            self.assertIn("not in the baseline", res_extra.stdout)

    def test_strict_require_case_enforces_expected_lane(self):
        with tempfile.TemporaryDirectory() as tmp:
            out_path = Path(tmp) / "iai.log"
            base_path = Path(tmp) / "baseline.txt"
            out_path.write_text(SAMPLE_OUTPUT, encoding="utf-8")
            base_path.write_text(SAMPLE_BASELINE, encoding="utf-8")

            res = run_check(
                "--strict",
                "--require-case",
                "iai::native_stage1_group::spec_stage1_cm",
                str(out_path),
                str(base_path),
            )
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("required case missing", res.stdout)

            # Prefix match succeeds when the required case is present in both.
            ok_prefix = run_check(
                "--strict",
                "--require-case",
                "iai::parse_to_html_group::spec_parse_to_html",
                "--require-case",
                "iai::parse_to_html_group::corpus_parse_to_html",
                str(out_path),
                str(base_path),
            )
            self.assertEqual(ok_prefix.returncode, 0, ok_prefix.stdout + ok_prefix.stderr)

    def test_duplicate_observation_in_run_or_baseline_fails_closed(self):
        with tempfile.TemporaryDirectory() as tmp:
            out_path = Path(tmp) / "iai.log"
            base_path = Path(tmp) / "baseline.txt"
            base_path.write_text(SAMPLE_BASELINE, encoding="utf-8")

            # Duplicate observation in run output cannot mask a regression.
            out_path.write_text(
                SAMPLE_OUTPUT
                + "iai::parse_to_html_group::spec_parse_to_html spec\n"
                + "  Instructions:                99999999|N/A\n",
                encoding="utf-8",
            )
            res = run_check("--strict", str(out_path), str(base_path))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("duplicate benchmark observation", res.stderr)

            # Duplicate entry in baseline file fails closed.
            out_path.write_text(SAMPLE_OUTPUT, encoding="utf-8")
            base_path.write_text(
                SAMPLE_BASELINE
                + "iai::parse_to_html_group::spec_parse_to_html spec 14300103\n",
                encoding="utf-8",
            )
            res_base = run_check("--strict", str(out_path), str(base_path))
            self.assertNotEqual(res_base.returncode, 0)
            self.assertIn("duplicate benchmark entry", res_base.stderr)

    def test_strict_threshold_default_1_10_passes_and_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            out_path = Path(tmp) / "iai.log"
            base_path = Path(tmp) / "baseline.txt"
            base_path.write_text(SAMPLE_BASELINE, encoding="utf-8")

            # +9.9% passes under default 1.10 threshold.
            out_path.write_text(
                "iai::parse_to_html_group::spec_parse_to_html spec\n"
                "  Instructions: 15700000\n"
                "iai::parse_to_html_group::corpus_parse_to_html corpus:corpus_text()\n"
                "  Instructions: 6400000\n",
                encoding="utf-8",
            )
            ok = run_check("--strict", str(out_path), str(base_path))
            self.assertEqual(ok.returncode, 0, ok.stdout + ok.stderr)

            # +11% fails under default 1.10 threshold.
            out_path.write_text(
                "iai::parse_to_html_group::spec_parse_to_html spec\n"
                "  Instructions: 15900000\n"
                "iai::parse_to_html_group::corpus_parse_to_html corpus:corpus_text()\n"
                "  Instructions: 5840153\n",
                encoding="utf-8",
            )
            fail = run_check("--strict", str(out_path), str(base_path))
            self.assertNotEqual(fail.returncode, 0)
            self.assertIn("FAIL iai::parse_to_html_group::spec_parse_to_html spec", fail.stdout)


if __name__ == "__main__":
    unittest.main()
