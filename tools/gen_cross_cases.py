#!/usr/bin/env python3
"""Generates the cross-binding case list from the checked-in spec files.

The cross-binding suite (TESTING.md, "Cross-binding") runs the same
documents through every binding and requires byte-identical HTML. The
documents are the CommonMark spec's 652 examples (rendered plain) and
every built-in extension's spec file (rendered with that one extension
enabled), matching how `crates/zmark-ext/tests/spec.rs` runs them.

Output: `tests/bindings/cases.jsonl`, one JSON object per line:

    {"name": "spec 123", "options": [], "source": "..."}

`options` lists the built-in extension names the case needs; the
bindings enable them by name (the same names `enable_builtin` takes).
A case may also carry `settings` (decision 0054): `"safe": true`
starts from the safe preset, `"raw_html"` names the raw HTML policy
and `"max_nesting"` sets the nesting limit. The raw HTML spec files
(`spec/raw_html/`) run with their own policy.
A case may carry `packages` (decision 0059): the names of conformance
kit packages under `conformance/behavior/`, which each runner reads
from the repository and loads from memory. Those cases also carry
`expected`, the HTML the package's `spec.md` gives, which the driver
requires the core's output to equal.
Regenerate with `python3 tools/gen_cross_cases.py` after changing a
spec file; the output is checked in and must regenerate byte for byte
(`--check` verifies that without writing, which the gate runs).
"""

import io
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "tests" / "bindings" / "cases.jsonl"

# Each extension spec file runs with exactly its own built-in enabled,
# as the Rust spec test does.
EXTENSION_SPECS = [
    "strikethrough",
    "tables",
    "autolink",
    "tasklist",
    "tagfilter",
    "footnotes",
    "front_matter",
    "heading_identifiers",
    "description_lists",
    "math",
    "wiki_links",
    "highlight",
    "smart_typography",
]


# The raw HTML spec files, each run with its own policy.
RAW_HTML_SPECS = ["escape", "omit"]

# The safe preset and the nesting limit, alone and with extensions:
# (settings, built-ins, source).
LIMIT_CASES = [
    ({"safe": True}, [], ">" * 101 + " deep\n"),
    ({"safe": True}, [], "<div>\n*raw*\n</div>\n\na <b>c</b> <!-- x -->\n"),
    ({"safe": True}, ["gfm"], "| <b>a</b> |\n|---|\n| <script>x</script> |\n"),
    ({"safe": True, "raw_html": "escape"}, ["gfm"], "<script>x</script>\n\n~~<i>s</i>~~\n"),
    ({"max_nesting": 0}, [], "> a\n- b\n1. c\n"),
    ({"max_nesting": 2}, [], "- a\n  - b\n    - c\n      > d\n"),
    ({"max_nesting": 1}, [], "> a\n>> b\n\n> - c\n"),
    ({"max_nesting": 1}, ["description_lists", "footnotes"], "Term\n: > quoted\n\nx[^1]\n\n[^1]: > note\n"),
]


def parse_examples(text: str) -> list[dict]:
    """Extracts the examples from a spec file in the CommonMark format.

    The format is the one `zmark-spec-harness` parses: examples are
    fenced by a line starting with exactly thirty-two backticks (the
    opening fence usually carries an ` example` suffix), the markdown
    runs to a `.` separator line, and the expected HTML runs to the
    bare closing fence. Tab arrows expand to real tabs in both fields,
    exactly as the harness does (`text.replace('→', "\\t")`).
    """
    fence = "`" * 32
    lines = text.splitlines()
    examples = []
    i = 0
    while i < len(lines):
        if not lines[i].startswith(fence):
            i += 1
            continue
        i += 1
        markdown: list[str] = []
        while i < len(lines) and lines[i] != ".":
            markdown.append(lines[i])
            i += 1
        if i >= len(lines):
            break
        i += 1
        html: list[str] = []
        while i < len(lines) and lines[i] != fence:
            html.append(lines[i])
            i += 1
        examples.append(
            {
                "markdown": "\n".join(markdown).replace("\u2192", "\t") + "\n",
                "html": "\n".join(html).replace("\u2192", "\t") + "\n",
            }
        )
        i += 1
    return examples


# The conformance kit's behavior packages, each run with its own
# package loaded from memory (decision 0059).
PACKAGES_DIR = ROOT / "conformance" / "behavior"


def build_cases() -> list[dict]:
    cases: list[dict] = []
    spec = (ROOT / "spec" / "spec.txt").read_text(encoding="utf-8")
    for index, example in enumerate(parse_examples(spec), start=1):
        cases.append({"name": f"spec {index}", "options": [], "source": example["markdown"]})
    for builtin in EXTENSION_SPECS:
        path = ROOT / "crates" / "zmark-ext" / "spec" / f"{builtin}.md"
        text = path.read_text(encoding="utf-8")
        for index, example in enumerate(parse_examples(text), start=1):
            cases.append(
                {
                    "name": f"{builtin} {index}",
                    "options": [builtin],
                    "source": example["markdown"],
                }
            )
    for policy in RAW_HTML_SPECS:
        text = (ROOT / "spec" / "raw_html" / f"{policy}.md").read_text(encoding="utf-8")
        for index, example in enumerate(parse_examples(text), start=1):
            cases.append(
                {
                    "name": f"raw_html {policy} {index}",
                    "options": [],
                    "settings": {"raw_html": policy},
                    "source": example["markdown"],
                }
            )
    for index, (settings, options, source) in enumerate(LIMIT_CASES, start=1):
        cases.append(
            {"name": f"limits {index}", "options": options, "settings": settings, "source": source}
        )
    for package in sorted(path.name for path in PACKAGES_DIR.iterdir() if path.is_dir()):
        text = (PACKAGES_DIR / package / "spec.md").read_text(encoding="utf-8")
        for index, example in enumerate(parse_examples(text), start=1):
            cases.append(
                {
                    "name": f"package {package} {index}",
                    "options": [],
                    "packages": [package],
                    "source": example["markdown"],
                    "expected": example["html"],
                }
            )
    return cases


def write_cases(handle, cases: list[dict]) -> None:
    for case in cases:
        handle.write(json.dumps(case, ensure_ascii=False) + "\n")


def main() -> None:
    cases = build_cases()
    if "--check" in sys.argv:
        # Regenerate into memory and require the checked-in file to match
        # byte for byte, so a spec-file change cannot leave stale cases.
        buffer = io.StringIO()
        write_cases(buffer, cases)
        expected = buffer.getvalue()
        actual = OUT.read_text(encoding="utf-8") if OUT.exists() else ""
        if actual != expected:
            print(
                "tests/bindings/cases.jsonl is stale; regenerate it with: "
                "python3 tools/gen_cross_cases.py",
                file=sys.stderr,
            )
            raise SystemExit(1)
        print(f"cases.jsonl is current ({len(cases)} cases)")
        return

    OUT.parent.mkdir(parents=True, exist_ok=True)
    with OUT.open("w", encoding="utf-8", newline="\n") as handle:
        write_cases(handle, cases)
    print(f"wrote {len(cases)} cases to {OUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
