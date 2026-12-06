"""Generates the HTML5 entity table module for zMark.

Reads tools/data/entities.json (WHATWG full entity list, see README) and
writes crates/zmark-core/src/inline/entity_table.rs: the named references
with names stored without the leading ampersand and trailing semicolon,
sorted for binary search and packed into one string, with their
replacement texts packed the same way.

Run from the repository root: python3 tools/gen_entities.py
"""

import json
import os
import subprocess

HERE = os.path.dirname(os.path.abspath(__file__))
DATA = os.path.join(HERE, "data", "entities.json")
OUT = os.path.join(
    HERE, "..", "crates", "zmark-core", "src", "inline", "entity_table.rs"
)

with open(DATA) as f:
    data = json.load(f)

table = {}
for key, value in data.items():
    name = key[1:]
    if name.endswith(";"):
        name = name[:-1]
    table[name] = value["codepoints"]

# Bytewise order, the order Rust compares `str`s in.
names = sorted(table, key=lambda name: name.encode("utf-8"))

def rust_literal(text):
    """`text` as a Rust string literal, non-ASCII and quotes escaped."""
    out = []
    for ch in text:
        if ch in '"\\':
            out.append("\\" + ch)
        elif 0x20 <= ord(ch) < 0x7F:
            out.append(ch)
        else:
            out.append(f"\\u{{{ord(ch):x}}}")
    return '"' + "".join(out) + '"'


values = ["".join(chr(cp) for cp in table[name]) for name in names]
name_ends, value_ends = [], []
name_total = value_total = 0
for name, value in zip(names, values):
    name_total += len(name)
    value_total += len(value.encode("utf-8"))
    name_ends.append(name_total)
    value_ends.append(value_total)
# The offsets are u16: both blobs must stay under 64 KiB.
assert name_total < 1 << 16 and value_total < 1 << 16

lines = [
    "//! The HTML5 named character references, generated from the vendored",
    "//! WHATWG `entities.json` (see `tools/README.md`). Regenerate with",
    "//! `python3 tools/gen_entities.py`; do not edit by hand.",
    "//!",
    "//! The names and their replacement texts are each packed into one",
    "//! string, with the end offset of every entry in a parallel table:",
    "//! a quarter of the size of a table of string slices, which matters",
    "//! in the WebAssembly module (decision 0068).",
    "",
    f"/// The number of entities.",
    f"pub(crate) const ENTITY_COUNT: usize = {len(names)};",
    "",
    "/// The entity names, without the leading ampersand and trailing",
    "/// semicolon, sorted (bytewise) for binary search and concatenated.",
    "pub(crate) static ENTITY_NAMES: &str = concat!(",
]
for name in names:
    lines.append(f"    {rust_literal(name)},")
lines.append(");")
lines.append("")
lines.append("/// Where each name ends in `ENTITY_NAMES`; it starts where the")
lines.append("/// previous one ends.")
lines.append(f"pub(crate) static ENTITY_NAME_ENDS: [u16; {len(names)}] = [")
for chunk in range(0, len(names), 12):
    lines.append("    " + ", ".join(str(end) for end in name_ends[chunk:chunk + 12]) + ",")
lines.append("];")
lines.append("")
lines.append("/// Each entity's replacement text, in the order of the names, concatenated.")
lines.append("pub(crate) static ENTITY_VALUES: &str = concat!(")
for name, value in zip(names, values):
    lines.append(f"    {rust_literal(value)}, // {name}")
lines.append(");")
lines.append("")
lines.append("/// Where each replacement text ends in `ENTITY_VALUES`.")
lines.append(f"pub(crate) static ENTITY_VALUE_ENDS: [u16; {len(names)}] = [")
for chunk in range(0, len(names), 12):
    lines.append("    " + ", ".join(str(end) for end in value_ends[chunk:chunk + 12]) + ",")
lines.append("];")

with open(OUT, "w") as f:
    f.write("\n".join(lines) + "\n")
# rustfmt lays the offset tables out; `cargo fmt --check` then agrees.
subprocess.run(["rustfmt", "--edition", "2024", OUT], check=True)

print(f"{len(names)} entities")
