#!/usr/bin/env python3
"""Checks the C header against the frozen ABI baseline (decision 0069).

The baseline, crates/zmark-ffi/abi/zmark-abi-1.txt, lists every
declaration of crates/zmark-ffi/include/zmark.h as of the 1.0 ABI, one
per line and normalized: functions, typedefs, structs with their
fields in order, enums with their values, and #define constants. A
1.x header may add to it and may never change or remove what it lists:

- a function, a typedef, a constant and an opaque struct must match
  exactly;
- a struct whose first field is `size_t struct_size` (decision 0069)
  may gain fields at its end, because the engine reads only the fields
  the caller's `struct_size` covers; any other struct must match
  exactly, because callers allocate it or index arrays of it;
- an enum may gain values and must keep every listed one.

Additions are not silent either: the check fails until they are
recorded with --update, so every addition to the ABI is a deliberate
commit. --update refuses to write a baseline that drops or changes a
frozen declaration. The version macros are left out: they change with
every release.

Usage:
    check_abi.py                 # check (what check.sh runs)
    check_abi.py --update        # record additions in the baseline
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
HEADER = ROOT / "crates/zmark-ffi/include/zmark.h"
BASELINE = ROOT / "crates/zmark-ffi/abi/zmark-abi-1.txt"

# Macros that are not part of the frozen surface: the include guard and
# the release version, which changes with every release.
UNFROZEN_DEFINES = {"ZMARK_H", "ZMARK_VERSION_MAJOR", "ZMARK_VERSION_MINOR",
                    "ZMARK_VERSION_PATCH"}


def strip_comments(text: str) -> str:
    text = re.sub(r"/\*.*?\*/", " ", text, flags=re.S)
    return re.sub(r"//[^\n]*", "", text)


def c_view(text: str) -> tuple[list[str], dict[str, str]]:
    """The header as a C compiler sees it: lines inside `#ifdef
    __cplusplus` are dropped, `#ifndef __cplusplus` lines are kept, and
    every other directive is removed. Returns the code lines and the
    object-like macros."""
    lines: list[str] = []
    defines: dict[str, str] = {}
    # One entry per open conditional: True when its lines are kept.
    stack: list[bool] = []
    for raw in text.splitlines():
        line = raw.strip()
        if line.startswith("#"):
            directive = line[1:].strip()
            if directive.startswith("ifdef") or directive.startswith("ifndef"):
                name = directive.split()[1]
                keep = not (directive.startswith("ifdef") and name == "__cplusplus")
                stack.append(keep)
            elif directive.startswith("if"):
                stack.append(True)
            elif directive.startswith("endif"):
                stack.pop()
            elif directive.startswith("else"):
                stack[-1] = not stack[-1]
            elif directive.startswith("define") and all(stack):
                parts = directive.split(None, 2)
                if len(parts) == 3 and "(" not in parts[1]:
                    defines[parts[1]] = " ".join(parts[2].split())
                elif len(parts) == 2:
                    defines[parts[1]] = ""
            continue
        if all(stack):
            lines.append(line)
    if stack:
        raise SystemExit("unbalanced preprocessor conditionals in the header")
    return lines, defines


def normalize(text: str) -> str:
    text = " ".join(text.split())
    text = re.sub(r"\s*([(),;{}\[\]])\s*", r"\1", text)
    # C style for pointers: `const char *name`, `void (*hook)(void *ctx)`.
    text = re.sub(r"\s*\*\s*", " *", text)
    text = text.replace("( *", "(*").replace("* *", "**")
    text = re.sub(r"(?<=\w)\(\*", " (*", text)
    text = text.replace(",", ", ")
    return text


def declarations(code: str) -> list[str]:
    """Top-level declarations, split at semicolons outside braces."""
    out, depth, start = [], 0, 0
    for index, char in enumerate(code):
        if char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
        elif char == ";" and depth == 0:
            text = code[start:index].strip()
            if text:
                out.append(text)
            start = index + 1
    rest = code[start:].strip()
    if rest:
        raise SystemExit(f"unterminated declaration in the header: {rest[:80]}")
    return out


def entries_of(header: str) -> dict[str, str]:
    """Every frozen declaration, keyed by kind and name, valued by its
    normalized text."""
    lines, defines = c_view(strip_comments(header))
    entries: dict[str, str] = {}

    def add(key: str, value: str) -> None:
        if key in entries and entries[key] != value:
            raise SystemExit(f"{key} is declared twice, differently")
        entries[key] = value

    for name, value in defines.items():
        if name not in UNFROZEN_DEFINES:
            add(f"define {name}", f"define {name} {value}")
    for decl in declarations("\n".join(lines)):
        decl = normalize(decl)
        body = re.fullmatch(r"(typedef )?(struct|enum) (\w+)\{(.*)\}(\w*)", decl)
        if body:
            _, kind, name, members, alias = body.groups()
            if kind == "struct":
                fields = [normalize(f) for f in members.split(";") if f.strip()]
                add(f"struct {name}", f"struct {name} {{ {'; '.join(fields)}; }}")
            else:
                values = [normalize(v) for v in members.split(",") if v.strip()]
                add(f"enum {name}", f"enum {name} {{ {', '.join(values)} }}")
            if alias and alias != name:
                add(f"typedef {alias}", f"typedef {kind} {name} {alias}")
            continue
        opaque = re.fullmatch(r"typedef struct (\w+) (\w+)", decl)
        if opaque:
            add(f"typedef {opaque.group(2)}", decl)
            continue
        pointer = re.fullmatch(r"typedef .*\(\* ?(\w+)\)\(.*\)", decl)
        if pointer:
            add(f"typedef {pointer.group(1)}", decl)
            continue
        plain = re.fullmatch(r"typedef .* \**(\w+)", decl)
        if plain:
            add(f"typedef {plain.group(1)}", decl)
            continue
        function = re.fullmatch(r".*?(\w+)\((.*)\)", decl)
        if function:
            add(f"function {function.group(1)}", decl)
            continue
        raise SystemExit(f"the ABI check does not understand this declaration: {decl}")
    return entries


def struct_fields(value: str) -> list[str]:
    inner = value[value.index("{") + 1:value.rindex("}")]
    return [f.strip() for f in inner.split(";") if f.strip()]


def enum_values(value: str) -> list[str]:
    inner = value[value.index("{") + 1:value.rindex("}")]
    return [v.strip() for v in inner.split(",") if v.strip()]


def compare(baseline: dict[str, str], current: dict[str, str]):
    """Returns (broken, added): what the header broke and what it adds."""
    broken, added = [], []
    for key, frozen in sorted(baseline.items()):
        now = current.get(key)
        if now is None:
            broken.append(f"removed: {frozen}")
        elif now == frozen:
            continue
        elif key.startswith("struct "):
            old, new = struct_fields(frozen), struct_fields(now)
            extensible = bool(old) and old[0] == "size_t struct_size"
            if extensible and new[:len(old)] == old:
                added.append(f"appended to {key}: {'; '.join(new[len(old):])}")
            elif extensible:
                broken.append(f"changed: {key} keeps its 1.0 fields in order and only "
                              f"appends\n    was: {frozen}\n    now: {now}")
            else:
                broken.append(f"changed: {key} must not change\n    was: {frozen}\n"
                              f"    now: {now}")
        elif key.startswith("enum "):
            old, new = enum_values(frozen), enum_values(now)
            missing = [value for value in old if value not in new]
            if missing:
                broken.append(f"changed: {key} lost or renumbered {', '.join(missing)}")
            else:
                added.append(f"added to {key}: "
                             f"{', '.join(v for v in new if v not in old)}")
        else:
            broken.append(f"changed: {key}\n    was: {frozen}\n    now: {now}")
    for key in sorted(current.keys() - baseline.keys()):
        added.append(f"added: {current[key]}")
    return broken, added


def read_baseline(path: Path) -> tuple[int, dict[str, str]]:
    major, entries = None, {}
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        if line.startswith("#"):
            found = re.match(r"# zmark C ABI (\d+)$", line)
            if found:
                major = int(found.group(1))
            continue
        key, sep, value = line.partition(": ")
        if not sep:
            raise SystemExit(f"{path}: a line is not '<kind> <name>: <declaration>': {line}")
        entries[key] = value
    if major is None:
        raise SystemExit(f"{path} has no '# zmark C ABI <major>' line")
    return major, entries


def write_baseline(path: Path, major: int, entries: dict[str, str]) -> None:
    order = {"define": 0, "typedef": 1, "enum": 2, "struct": 3, "function": 4}
    keys = sorted(entries, key=lambda key: (order[key.split()[0]], key))
    lines = [
        f"# zmark C ABI {major}",
        "#",
        "# The frozen declarations of crates/zmark-ffi/include/zmark.h",
        "# (decision 0069). tools/check_abi.py checks the header against",
        "# this list: nothing listed may change or go, and additions are",
        "# recorded here with `python3 tools/check_abi.py --update`.",
        "",
    ]
    lines += [f"{key}: {entries[key]}" for key in keys]
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--update", action="store_true",
                        help="record the header's additions in the baseline")
    parser.add_argument("--header", type=Path, default=HEADER)
    parser.add_argument("--baseline", type=Path, default=BASELINE)
    args = parser.parse_args()

    header = args.header.read_text(encoding="utf-8")
    current = entries_of(header)
    major_match = re.search(r"#define ZMARK_VERSION_MAJOR (\d+)", header)
    header_major = int(major_match.group(1)) if major_match else None
    major, baseline = read_baseline(args.baseline)

    # A header for a later major version is checked against that
    # version's own baseline; before 1.0.0 is released the header says
    # 0, and the 1.0 ABI it is about to freeze is the baseline.
    if header_major is None or header_major > major:
        print(f"the header declares major version {header_major}, and "
              f"{args.baseline.name} freezes major {major}: a new major version "
              f"starts its own baseline file", file=sys.stderr)
        return 1

    broken, added = compare(baseline, current)
    if broken:
        print(f"the C header breaks the frozen ABI ({args.baseline.name}):",
              file=sys.stderr)
        for line in broken:
            print(f"  {line}", file=sys.stderr)
        print("A 1.x release may only add to the ABI (decision 0069).", file=sys.stderr)
        return 1
    if args.update:
        write_baseline(args.baseline, major, current)
        for line in added:
            print(f"recorded {line}")
        return 0
    if added:
        print(f"the C header adds to the ABI without recording it in "
              f"{args.baseline.name}:", file=sys.stderr)
        for line in added:
            print(f"  {line}", file=sys.stderr)
        print("Record the additions with: python3 tools/check_abi.py --update",
              file=sys.stderr)
        return 1
    print(f"the C header keeps the frozen ABI: {len(baseline)} declarations")
    return 0


if __name__ == "__main__":
    sys.exit(main())
