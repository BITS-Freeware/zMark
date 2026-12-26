"""Tests for tools/gen_fold_u16.py and the checked-in Unicode 16.0.0 fold table."""

import hashlib
import importlib.util
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
GEN_PATH = ROOT / "tools" / "gen_fold_u16.py"
DATA_PATH = ROOT / "tools" / "data" / "CaseFolding-16.0.0.txt"
LICENSE_PATH = ROOT / "tools" / "data" / "UNICODE-LICENSE-V3.txt"

SPEC = importlib.util.spec_from_file_location("gen_fold_u16", GEN_PATH)
assert SPEC is not None and SPEC.loader is not None
GEN = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(GEN)


class GenFoldU16Tests(unittest.TestCase):
    def test_case_folding_source_and_license_present(self):
        self.assertTrue(DATA_PATH.is_file())
        self.assertTrue(LICENSE_PATH.is_file())
        digest = hashlib.sha256(DATA_PATH.read_bytes()).hexdigest()
        self.assertEqual(
            digest,
            "6f1f9c588eb4a5c718d9e8f93b782685e5c7fec872cf05e8e6878053599e09bb",
        )
        license_bytes = LICENSE_PATH.read_bytes()
        self.assertIn(b"UNICODE LICENSE V3", license_bytes)
        for dist_license in (
            ROOT / "crates" / "zmark-ext" / "LICENSE-UNICODE",
            ROOT / "crates" / "zmark-python" / "LICENSE-UNICODE",
        ):
            self.assertTrue(dist_license.is_file() and not dist_license.is_symlink())
            self.assertEqual(dist_license.read_bytes(), license_bytes)
        npm_pkg = (ROOT / "crates" / "zmark-wasm" / "npm" / "package.json").read_text(
            encoding="utf-8"
        )
        self.assertIn('"LICENSE-UNICODE"', npm_pkg)
        pyproject = (ROOT / "crates" / "zmark-python" / "pyproject.toml").read_text(
            encoding="utf-8"
        )
        self.assertIn('"LICENSE-UNICODE"', pyproject)

    def test_checked_in_table_matches_generator(self):
        self.assertEqual(GEN.main(["--check"]), 0)

    def test_table_counts_and_adversarial_scalars(self):
        single, multi = GEN.parse_case_folding(DATA_PATH.read_text(encoding="utf-8"))
        runs = GEN.pack_runs(single)
        multi_data, multi_keys = GEN.pack_multi(multi)
        self.assertEqual(len(single), 1453)
        self.assertEqual(len(multi), 104)
        self.assertEqual(len(runs), 199)
        self.assertEqual(len(multi_data.encode("utf-8")), 471)
        multi_bytes = multi_data.encode("utf-8")
        self.assertEqual(
            GEN.fold_scalar_from_tables(0xA7CE, runs, multi_bytes, multi_keys),
            "\uA7CE",
        )
        self.assertEqual(
            GEN.fold_scalar_from_tables(0x16EA0, runs, multi_bytes, multi_keys),
            "\U00016EA0",
        )
        self.assertEqual(
            GEN.fold_scalar_from_tables(0x00DF, runs, multi_bytes, multi_keys),
            "ss",
        )


if __name__ == "__main__":
    unittest.main()
