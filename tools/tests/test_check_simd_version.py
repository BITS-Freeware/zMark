"""Unit tests for tools/check_simd_version.py (decision 0106)."""

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
SCRIPT = ROOT / "tools" / "check_simd_version.py"

# Commits in the scratch repositories carry a name and no address.
GIT_ENV = {
    "GIT_AUTHOR_NAME": "alice",
    "GIT_AUTHOR_EMAIL": "",
    "GIT_COMMITTER_NAME": "alice",
    "GIT_COMMITTER_EMAIL": "",
    "GIT_CONFIG_GLOBAL": os.devnull,
    "GIT_CONFIG_NOSYSTEM": "1",
}


class Repository:
    """A scratch repository with a workspace and, optionally, zmark-simd."""

    def __init__(self, path: Path):
        self.path = path
        self.git("init", "-q", "-b", "main")

    def git(self, *args: str) -> str:
        env = os.environ.copy()
        env.update(GIT_ENV)
        return subprocess.run(
            ["git", "-C", str(self.path), *args],
            capture_output=True,
            text=True,
            env=env,
            check=True,
        ).stdout

    def write(self, name: str, text: str) -> None:
        path = self.path / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def workspace(self, version: str) -> None:
        self.write(
            "Cargo.toml",
            f'[workspace.package]\nversion = "{version}"\n',
        )

    def simd(self, version: str | None, code: str = "pub fn f() {}\n") -> None:
        line = "version.workspace = true" if version is None else f'version = "{version}"'
        self.write(
            "crates/zmark-simd/Cargo.toml",
            f'[package]\nname = "zmark-simd"\n{line}\n',
        )
        self.write("crates/zmark-simd/src/lib.rs", code)

    def commit(self, tag: str | None = None) -> None:
        self.git("add", "-A")
        self.git("commit", "-q", "--allow-empty", "-m", "change")
        if tag:
            self.git("tag", tag)

    def check(self) -> subprocess.CompletedProcess:
        return subprocess.run(
            [sys.executable, str(SCRIPT), "--root", str(self.path)],
            capture_output=True,
            text=True,
            check=False,
        )


class CheckSimdVersionTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = Repository(Path(self.tmp.name))

    def tearDown(self):
        self.tmp.cleanup()

    def released(self, workspace: str, simd: str | None) -> None:
        """A release tagged at `workspace` with zmark-simd at `simd`."""
        self.repo.workspace(workspace)
        self.repo.simd(simd)
        self.repo.commit(tag=f"v{workspace}")

    def assert_passes(self, needle: str) -> None:
        result = self.repo.check()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(needle, result.stdout)

    def assert_fails(self, needle: str) -> None:
        result = self.repo.check()
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn(needle, result.stderr)

    def test_a_first_release_has_nothing_to_compare(self):
        self.repo.workspace("1.0.0")
        self.repo.simd("0.1.0")
        self.repo.commit()
        self.assert_passes("first release")

    def test_a_crate_the_previous_release_lacked_takes_any_version(self):
        self.repo.workspace("0.3.0-beta.1")
        self.repo.commit(tag="v0.3.0-beta.1")
        self.repo.workspace("1.0.0")
        self.repo.simd("0.1.0")
        self.repo.commit()
        self.assert_passes("new since v0.3.0-beta.1")

    def test_a_changed_crate_at_its_old_version_fails(self):
        self.released("1.0.0", "0.1.0")
        self.repo.workspace("1.1.0")
        self.repo.simd("0.1.0", code="pub fn g() {}\n")
        self.repo.commit()
        self.assert_fails("published it as 0.1.0, but its version is 0.1.0")

    def test_a_changed_crate_at_a_lower_version_fails(self):
        self.released("1.0.0", "0.2.0")
        self.repo.workspace("1.1.0")
        self.repo.simd("0.1.9", code="pub fn g() {}\n")
        self.repo.commit()
        self.assert_fails("but its version is 0.1.9")

    def test_a_changed_crate_with_a_raised_version_passes(self):
        self.released("1.0.0", "0.1.0")
        self.repo.workspace("1.1.0")
        self.repo.simd("0.2.0", code="pub fn g() {}\n")
        self.repo.commit()
        self.assert_passes("goes from 0.1.0 to 0.2.0")

    def test_an_unchanged_crate_keeps_its_version(self):
        self.released("1.0.0", "0.1.0")
        self.repo.workspace("1.0.1")
        self.repo.commit()
        self.assert_passes("unchanged since v1.0.0")

    def test_an_uncommitted_change_counts(self):
        self.released("1.0.0", "0.1.0")
        self.repo.workspace("1.0.1")
        self.repo.commit()
        self.repo.simd("0.1.0", code="pub fn g() {}\n")
        self.assert_fails("changed since v1.0.0")

    def test_between_releases_nothing_is_checked(self):
        self.released("1.0.0", "0.1.0")
        self.repo.simd("0.1.0", code="pub fn g() {}\n")
        self.repo.commit()
        self.assert_passes("no release under way")

    def test_on_the_tag_the_previous_release_is_compared(self):
        self.released("1.0.0", "0.1.0")
        self.repo.workspace("1.1.0")
        self.repo.simd("0.1.0", code="pub fn g() {}\n")
        self.repo.commit(tag="v1.1.0")
        self.assert_fails("changed since v1.0.0")

    def test_a_prerelease_counts_as_the_previous_release(self):
        self.released("1.0.0", "0.1.0")
        self.released("1.1.0-beta.1", "0.2.0")
        self.repo.workspace("1.1.0")
        self.repo.simd("0.2.0", code="pub fn h() {}\n")
        self.repo.commit()
        self.assert_fails("changed since v1.1.0-beta.1")

    def test_an_inherited_version_is_the_workspace_version(self):
        self.released("1.0.0", None)
        self.repo.workspace("1.1.0")
        self.repo.simd("1.0.1", code="pub fn g() {}\n")
        self.repo.commit()
        self.assert_passes("goes from 1.0.0 to 1.0.1")


if __name__ == "__main__":
    unittest.main()
