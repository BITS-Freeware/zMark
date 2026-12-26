#!/usr/bin/env python3
"""Check iai-callgrind instruction counts against the checked-in baseline.

Usage: check_iai.py [--strict] [--require-case NAME]... <iai-output-file> [baseline-file]

Reads the output of `cargo bench -p zmark-bench --bench iai`, extracts
each benchmark's instruction count, and compares it with
`bench/iai-baseline.txt`. A count above baseline * threshold (default
1.10, overridable with IAI_THRESHOLD) fails; a benchmark missing from
either side fails, so renames and removals cannot slip past the gate.

With `--strict` (used in CI), the check fails closed if the baseline
file is missing, empty, or missing any required benchmark case/lane.
Without `--strict`, a missing baseline file prints counts in local
bootstrap mode so a developer can arm the gate with
`tools/update_iai_baseline.py`.
"""

import argparse
import math
import os
import re
import sys

HEADER = re.compile(r"^\S")
INSTRUCTIONS = re.compile(
    r"^\s+Instructions:\s+([0-9,]+)\s*(?:\|[^|]*)?(?:\([^)]*\))?\s*$"
)
ANSI = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")


def parse(text):
    """Return {benchmark header: instruction count} from iai output.

    Raises ValueError on duplicate observations of the same benchmark header
    so a repeated entry can never silently mask a regression.
    """
    text = ANSI.sub("", text)
    counts = {}
    current = None
    for line in text.splitlines():
        if HEADER.match(line):
            current = line.strip()
        elif current is not None:
            found = INSTRUCTIONS.match(line)
            if found:
                if current in counts:
                    raise ValueError(
                        f"duplicate benchmark observation in iai output: {current!r}"
                    )
                counts[current] = int(found.group(1).replace(",", ""))
    return counts


def parse_baseline(path):
    """Return {benchmark header: count} from the baseline file."""
    counts = {}
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            line = line.rstrip("\n")
            if not line or line.lstrip().startswith("#"):
                continue
            name, sep, number = line.rpartition(" ")
            if not sep or not name:
                raise ValueError(f"malformed baseline line: {line!r}")
            if name in counts:
                raise ValueError(
                    f"duplicate benchmark entry in baseline {path}: {name!r}"
                )
            counts[name] = int(number)
    return counts


def matches_required(required, keys):
    """Match an exact benchmark header or a `module::group::fn` prefix."""
    if required in keys:
        return True
    prefix = required + " "
    return any(k.startswith(prefix) for k in keys)


def build_parser():
    parser = argparse.ArgumentParser(
        description="Check iai-callgrind instruction counts against a baseline."
    )
    parser.add_argument(
        "--strict",
        action="store_true",
        help="Fail closed when the baseline is missing, empty, or lacks required cases.",
    )
    parser.add_argument(
        "--require-case",
        action="append",
        default=[],
        metavar="NAME",
        help="Benchmark header name that must appear in both baseline and run output.",
    )
    parser.add_argument("iai_output", help="Path to captured iai-callgrind output.")
    parser.add_argument(
        "baseline",
        nargs="?",
        default="bench/iai-baseline.txt",
        help="Path to the checked-in baseline file (default: bench/iai-baseline.txt).",
    )
    return parser


def main(argv=None):
    args = build_parser().parse_args(argv)
    with open(args.iai_output, encoding="utf-8") as handle:
        text = handle.read()
    try:
        counts = parse(text)
    except ValueError as err:
        sys.exit(f"FAIL: {err}")
    if not counts:
        sys.exit(
            "no instruction counts found in the iai output (lines containing"
            " 'Instructions': "
            + "; ".join(
                repr(ln.strip()[:80])
                for ln in text.splitlines()
                if "Instructions" in ln
            )[:400]
            + ")"
        )

    baseline_path = args.baseline
    if not os.path.exists(baseline_path):
        if args.strict:
            sys.exit(f"FAIL: strict mode requires baseline file {baseline_path}")
        print("iai baseline does not exist yet; bootstrap mode, counts:")
        for name, count in counts.items():
            print(f"  {name}: {count}")
        print("arm the gate with tools/update_iai_baseline.py")
        return

    try:
        baseline = parse_baseline(baseline_path)
    except ValueError as err:
        sys.exit(f"FAIL: {err}")
    if not baseline:
        sys.exit(f"FAIL: baseline file {baseline_path} contains no benchmark entries")

    raw_threshold = os.environ.get("IAI_THRESHOLD", "1.10")
    try:
        threshold = float(raw_threshold)
    except ValueError as err:
        sys.exit(f"FAIL: invalid IAI_THRESHOLD={raw_threshold!r}: {err}")
    if not math.isfinite(threshold) or threshold <= 0.0:
        sys.exit(f"FAIL: IAI_THRESHOLD must be finite and positive, got {raw_threshold!r}")

    failed = False
    for required in args.require_case:
        if not matches_required(required, baseline):
            print(f"FAIL {required}: required case missing from baseline {baseline_path}")
            failed = True
        if not matches_required(required, counts):
            print(f"FAIL {required}: required case missing from this run")
            failed = True

    for name, count in baseline.items():
        if name not in counts:
            print(f"FAIL {name}: in the baseline but not in this run")
            failed = True
            continue
        limit = count * threshold
        status = "ok" if counts[name] <= limit else "FAIL"
        if status == "FAIL":
            failed = True
        print(
            f"{status} {name}: {counts[name]} instructions"
            f" (baseline {count}, limit {limit:.0f})"
        )
    for name in counts:
        if name not in baseline:
            print(f"FAIL {name}: {counts[name]} instructions, not in the baseline")
            failed = True
    if failed:
        sys.exit(1)


if __name__ == "__main__":
    main()
