#!/usr/bin/env python3
"""Cross-binding multi-edit IncrementalDoc parity driver.

Verifies that Rust, C, WebAssembly, Python, and Swift produce byte-identical
HTML, eager HTML splices (including footer patches), lazy invalidations,
viewport renders, problems, snapshot/restore revisions, and atomic error
rollbacks across `tests/bindings/incremental_cases.jsonl`.
"""

import argparse
import json
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CASES = ROOT / "tests" / "bindings" / "incremental_cases.jsonl"


def load(path: Path) -> list[dict]:
    records = []
    with path.open(encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if not line:
                continue
            records.append(json.loads(line))
    return records


def run_runner(label: str, cmd: list[str], out_path: Path) -> list[dict]:
    completed = subprocess.run(
        cmd + [str(CASES), str(out_path)],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )
    if completed.returncode != 0:
        detail = "\n".join((completed.stderr or completed.stdout or "").strip().splitlines()[-8:])
        raise SystemExit(f"cross-incremental ({label}): failed (exit {completed.returncode}):\n{detail}")
    return load(out_path)


def verify_splice_reconstruction(records: list[dict]) -> None:
    """Independently checks every eager step's splices reconstruct exact HTML."""
    for rec in records:
        running = None
        for idx, step in enumerate(rec["steps"]):
            op = step["op"]
            if op in ("html", "restore"):
                running = step["html"].encode("utf-8")
            elif op in ("edit_lazy", "edit_utf16_lazy"):
                running = None
            elif op in ("edit", "edit_utf16") and not step.get("error_rejected"):
                if running is not None:
                    buf = running
                    fp = step.get("footer_patch")
                    if fp is not None:
                        s, e = fp["old_html_range"]
                        buf = buf[:s] + fp["new_html"].encode("utf-8") + buf[e:]
                    for sp in reversed(step["patches"]):
                        s, e = sp["old_html_range"]
                        buf = buf[:s] + sp["new_html"].encode("utf-8") + buf[e:]
                    got = buf.decode("utf-8")
                    if got != step["html"]:
                        raise SystemExit(
                            f"cross-incremental: splice reconstruction mismatch in {rec['name']} step {idx}"
                        )
                running = step["html"].encode("utf-8")


def compare(label: str, expected: list[dict], actual: list[dict]) -> None:
    if len(expected) != len(actual):
        raise SystemExit(
            f"cross-incremental ({label}): {len(actual)} cases for {len(expected)} expected"
        )
    for want, got in zip(expected, actual):
        if want != got:
            name = want.get("name", "?")
            for idx, (ws, gs) in enumerate(zip(want["steps"], got["steps"])):
                if ws != gs:
                    print(f"DIFF cross-incremental {label} {name} step {idx}:", file=sys.stderr)
                    print(f"  rust:  {json.dumps(ws, sort_keys=True)[:300]}", file=sys.stderr)
                    print(f"  {label}: {json.dumps(gs, sort_keys=True)[:300]}", file=sys.stderr)
                    raise SystemExit(1)
            raise SystemExit(f"cross-incremental ({label}): mismatch in {name}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", required=True, help="the cross_reference binary")
    parser.add_argument("--node", help="node executable for Wasm check")
    parser.add_argument("--python", help="python executable with zmark installed")
    parser.add_argument("--swift", help="ZMarkCross binary for Swift check")
    args = parser.parse_args()

    with tempfile.TemporaryDirectory(prefix="zmark-cross-inc-") as tmp:
        tmp_path = Path(tmp)
        rust = run_runner("rust", [args.reference, "--incremental"], tmp_path / "rust.jsonl")
        verify_splice_reconstruction(rust)
        print(f"cross-incremental: rust reference passed {len(rust)} multi-edit sequences (splice reconstruction verified)")

        runners = [("c", [args.reference, "--incremental-c"])]
        if args.node:
            runners.append(("javascript", [args.node, "crates/zmark-wasm/node-tests/cross_incremental.mjs"]))
        if args.python:
            runners.append(("python", [args.python, "crates/zmark-python/tests/cross_incremental.py"]))
        if args.swift:
            runners.append(("swift", [args.swift, "--incremental"]))

        for label, cmd in runners:
            actual = run_runner(label, cmd, tmp_path / f"{label}.jsonl")
            compare(label, rust, actual)
            print(f"cross-incremental: {label} matches rust byte for byte across {len(rust)} sequences")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
