"""Cross-binding multi-edit IncrementalDoc runner for Python.

Usage: python cross_incremental.py <incremental_cases.jsonl> <results.jsonl>
"""

import json
import sys

import zmark


def serialize_splice(sp):
    return {
        "old_html_range": list(sp.old_html_range),
        "new_html": sp.new_html,
        "old_block_range": list(sp.old_block_range),
        "new_block_range": list(sp.new_block_range),
        "source_span": list(sp.source_span),
        "source_utf16_span": list(sp.source_utf16_span),
    }


def serialize_problems(doc):
    return [
        {"message": p.message, "start": p.start, "end": p.end}
        for p in doc.problems()
    ]


def build_options(names, settings):
    opts = zmark.Options.safe() if settings.get("safe") else zmark.Options()
    if "raw_html" in settings:
        opts.set_raw_html(settings["raw_html"])
    if "max_nesting" in settings:
        opts.set_max_nesting(settings["max_nesting"])
    if "max_input_bytes" in settings:
        opts.set_max_input_bytes(settings["max_input_bytes"])
    for name in names:
        opts.enable_builtin(name)
    return opts


def run_case(case):
    opts = build_options(case.get("options", []), case.get("settings", {}))
    doc = zmark.IncrementalDoc(case["initial"], opts)
    other = zmark.IncrementalDoc("foreign\n", opts)
    foreign_snap = other.snapshot()
    snaps = {}
    step_out = []
    running_html = None

    for step_idx, step in enumerate(case["steps"]):
        op = step["op"]
        expect_error = bool(step.get("expect_error", False))
        if op == "html":
            html = doc.html()
            running_html = html
            step_out.append(
                {
                    "op": op,
                    "revision": doc.revision(),
                    "html": html,
                    "problems": serialize_problems(doc),
                }
            )
        elif op in ("edit", "edit_utf16"):
            fn = doc.apply_edit if op == "edit" else doc.apply_edit_utf16
            if expect_error:
                rejected = False
                try:
                    fn(step["start"], step["end"], step["inserted"])
                except zmark.ZMarkError:
                    rejected = True
                step_out.append(
                    {"op": op, "error_rejected": rejected, "revision": doc.revision()}
                )
            else:
                rep = fn(step["start"], step["end"], step["inserted"])
                html = doc.html()
                if running_html is not None:
                    patched = rep.apply_to(running_html)
                    if patched != html:
                        raise AssertionError(
                            f"EagerEditReport.apply_to mismatch in {case['name']} step {step_idx}"
                        )
                running_html = html
                step_out.append(
                    {
                        "op": op,
                        "base_revision": rep.base_revision,
                        "new_revision": rep.new_revision,
                        "patches": [serialize_splice(p) for p in rep.patches],
                        "footer_patch": (
                            serialize_splice(rep.footer_patch)
                            if rep.footer_patch is not None
                            else None
                        ),
                        "changed_spans": [list(s) for s in rep.changed_spans],
                        "fell_back_to_full": rep.fell_back_to_full,
                        "html": html,
                        "problems": serialize_problems(doc),
                    }
                )
        elif op in ("edit_lazy", "edit_utf16_lazy"):
            running_html = None
            fn = doc.apply_edit_lazy if op == "edit_lazy" else doc.apply_edit_utf16_lazy
            rep = fn(step["start"], step["end"], step["inserted"])
            step_out.append(
                {
                    "op": op,
                    "base_revision": rep.base_revision,
                    "new_revision": rep.new_revision,
                    "old_block_range": list(rep.old_block_range),
                    "new_block_range": list(rep.new_block_range),
                    "dirty_block_ranges": [list(r) for r in rep.dirty_block_ranges],
                    "footer_dirty": rep.footer_dirty,
                    "fell_back_to_full": rep.fell_back_to_full,
                }
            )
        elif op == "render_block_range":
            step_out.append(
                {
                    "op": op,
                    "viewport_html": doc.render_block_range(step["start"], step["end"]),
                }
            )
        elif op == "snapshot":
            snap = doc.snapshot()
            snaps[step["id"]] = snap
            step_out.append({"op": op, "snapshot_revision": snap.revision()})
        elif op == "restore":
            doc.restore(snaps[step["id"]])
            html = doc.html()
            running_html = html
            step_out.append(
                {
                    "op": op,
                    "revision": doc.revision(),
                    "html": html,
                    "problems": serialize_problems(doc),
                }
            )
        elif op == "restore_foreign":
            rejected = False
            try:
                doc.restore(foreign_snap)
            except zmark.ZMarkError:
                rejected = True
            step_out.append(
                {"op": op, "error_rejected": rejected, "revision": doc.revision()}
            )
        else:
            raise ValueError(f"unknown op: {op}")

    return {"name": case["name"], "steps": step_out}


def main() -> int:
    if len(sys.argv) != 3:
        print("usage: python cross_incremental.py <cases.jsonl> <results.jsonl>", file=sys.stderr)
        return 2
    cases_path, results_path = sys.argv[1], sys.argv[2]
    with open(cases_path, encoding="utf-8") as inp, open(
        results_path, "w", encoding="utf-8", newline="\n"
    ) as out:
        for line in inp:
            line = line.strip()
            if not line:
                continue
            case = json.loads(line)
            out.write(json.dumps(run_case(case), ensure_ascii=False, sort_keys=True) + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
