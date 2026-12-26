#!/usr/bin/env python3
"""Generates crates/zmark-ext/src/fold_u16.rs from tools/data/CaseFolding-16.0.0.txt.

Encodes Unicode 16.0.0 default full case folding (status C and F) as a
compact run-length table plus a single contiguous UTF-8 string for
multi-scalar targets, so WebAssembly builds emit one contiguous data
segment with zero sparse segments and zero dependence on std::char's
toolchain Unicode version.

Run from the repository root:
    python3 tools/gen_fold_u16.py
    python3 tools/gen_fold_u16.py --check
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "tools" / "data" / "CaseFolding-16.0.0.txt"
OUT = ROOT / "crates" / "zmark-ext" / "src" / "fold_u16.rs"

DELTA_MASK = 0x3F_FFFF
DELTA_MIN = -(1 << 21)
DELTA_MAX = (1 << 21) - 1
MAX_RUN_COUNT = 255


def parse_case_folding(text: str) -> tuple[list[tuple[int, int]], list[tuple[int, str]]]:
    """Parse status C and F entries into sorted single-scalar and multi-scalar lists."""
    single: list[tuple[int, int]] = []
    multi: list[tuple[int, str]] = []
    for raw_line in text.splitlines():
        line = raw_line.split("#", 1)[0].strip()
        if not line:
            continue
        fields = [part.strip() for part in line.split(";")]
        if len(fields) < 3:
            raise ValueError(f"malformed CaseFolding line: {raw_line!r}")
        cp_hex, status, mapping_hex = fields[0], fields[1], fields[2]
        if status not in ("C", "F"):
            continue
        cp = int(cp_hex, 16)
        targets = [int(tok, 16) for tok in mapping_hex.split()]
        if len(targets) == 1:
            single.append((cp, targets[0] - cp))
        else:
            multi.append((cp, "".join(chr(t) for t in targets)))
    single.sort()
    multi.sort()
    return single, multi


def pack_runs(single: list[tuple[int, int]]) -> list[int]:
    """Compress sorted non-ASCII (codepoint, delta) pairs into disjoint packed u64 runs."""
    non_ascii = [(cp, delta) for cp, delta in single if cp >= 0x80]
    runs: list[int] = []
    i = 0
    n = len(non_ascii)
    prev_end = -1
    while i < n:
        cp0, delta = non_ascii[i]
        if not (0x80 <= cp0 <= 0x10FFFF):
            raise ValueError(f"codepoint out of range: {cp0:#x}")
        if not (DELTA_MIN <= delta <= DELTA_MAX):
            raise ValueError(f"delta out of signed 22-bit range: {delta}")
        c1 = 1
        while (
            i + c1 < n
            and c1 < MAX_RUN_COUNT
            and non_ascii[i + c1] == (cp0 + c1, delta)
        ):
            c1 += 1
        c2 = 1
        while (
            i + c2 < n
            and c2 < MAX_RUN_COUNT
            and non_ascii[i + c2] == (cp0 + 2 * c2, delta)
        ):
            c2 += 1
        if c2 > c1:
            count, step2 = c2, 1
            step = 2
        else:
            count, step2 = c1, 0
            step = 1
        if cp0 <= prev_end:
            raise ValueError(f"overlapping runs at U+{cp0:04X}")
        prev_end = cp0 + (count - 1) * step
        packed = (cp0 << 43) | (count << 35) | (step2 << 34) | (delta & DELTA_MASK)
        runs.append(packed)
        i += count
    return runs


def pack_multi(multi: list[tuple[int, str]]) -> tuple[str, list[int]]:
    """Pack multi-scalar fold targets into one UTF-8 string and sorted u32 keys."""
    chunks: list[str] = []
    keys: list[int] = []
    offset = 0
    for cp, folded in multi:
        encoded = folded.encode("utf-8")
        length = len(encoded)
        if cp > 0x3FFFF:
            raise ValueError(f"multi-scalar codepoint exceeds 18-bit key: U+{cp:04X}")
        if offset >= 1024:
            raise ValueError(f"multi-scalar offset exceeds 10-bit field: {offset}")
        if not (1 <= length <= 15):
            raise ValueError(f"multi-scalar length exceeds 4-bit field: {length}")
        chunks.append(folded)
        keys.append((cp << 14) | (offset << 4) | length)
        offset += length
    return "".join(chunks), keys


def fold_scalar_from_tables(
    cp: int, runs: list[int], multi_data: bytes, multi_keys: list[int]
) -> str:
    """Reference decoder matching the emitted Rust logic."""
    if cp < 0x80:
        return chr(cp).lower()
    lo, hi = 0, len(runs)
    while lo < hi:
        mid = (lo + hi) // 2
        if (runs[mid] >> 43) <= cp:
            lo = mid + 1
        else:
            hi = mid
    if lo > 0:
        entry = runs[lo - 1]
        start = entry >> 43
        count = (entry >> 35) & 0xFF
        step = 2 if ((entry >> 34) & 1) else 1
        off = cp - start
        if off < count * step and (step == 1 or (off & 1) == 0):
            raw_d = entry & DELTA_MASK
            delta = raw_d - (1 << 22) if (raw_d & (1 << 21)) else raw_d
            return chr(cp + delta)
    lo, hi = 0, len(multi_keys)
    while lo < hi:
        mid = (lo + hi) // 2
        key_cp = multi_keys[mid] >> 14
        if key_cp < cp:
            lo = mid + 1
        elif key_cp > cp:
            hi = mid
        else:
            k = multi_keys[mid]
            off = (k >> 4) & 0x3FF
            length = k & 0xF
            return multi_data[off : off + length].decode("utf-8")
    return chr(cp)


def verify_all_scalars(
    single: list[tuple[int, int]],
    multi: list[tuple[int, str]],
    runs: list[int],
    multi_data: str,
    multi_keys: list[int],
) -> None:
    """Verify exact equivalence across all 1,112,064 Unicode scalar values."""
    expected: dict[int, str] = {}
    for cp, delta in single:
        expected[cp] = chr(cp + delta)
    for cp, folded in multi:
        expected[cp] = folded
    multi_bytes = multi_data.encode("utf-8")
    checked = 0
    for cp in range(0x110000):
        if 0xD800 <= cp <= 0xDFFF:
            continue
        got = fold_scalar_from_tables(cp, runs, multi_bytes, multi_keys)
        want = expected.get(cp, chr(cp))
        if got != want:
            raise AssertionError(
                f"mismatch at U+{cp:04X}: got {got!r}, expected {want!r}"
            )
        checked += 1
    if checked != 1_112_064:
        raise AssertionError(f"expected 1,112,064 scalars, checked {checked}")


def render_rust(runs: list[int], multi_data: str, multi_keys: list[int]) -> str:
    escaped_multi = multi_data.replace("\\", "\\\\").replace('"', '\\"')
    lines = [
        "//! Unicode 16.0.0 default full case folding (status `C` and `F`).",
        "//!",
        "//! Generated from `tools/data/CaseFolding-16.0.0.txt` by",
        "//! `python3 tools/gen_fold_u16.py`. Do not edit by hand.",
        "//!",
        "//! Unicode data copyright © 1991-2024 Unicode, Inc., distributed under",
        "//! the Unicode License v3 (`Unicode-3.0`; see `LICENSE-UNICODE` and",
        "//! `tools/data/UNICODE-LICENSE-V3.txt`).",
        "",
        "/// Disjoint single-scalar runs sorted by `start`:",
        "/// `(start << 43) | (count << 35) | (step2 << 34) | (delta & 0x3F_FFFF)`.",
        f"static RUNS: [u64; {len(runs)}] = [",
    ]
    for entry in runs:
        lines.append(f"    0x{entry:016x},")
    lines.append("];")
    lines.append("")
    lines.append("/// Contiguous UTF-8 payload for multi-scalar fold targets.")
    lines.append(f'static MULTI_DATA: &str = "{escaped_multi}";')
    lines.append("")
    lines.append("/// Sorted multi-scalar lookup keys: `(cp << 14) | (off << 4) | len`.")
    lines.append(f"static MULTI_KEYS: [u32; {len(multi_keys)}] = [")
    for i in range(0, len(multi_keys), 8):
        row = ", ".join(f"0x{key:08x}" for key in multi_keys[i : i + 8])
        lines.append(f"    {row},")
    lines.append("];")
    lines.append("")
    lines.append(
        "/// Applies Unicode 16.0.0 default full case folding (status `C` and `F`)"
    )
    lines.append("/// to `input`, independent of the toolchain's `std::char` Unicode version.")
    lines.append("#[doc(hidden)]")
    lines.append("pub fn case_fold_str(input: &str) -> String {")
    lines.append("    let mut out = String::with_capacity(input.len());")
    lines.append("    for ch in input.chars() {")
    lines.append("        let cp = ch as u32;")
    lines.append("        if cp < 0x80 {")
    lines.append("            out.push((cp as u8).to_ascii_lowercase() as char);")
    lines.append("            continue;")
    lines.append("        }")
    lines.append("        if let Some(mapped) = fold_non_ascii(cp) {")
    lines.append("            match mapped {")
    lines.append("                Folded::Char(c) => out.push(c),")
    lines.append("                Folded::Str(s) => out.push_str(s),")
    lines.append("            }")
    lines.append("        } else {")
    lines.append("            out.push(ch);")
    lines.append("        }")
    lines.append("    }")
    lines.append("    out")
    lines.append("}")
    lines.append("")
    lines.append("enum Folded {")
    lines.append("    Char(char),")
    lines.append("    Str(&'static str),")
    lines.append("}")
    lines.append("")
    lines.append("#[cold]")
    lines.append("#[inline(never)]")
    lines.append("fn fold_non_ascii(cp: u32) -> Option<Folded> {")
    lines.append("    let mut lo = 0usize;")
    lines.append("    let mut hi = RUNS.len();")
    lines.append("    while lo < hi {")
    lines.append("        let mid = lo + (hi - lo) / 2;")
    lines.append("        if (RUNS[mid] >> 43) as u32 <= cp {")
    lines.append("            lo = mid + 1;")
    lines.append("        } else {")
    lines.append("            hi = mid;")
    lines.append("        }")
    lines.append("    }")
    lines.append("    if lo > 0 {")
    lines.append("        let e = RUNS[lo - 1];")
    lines.append("        let start = (e >> 43) as u32;")
    lines.append("        let count = ((e >> 35) & 0xFF) as u32;")
    lines.append("        let step = if ((e >> 34) & 1) != 0 { 2u32 } else { 1u32 };")
    lines.append("        let off = cp - start;")
    lines.append("        if off < count * step && (step == 1 || (off & 1) == 0) {")
    lines.append("            let raw_d = (e & 0x3F_FFFF) as i32;")
    lines.append("            let delta = (raw_d << 10) >> 10;")
    lines.append("            let mapped = (cp as i32 + delta) as u32;")
    lines.append("            return char::from_u32(mapped).map(Folded::Char);")
    lines.append("        }")
    lines.append("    }")
    lines.append("    let mut lo = 0usize;")
    lines.append("    let mut hi = MULTI_KEYS.len();")
    lines.append("    while lo < hi {")
    lines.append("        let mid = lo + (hi - lo) / 2;")
    lines.append("        let key_cp = MULTI_KEYS[mid] >> 14;")
    lines.append("        if key_cp < cp {")
    lines.append("            lo = mid + 1;")
    lines.append("        } else if key_cp > cp {")
    lines.append("            hi = mid;")
    lines.append("        } else {")
    lines.append("            let k = MULTI_KEYS[mid];")
    lines.append("            let off = ((k >> 4) & 0x3FF) as usize;")
    lines.append("            let len = (k & 0xF) as usize;")
    lines.append("            return MULTI_DATA.get(off..off + len).map(Folded::Str);")
    lines.append("        }")
    lines.append("    }")
    lines.append("    None")
    lines.append("}")
    lines.append("")
    return "\n".join(lines)


def generate(src: Path = SRC) -> str:
    single, multi = parse_case_folding(src.read_text(encoding="utf-8"))
    runs = pack_runs(single)
    multi_data, multi_keys = pack_multi(multi)
    verify_all_scalars(single, multi, runs, multi_data, multi_keys)
    return render_rust(runs, multi_data, multi_keys)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--check",
        action="store_true",
        help="fail if the checked-in Rust table differs from the generated output",
    )
    args = parser.parse_args(argv)
    rendered = generate()
    if args.check:
        if not OUT.is_file() or OUT.read_text(encoding="utf-8") != rendered:
            print(
                f"{OUT.relative_to(ROOT)} is stale; regenerate with: "
                "python3 tools/gen_fold_u16.py",
                file=sys.stderr,
            )
            return 1
        return 0
    OUT.write_text(rendered, encoding="utf-8")
    print(f"wrote {OUT.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
