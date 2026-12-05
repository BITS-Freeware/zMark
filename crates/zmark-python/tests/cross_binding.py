"""The cross-binding suite's Python runner: renders the case list
through the installed wheel and writes one JSON line per case, the same
shape the Rust reference (`cross_reference`) and the other bindings'
runners write. The driver (`tools/cross_binding.py`) requires every
binding's output in every format (HTML, the JSON tree, mdast,
CommonMark) for every case to match the reference's byte for byte.

Usage: python cross_binding.py <cases.jsonl> <results.jsonl>

Runs against the wheel pip installs (see TESTING.md), so it tests what
a pip user gets.
"""

import json
import os
import sys

import zmark

options_cache: dict[tuple, object] = {}


def package_texts(name):
    """A conformance package's manifest and spec, read from the
    repository (the driver runs from its root) and loaded from memory."""
    root = os.path.join("conformance", "behavior", name)
    with open(os.path.join(root, "extension.toml"), encoding="utf-8") as manifest:
        with open(os.path.join(root, "spec.md"), encoding="utf-8") as spec:
            return manifest.read(), spec.read()


def options_for(names, settings, packages):
    key = (tuple(names), json.dumps(settings, sort_keys=True), tuple(packages))
    options = options_cache.get(key)
    if options is None:
        options = zmark.Options.safe() if settings.get("safe") else zmark.Options()
        if "raw_html" in settings:
            options.set_raw_html(settings["raw_html"])
        if "max_nesting" in settings:
            options.set_max_nesting(settings["max_nesting"])
        for name in names:
            options.enable_builtin(name)
        for name in packages:
            options.enable_package(*package_texts(name))
        options_cache[key] = options
    return options


def main() -> int:
    if len(sys.argv) != 3:
        print("usage: python cross_binding.py <cases.jsonl> <results.jsonl>", file=sys.stderr)
        return 2
    cases_path, results_path = sys.argv[1], sys.argv[2]

    failures: list[str] = []
    lines = open(cases_path, encoding="utf-8").read().split("\n")
    if lines and lines[-1] == "":
        lines.pop()
    with open(results_path, "w", encoding="utf-8", newline="\n") as out:
        for line in lines:
            if not line:
                continue
            case = json.loads(line)
            # Every output, from one document (decision 0060).
            record = {"name": case["name"], "html": None, "json": None, "mdast": None, "commonmark": None}
            try:
                options = options_for(case.get("options", []), case.get("settings", {}), case.get("packages", []))
                document = zmark.Document(case["source"], options)
                record["html"] = document.html()
                record["json"] = document.json()
                record["mdast"] = document.mdast()
                record["commonmark"] = document.commonmark()
            except Exception as error:
                failures.append(f"{case['name']}: {error}")
            out.write(json.dumps(record, ensure_ascii=False) + "\n")

    if failures:
        for failure in failures:
            print(f"cross_binding.py: {failure}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
