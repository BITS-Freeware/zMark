#!/usr/bin/env python3
"""Checks that a release gives zmark-simd a new version when it changed.

zmark-simd keeps its own version, below 1.0.0, and zmark-core pins it
exactly (decision 0106). crates.io keeps a version's code for good, so
a changed zmark-simd published under its old version would never reach
anyone: the release workflow would skip it as already published, and
zmark-core would build against the old code. So when anything under
crates/zmark-simd/ changed since the previous release tag, its version
must be higher than the one that tag published.

The release is the one the workspace version names. The check passes
when no release is under way (that version is already tagged, on a
commit other than this one), and when no earlier release had the crate.
The release workflow runs it on the release pull request and on the
tag, with the full history and the tags.

Usage:
    check_simd_version.py [--root DIR]
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CRATE = "crates/zmark-simd"
MANIFEST = f"{CRATE}/Cargo.toml"
RELEASE_TAG = re.compile(r"v\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?")


def git(root: Path, *args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["git", "-C", str(root), *args],
        capture_output=True,
        text=True,
        check=check,
    )


def crate_version(manifest: str, workspace: str) -> str:
    """The version a crate manifest gives, the workspace's if it inherits it."""
    version = tomllib.loads(manifest)["package"]["version"]
    if version == {"workspace": True}:
        return tomllib.loads(workspace)["workspace"]["package"]["version"]
    return version


def release_key(version: str) -> tuple[tuple[int, int, int], int, tuple[str, ...]]:
    """Orders versions as semantic versioning does, closely enough here:
    by number, then a prerelease before its release."""
    number, _, pre = version.partition("-")
    major, minor, patch = (int(part) for part in number.split("."))
    return ((major, minor, patch), 0 if pre else 1, tuple(pre.split(".")) if pre else ())


def check(root: Path) -> tuple[bool, str]:
    workspace_manifest = (root / "Cargo.toml").read_text(encoding="utf-8")
    workspace = tomllib.loads(workspace_manifest)["workspace"]["package"]["version"]
    release = f"v{workspace}"
    head = git(root, "rev-parse", "HEAD").stdout.strip()
    tagged = git(root, "rev-parse", "-q", "--verify", f"refs/tags/{release}^{{commit}}", check=False)
    if tagged.returncode == 0 and tagged.stdout.strip() != head:
        return True, f"no release under way: {release} is already tagged"
    tags = git(root, "tag", "--list", "v*", "--merged", "HEAD").stdout.split()
    earlier = [
        tag
        for tag in tags
        if RELEASE_TAG.fullmatch(tag) and tag != release
        and release_key(tag[1:]) < release_key(workspace)
    ]
    if not earlier:
        return True, f"{release} is the first release"
    previous = max(earlier, key=lambda tag: release_key(tag[1:]))
    old_manifest = git(root, "show", f"{previous}:{MANIFEST}", check=False)
    if old_manifest.returncode != 0:
        return True, f"zmark-simd is new since {previous}: its first version is free"
    old = crate_version(
        old_manifest.stdout,
        git(root, "show", f"{previous}:Cargo.toml").stdout,
    )
    new = crate_version((root / MANIFEST).read_text(encoding="utf-8"), workspace_manifest)
    changed = git(root, "diff", "--quiet", previous, "--", CRATE, check=False).returncode != 0
    if not changed:
        return True, f"zmark-simd is unchanged since {previous}"
    if release_key(new) <= release_key(old):
        return False, (
            f"zmark-simd changed since {previous}, which published it as {old}, "
            f"but its version is {new}: raise it in {MANIFEST} and its pin "
            "in Cargo.toml (decision 0106)"
        )
    return True, f"zmark-simd changed since {previous} and goes from {old} to {new}"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=ROOT)
    args = parser.parse_args()
    ok, message = check(args.root)
    print(message, file=sys.stdout if ok else sys.stderr)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
