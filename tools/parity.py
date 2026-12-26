#!/usr/bin/env python3
"""The binding parity check (decision 0060): every C ABI entry point has
a counterpart in every binding, or a stated reason it needs none.

The C entry points are read from the generated header
(`crates/zmark-ffi/include/zmark.h`); each binding's surface from the
file that describes it:

- JavaScript: the TypeScript declarations wasm-bindgen generates
  (`crates/zmark-wasm/pkg/zmark.d.ts`, which check.sh keeps current);
- Python: the type stubs (`_zmark.pyi`, which the Python suite checks
  against the compiled module);
- Swift: the public declarations in `bindings/swift/Sources/ZMark`.

The check fails when an entry point has no row in `COUNTERPARTS`, when a
row names an entry point the header no longer has, or when a named
counterpart is missing from its binding. It also writes the table in
`docs/bindings.md`; `--check` fails instead when that file is stale.

    python3 tools/parity.py          # check, and rewrite docs/bindings.md
    python3 tools/parity.py --check  # check, and require the doc current

Standard library only.
"""

import argparse
import ast
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
HEADER = ROOT / "crates" / "zmark-ffi" / "include" / "zmark.h"
TYPESCRIPT = ROOT / "crates" / "zmark-wasm" / "pkg" / "zmark.d.ts"
PYTHON_STUB = ROOT / "crates" / "zmark-python" / "python" / "zmark" / "_zmark.pyi"
SWIFT_SOURCES = ROOT / "bindings" / "swift" / "Sources" / "ZMark"
DOC = ROOT / "docs" / "bindings.md"

BINDINGS = ("javascript", "python", "swift")

# Each C entry point and its counterparts. A counterpart is a list of
# names in that binding's surface, or a string starting with "-" that
# says why the binding needs none.
#
# Names: `Class.method`, `Class.static`, `new Class` (JavaScript) or
# `Class()` (Python) for a constructor, a bare name for a module
# function. Swift names carry their argument labels:
# `ZMarkOptions.enable(builtin:)`, `ZMarkDocument.init(_:options:)`.
NO_FREE = "- released with the object"
COPIED = "- each string is copied into a native string"
# The version checks compare a C header with the library a program
# loads; every binding ships its engine with its own declarations.
SAME_BUILD = "- the binding and its engine are built together, so they cannot differ"
COUNTERPARTS = {
    "zmark_version": {
        "javascript": ["version"],
        "python": ["version"],
        "swift": ["zmarkVersion()"],
    },
    "zmark_version_major": {
        "javascript": SAME_BUILD,
        "python": SAME_BUILD,
        "swift": SAME_BUILD,
    },
    "zmark_version_minor": {
        "javascript": SAME_BUILD,
        "python": SAME_BUILD,
        "swift": SAME_BUILD,
    },
    "zmark_options_create": {
        "javascript": ["new Options"],
        "python": ["Options()"],
        "swift": ["ZMarkOptions.init()"],
    },
    "zmark_options_create_safe": {
        "javascript": ["Options.safe"],
        "python": ["Options.safe"],
        "swift": ["ZMarkOptions.safe()"],
    },
    "zmark_options_set_raw_html": {
        "javascript": ["Options.setRawHtml"],
        "python": ["Options.set_raw_html"],
        "swift": ["ZMarkOptions.setRawHTML(_:)"],
    },
    "zmark_options_set_max_nesting": {
        "javascript": ["Options.setMaxNesting"],
        "python": ["Options.set_max_nesting"],
        "swift": ["ZMarkOptions.setMaxNesting(_:)"],
    },
    "zmark_options_set_max_input_bytes": {
        "javascript": ["Options.setMaxInputBytes"],
        "python": ["Options.set_max_input_bytes"],
        "swift": ["ZMarkOptions.setMaxInputBytes(_:)"],
    },
    "zmark_options_set_max_highlight_bytes": {
        "javascript": ["Options.setMaxHighlightBytes"],
        "python": ["Options.set_max_highlight_bytes"],
        "swift": ["ZMarkOptions.setMaxHighlightBytes(_:)"],
    },
    "zmark_options_free": {
        "javascript": ["Options.free"],
        "python": NO_FREE,
        "swift": NO_FREE,
    },
    "zmark_options_enable_builtin": {
        "javascript": ["Options.enableBuiltin"],
        "python": ["Options.enable_builtin"],
        "swift": ["ZMarkOptions.enable(builtin:)"],
    },
    "zmark_options_enable_highlighting": {
        "javascript": ["Options.enableHighlighting"],
        "python": ["Options.enable_highlighting"],
        "swift": ["ZMarkOptions.enableHighlighting()"],
    },
    "zmark_options_enable_host": {
        "javascript": ["Options.enableHost"],
        "python": ["Options.enable_host"],
        "swift": ["ZMarkOptions.enableHost(_:)"],
    },
    "zmark_options_enable_package": {
        "javascript": ["Options.enablePackage"],
        "python": ["Options.enable_package"],
        "swift": ["ZMarkOptions.enable(packageManifest:spec:)"],
    },
    "zmark_options_set_option": {
        "javascript": ["Options.setExtensionOption"],
        "python": ["Options.set_extension_option"],
        "swift": ["ZMarkOptions.setOption(_:ofExtension:to:)"],
    },
    "zmark_options_set_highlighter": {
        "javascript": ["Options.setHighlighter"],
        "python": ["Options.set_highlighter"],
        "swift": ["ZMarkOptions.setHighlighter(_:)"],
    },
    "zmark_parse": {
        "javascript": ["Document.parse", "Document.parseWith"],
        "python": ["Document()"],
        "swift": ["ZMarkDocument.init(_:options:)"],
    },
    "zmark_update": {
        "javascript": ["Document.update", "UpdatedDocument.update"],
        "python": ["Document.update"],
        "swift": ["ZMarkDocument.update(_:)"],
    },
    "zmark_update_in_place": {
        "javascript": ["Document.updateInPlace", "UpdatedDocument.updateInPlace"],
        "python": ["Document.update_in_place"],
        "swift": ["ZMarkDocument.updateInPlace(_:)"],
    },
    "zmark_document_html": {
        "javascript": ["Document.html", "UpdatedDocument.html"],
        "python": ["Document.html"],
        "swift": ["ZMarkDocument.html()"],
    },
    "zmark_document_render": {
        "javascript": [
            "Document.json",
            "Document.mdast",
            "Document.commonMark",
            "UpdatedDocument.json",
            "UpdatedDocument.mdast",
            "UpdatedDocument.commonMark",
        ],
        "python": ["Document.json", "Document.mdast", "Document.commonmark"],
        "swift": [
            "ZMarkDocument.render(_:pretty:)",
            "ZMarkDocument.json(pretty:)",
            "ZMarkDocument.mdast(pretty:)",
            "ZMarkDocument.commonMark()",
        ],
    },
    "zmark_document_problems": {
        "javascript": ["Document.problems", "UpdatedDocument.problems"],
        "python": ["Document.problems"],
        "swift": ["ZMarkDocument.problems()"],
    },
    "zmark_document_spans": {
        "javascript": ["Document.changedSpans", "UpdatedDocument.changedSpans"],
        "python": ["Document.changed_spans"],
        "swift": ["ZMarkDocument.changedSpans()"],
    },
    "zmark_document_free": {
        "javascript": ["Document.free", "UpdatedDocument.free"],
        "python": NO_FREE,
        "swift": NO_FREE,
    },
    "zmark_render_html": {
        "javascript": ["renderHtml", "renderHtmlWith"],
        "python": ["render_html"],
        "swift": ["renderHTML(_:options:)"],
    },
    "zmark_render": {
        "javascript": ["render", "renderWith"],
        "python": ["render"],
        "swift": ["render(_:as:options:pretty:)"],
    },
    "zmark_string_free": {
        "javascript": COPIED,
        "python": COPIED,
        "swift": COPIED,
    },
    "zmark_incremental_create": {
        "javascript": ["new IncrementalDoc", "IncrementalDoc.parseWith"],
        "python": ["IncrementalDoc()"],
        "swift": ["ZMarkIncrementalDoc.init(_:options:)"],
    },
    "zmark_incremental_free": {
        "javascript": ["IncrementalDoc.free"],
        "python": NO_FREE,
        "swift": NO_FREE,
    },
    "zmark_incremental_revision": {
        "javascript": ["IncrementalDoc.revision"],
        "python": ["IncrementalDoc.revision"],
        "swift": ["ZMarkIncrementalDoc.revision()"],
    },
    "zmark_incremental_apply_edit": {
        "javascript": ["IncrementalDoc.applyEdit"],
        "python": ["IncrementalDoc.apply_edit"],
        "swift": ["ZMarkIncrementalDoc.applyEdit(start:end:inserted:)"],
    },
    "zmark_incremental_apply_edit_utf16": {
        "javascript": ["IncrementalDoc.applyEditUtf16"],
        "python": ["IncrementalDoc.apply_edit_utf16"],
        "swift": ["ZMarkIncrementalDoc.applyEditUtf16(start:end:inserted:)"],
    },
    "zmark_incremental_apply_edit_lazy": {
        "javascript": ["IncrementalDoc.applyEditLazy"],
        "python": ["IncrementalDoc.apply_edit_lazy"],
        "swift": ["ZMarkIncrementalDoc.applyEditLazy(start:end:inserted:)"],
    },
    "zmark_incremental_apply_edit_utf16_lazy": {
        "javascript": ["IncrementalDoc.applyEditUtf16Lazy"],
        "python": ["IncrementalDoc.apply_edit_utf16_lazy"],
        "swift": ["ZMarkIncrementalDoc.applyEditUtf16Lazy(start:end:inserted:)"],
    },
    "zmark_incremental_render_block_range": {
        "javascript": ["IncrementalDoc.renderBlockRange"],
        "python": ["IncrementalDoc.render_block_range"],
        "swift": ["ZMarkIncrementalDoc.renderBlockRange(start:end:)"],
    },
    "zmark_incremental_html": {
        "javascript": ["IncrementalDoc.html"],
        "python": ["IncrementalDoc.html"],
        "swift": ["ZMarkIncrementalDoc.html()"],
    },
    "zmark_incremental_problems": {
        "javascript": ["IncrementalDoc.problems"],
        "python": ["IncrementalDoc.problems"],
        "swift": ["ZMarkIncrementalDoc.problems()"],
    },
    "zmark_incremental_snapshot": {
        "javascript": ["IncrementalDoc.snapshot"],
        "python": ["IncrementalDoc.snapshot"],
        "swift": ["ZMarkIncrementalDoc.snapshot()"],
    },
    "zmark_incremental_snapshot_revision": {
        "javascript": ["IncrementalSnapshot.revision"],
        "python": ["IncrementalSnapshot.revision"],
        "swift": ["ZMarkIncrementalSnapshot.revision()"],
    },
    "zmark_incremental_snapshot_free": {
        "javascript": ["IncrementalSnapshot.free"],
        "python": NO_FREE,
        "swift": NO_FREE,
    },
    "zmark_incremental_restore": {
        "javascript": ["IncrementalDoc.restore"],
        "python": ["IncrementalDoc.restore"],
        "swift": ["ZMarkIncrementalDoc.restore(_:)"],
    },
}


def c_entry_points():
    text = HEADER.read_text(encoding="utf-8")
    # Comments mention entry points too; read declarations only.
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    return sorted(set(re.findall(r"\b(zmark_[a-z0-9_]+)\(", text)))


def javascript_surface(path=TYPESCRIPT):
    names = set()
    current = None
    for line in path.read_text(encoding="utf-8").splitlines():
        match = re.match(r"export class (\w+)", line)
        if match:
            current = match.group(1)
            continue
        match = re.match(r"export function (\w+)\(", line)
        if match:
            names.add(match.group(1))
            current = None
            continue
        if line.startswith("}"):
            current = None
            continue
        if current is None:
            continue
        match = re.match(r"\s+constructor\(", line)
        if match:
            names.add(f"new {current}")
            continue
        match = re.match(r"\s+(?:static\s+)?(\w+)\(", line)
        if match:
            names.add(f"{current}.{match.group(1)}")
    return names


def python_surface():
    tree = ast.parse(PYTHON_STUB.read_text(encoding="utf-8"))
    names = set()
    for node in tree.body:
        if isinstance(node, ast.FunctionDef):
            names.add(node.name)
        elif isinstance(node, ast.ClassDef):
            for item in node.body:
                if isinstance(item, ast.FunctionDef):
                    if item.name == "__init__":
                        names.add(f"{node.name}()")
                    else:
                        names.add(f"{node.name}.{item.name}")
    return names


def swift_labels(parameters):
    """The argument labels of a Swift parameter list, as `a:b:`."""
    labels = []
    depth = 0
    current = ""
    previous = ""
    for char in parameters:
        if char in "([<":
            depth += 1
        elif char in ")]" or (char == ">" and previous != "-"):
            depth -= 1
        previous = char
        if char == "," and depth == 0:
            labels.append(current)
            current = ""
        else:
            current += char
    if current.strip():
        labels.append(current)
    result = ""
    for parameter in labels:
        first = parameter.split(":")[0].split()
        result += f"{first[0]}:" if first else ""
    return result


def swift_surface():
    names = set()
    for path in sorted(SWIFT_SOURCES.glob("*.swift")):
        text = path.read_text(encoding="utf-8")
        current = None
        depth = 0
        type_depth = None
        index = 0
        while index < len(text):
            rest = text[index:]
            match = re.match(
                r"(?:public\s+)?(?:final\s+)?(?:class|struct|enum|extension)\s+(\w+)", rest
            )
            if match and depth == 0:
                current = match.group(1)
                type_depth = depth
                index += match.end()
                continue
            match = re.match(r"public\s+(?:static\s+)?(func\s+(\w+)|init)\s*\(", rest)
            if match:
                name = match.group(2) or "init"
                start = index + match.end()
                level = 1
                end = start
                while level:
                    if text[end] == "(":
                        level += 1
                    elif text[end] == ")":
                        level -= 1
                    end += 1
                signature = f"{name}({swift_labels(text[start:end - 1])})"
                names.add(f"{current}.{signature}" if current and depth > 0 else signature)
                index = end
                continue
            char = text[index]
            if char == "{":
                depth += 1
            elif char == "}":
                depth -= 1
                if type_depth is not None and depth == type_depth:
                    current = None
                    type_depth = None
            index += 1
    return names


def check():
    problems = []
    entries = c_entry_points()
    for missing in sorted(set(entries) - set(COUNTERPARTS)):
        problems.append(f"{missing}: a C entry point with no row in COUNTERPARTS")
    for stale in sorted(set(COUNTERPARTS) - set(entries)):
        problems.append(f"{stale}: a row for an entry point the header does not have")
    surfaces = {
        "javascript": javascript_surface(TYPESCRIPT),
        "python": python_surface(),
        "swift": swift_surface(),
    }
    for entry in entries:
        row = COUNTERPARTS.get(entry, {})
        for binding in BINDINGS:
            counterpart = row.get(binding)
            if counterpart is None:
                problems.append(f"{entry}: no {binding} counterpart and no reason")
            elif isinstance(counterpart, str):
                if not counterpart.startswith("- "):
                    problems.append(f"{entry}: the {binding} reason must start with '- '")
            else:
                for name in counterpart:
                    if name not in surfaces[binding]:
                        problems.append(f"{entry}: {binding} has no {name}")
    return entries, problems


def table(entries):
    lines = [
        "# Binding Parity",
        "",
        "Every C ABI entry point and its counterpart in each binding,",
        "generated by `tools/parity.py`, which fails when an entry point has",
        "no counterpart (decision 0060). Do not edit this file by hand: run",
        "`python3 tools/parity.py` to regenerate it.",
        "",
        "| C ABI | JavaScript | Python | Swift |",
        "|---|---|---|---|",
    ]
    for entry in entries:
        cells = [f"`{entry}`"]
        for binding in BINDINGS:
            counterpart = COUNTERPARTS[entry][binding]
            if isinstance(counterpart, str):
                cells.append(counterpart[2:].capitalize())
            else:
                cells.append(", ".join(f"`{name}`" for name in counterpart))
        lines.append("| " + " | ".join(cells) + " |")
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--check", action="store_true", help="require docs/bindings.md current")
    args = parser.parse_args()
    entries, problems = check()
    if problems:
        print("binding parity fails:", file=sys.stderr)
        for problem in problems:
            print(f"  {problem}", file=sys.stderr)
        return 1
    expected = table(entries)
    if args.check:
        current = DOC.read_text(encoding="utf-8") if DOC.exists() else ""
        if current != expected:
            print("docs/bindings.md is stale; regenerate it with: python3 tools/parity.py", file=sys.stderr)
            return 1
    else:
        DOC.write_text(expected, encoding="utf-8")
    print(f"binding parity: {len(entries)} C entry points, a counterpart or a reason in every binding")
    return 0


if __name__ == "__main__":
    sys.exit(main())
