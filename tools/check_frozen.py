#!/usr/bin/env python3
"""Checks that the frozen 1.0 formats have not changed (decision 0069).

docs/frozen.txt lists the files that define a format 1.0 promises, each
with the SHA-256 of its contents: the JSON tree schema (zmark/tree@1),
the extension world (zmark:extension@1.0.0) and the extension-format
conformance kit's cases. A listed file may never change or go: a
change to a format is a new version of it, in a new file next to the
old one. The kit may gain cases, because more cases test the same
format more closely; a new file under a kit directory fails the check
until it is recorded with --update, so a case becomes frozen the
moment it lands.

Contents are hashed with line endings normalized to LF, so a checkout
that converts them does not fail the check. A manifest case's
expected.txt is hashed by its first two lines, the outcome and the
stable reason token: its third line is the message this repository's
loader printed, which the kit's README calls informational, and a
clearer message is not a format change.

Usage:
    check_frozen.py              # check (what check.sh runs)
    check_frozen.py --update     # record new kit cases
"""

from __future__ import annotations

import argparse
import hashlib
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = ROOT / "docs/frozen.txt"

# Directories whose every file is frozen once recorded: new files are
# allowed, and must be recorded.
KIT_DIRS = ("conformance/manifest", "conformance/behavior")

HEADER = """\
# The files that define the formats 1.0 freezes (decision 0069), with
# the SHA-256 of each file's contents, line endings normalized to LF
# (a manifest case's expected.txt by its first two lines).
# tools/check_frozen.py fails when a listed file changes or goes, and
# when a new file under a conformance kit directory is not listed yet;
# `python3 tools/check_frozen.py --update` records new kit cases.
# A format changes by adding a new version in a new file, never by
# editing one listed here.
"""


def digest(path: Path) -> str:
    data = path.read_bytes().replace(b"\r\n", b"\n")
    if path.name == "expected.txt" and path.parent.parent.name == "manifest":
        data = b"".join(data.splitlines(keepends=True)[:2])
    return hashlib.sha256(data).hexdigest()


def read_manifest(path: Path) -> dict[str, str]:
    entries: dict[str, str] = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        sha, _, name = line.partition("  ")
        if len(sha) != 64 or not name:
            raise SystemExit(f"{path}: not '<sha256>  <path>': {line}")
        entries[name] = sha
    return entries


def kit_files(root: Path) -> list[str]:
    found = []
    for directory in KIT_DIRS:
        for path in sorted((root / directory).rglob("*")):
            if path.is_file():
                found.append(path.relative_to(root).as_posix())
    return found


def compare(root: Path, entries: dict[str, str]):
    """Returns (broken, unrecorded)."""
    broken, unrecorded = [], []
    for name, sha in sorted(entries.items()):
        path = root / name
        if not path.is_file():
            broken.append(f"removed: {name}")
        elif digest(path) != sha:
            broken.append(f"changed: {name}")
    for name in kit_files(root):
        if name not in entries:
            unrecorded.append(name)
    return broken, unrecorded


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--update", action="store_true",
                        help="record new conformance kit cases")
    args = parser.parse_args()

    entries = read_manifest(MANIFEST)
    broken, unrecorded = compare(ROOT, entries)
    if broken:
        print("a frozen 1.0 format changed (docs/frozen.txt):", file=sys.stderr)
        for line in broken:
            print(f"  {line}", file=sys.stderr)
        print("A format changes by a new version in a new file (decision 0069).",
              file=sys.stderr)
        return 1
    if args.update:
        for name in unrecorded:
            entries[name] = digest(ROOT / name)
            print(f"recorded {name}")
        lines = [f"{entries[name]}  {name}" for name in sorted(entries)]
        MANIFEST.write_text(HEADER + "\n" + "\n".join(lines) + "\n", encoding="utf-8")
        return 0
    if unrecorded:
        print("new conformance kit files are not recorded in docs/frozen.txt:",
              file=sys.stderr)
        for name in unrecorded:
            print(f"  {name}", file=sys.stderr)
        print("Record them with: python3 tools/check_frozen.py --update", file=sys.stderr)
        return 1
    print(f"the frozen formats are unchanged: {len(entries)} files")
    return 0


if __name__ == "__main__":
    sys.exit(main())
