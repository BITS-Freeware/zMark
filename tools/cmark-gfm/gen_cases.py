#!/usr/bin/env python3
"""Writes the cmark-gfm differential corpus (M20).

Each case is a Markdown input and the HTML cmark-gfm renders for it
with the GFM extensions on, the way zMark renders it with its `gfm`
bundle: tables, strikethrough, autolink, task lists and the tag filter,
raw HTML allowed. A quarter of the generated cases also turn on
footnotes. The inputs are

- documents generated from a GFM vocabulary by a fixed-seed generator,
  as the core's differential against cmark does,
- documents built line by line from container prefixes, indentation
  and line contents, which reach the block parser's list, quote and
  blank-line rules that token soup rarely does (decision 0071), and
- the fuzz seed corpora of the `to_html`, `parse_document` and
  `round_trip` targets, which hold the inputs the fuzzer found
  interesting.

The corpus is checked in, so the test needs neither Python nor
cmark-gfm. Regenerate it after changing the vocabulary or bumping
cmarkgfm (pinned in requirements.txt), and review the difference list
in the same change:

    python3 -m venv .venv
    .venv/bin/pip install -r tools/cmark-gfm/requirements.txt
    .venv/bin/python tools/cmark-gfm/gen_cases.py

`triage.py`, beside this file, proposes the causes of any new
difference.
"""
import json
import pathlib

import cmarkgfm
from cmarkgfm.cmark import Options

ROOT = pathlib.Path(__file__).resolve().parents[2]
OUT = ROOT / "tests" / "cmark-gfm" / "cases.jsonl"

GFM = ["table", "strikethrough", "autolink", "tagfilter", "tasklist"]

# Tokens that exercise the GFM extensions and their interplay with the
# core's blocks and inlines.
TOKENS = [
    # Core block structure.
    "# ", "## ", ">", "> ", "- ", "* ", "+ ", "1. ", "2) ", "    ", "\t",
    "```", "~~~", "\n", "\n\n", " ", "  ", "---", "===", "***",
    # Core inlines.
    "a", "b", "foo", "bar", "*", "**", "_", "__", "`", "``", "[", "]",
    "[a]", "[a]: /u", "(/u)", "![a](/i)", "\\", "&amp;", "&", "<", ">",
    "<b>", "</b>", "<!--", "-->", "\"", "'", ".", ":", "0", "1",
    "é", "中", "́",
    # Tables.
    "|", "| a | b |\n", "|---|---|\n", "| --- |\n", "|:--|--:|:-:|\n",
    "| c | d |\n", "a | b\n", "-|-\n", "\\|", "| `x|y` |", "||",
    # Strikethrough.
    "~", "~~", "~~x~~", "~~~~", "~a~",
    # Autolinks.
    "www.", "www.example.com", "www.example.com/a?b=c&d", "http://",
    "https://example.com", "https://example.com/(x)", "ftp://x.y",
    "alice@example.com", "a.b-c_d@e.f", "mailto:x@y.z", "xmpp:x@y.z/r",
    "www.x.com)", "www.x.com.", "www.x.com&amp;",
    # Task lists.
    "- [ ] ", "- [x] ", "- [X] ", "* [ ]", "1. [x] ", "[ ]", "[x]",
    # The tag filter.
    "<script>", "</script>", "<style>", "<textarea>", "<xmp>",
    "<iframe>", "<noembed>", "<noframes>", "<plaintext>", "<title>",
    # Footnotes.
    "[^1]", "[^a]", "[^1]: ", "[^a]: note\n", "[^]",
]

# Line-structured documents: each line is an indentation or container
# prefix, a line content and a line ending.
PREFIXES = [
    "", "", " ", "  ", "   ", "    ", "     ", "      ", "\t", "\t\t", " \t",
    "  \t", "> ", ">", "> > ", "- ", "1. ", "  - ", "   1. ", "- - ", ">\t", "-\t",
]
CONTENTS = [
    "- a", "1. a", "* a", "```", "```x", "~~~", "x", "x", "", "", "  ", "    ",
    "\t", "> a", ">", "<div>", "</div>", "<!--", "-->", "# h", "---", "===",
    "a\\", "[a]: /u", "* * *", "-", "1.", "+", "a  ", "`a", "b`", "<?", "?>",
    "\tb", "    b", "| a | b |", "|---|---|", "- [ ] a", "~~a~~", "www.a.b",
]
ENDINGS = ["\n", "\n", "\n", "\r\n", "\n\n"]

SEED = 0x474D46  # "GMF"
STRUCTURED_SEED = 0x4C494E45  # "LINE"
MASK = (1 << 64) - 1


class Rng:
    """The core differential's xorshift64* generator."""

    def __init__(self, seed):
        self.state = seed

    def next(self):
        x = self.state
        x ^= x >> 12
        x ^= (x << 25) & MASK
        x ^= x >> 27
        self.state = x
        return (x * 0x2545F4914F6CDD1D) & MASK

    def below(self, n):
        return self.next() % n


def render(text, footnotes):
    options = Options.CMARK_OPT_UNSAFE
    if footnotes:
        options |= Options.CMARK_OPT_FOOTNOTES
    return cmarkgfm.markdown_to_html_with_extensions(text, options=options, extensions=GFM)


def case(name, text, footnotes):
    return {
        "name": name,
        "options": ["gfm", "footnotes"] if footnotes else ["gfm"],
        "input": text,
        "html": render(text, footnotes),
    }


def main():
    cases = []
    rng = Rng(SEED)
    for index in range(2000):
        count = 1 + rng.below(40)
        text = "".join(TOKENS[rng.below(len(TOKENS))] for _ in range(count))
        cases.append(case(f"generated {index + 1}", text, index % 4 == 3))
    rng = Rng(STRUCTURED_SEED)
    for index in range(1000):
        lines = 2 + rng.below(8)
        text = "".join(
            PREFIXES[rng.below(len(PREFIXES))]
            + CONTENTS[rng.below(len(CONTENTS))]
            + ENDINGS[rng.below(len(ENDINGS))]
            for _ in range(lines)
        )
        cases.append(case(f"structured {index + 1}", text, False))
    for target in ["to_html", "parse_document", "round_trip"]:
        seeds = sorted((ROOT / "fuzz" / "seeds" / target).iterdir())
        for path in seeds:
            data = path.read_bytes()
            if target == "round_trip":
                # The first byte picks the extension set; the rest is
                # the document.
                data = data[1:]
            text = data.decode("utf-8", errors="replace")
            cases.append(case(f"fuzz {target} {path.name[:12]}", text, False))
    with OUT.open("w", encoding="utf-8", newline="\n") as out:
        for entry in cases:
            out.write(json.dumps(entry, ensure_ascii=False) + "\n")
    print(f"{len(cases)} cases -> {OUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
