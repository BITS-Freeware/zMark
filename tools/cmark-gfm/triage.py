"""Finds the causes of each difference between zMark and cmark-gfm.

The differential test (crates/zmark-ext/tests/cmark_gfm.rs) fails on a
difference that tests/cmark-gfm/differences.json does not list. This
tool proposes the entry for each one. For every differing case it
shrinks the input to a minimal one that still differs, names the cause
from the rules below, removes that cause from the case (by rewriting
the input, or by normalizing both outputs), and repeats until the two
renderers agree. A case can differ for several reasons, so it can get
several groups.

The rules only propose. Check every new cause by hand against the
specifications (CommonMark 0.31.2, the GFM specification) and against
cmark 0.31.2 before listing it, and never list a zMark bug: fix it.

Usage, from the repository root, with cmarkgfm installed from
requirements.txt and zMark's CLI built (cargo build --release -p
zmark-cli):

    python3 tools/cmark-gfm/triage.py            # every differing case
    python3 tools/cmark-gfm/triage.py NAME ...   # only these cases

Set CMARK to a cmark 0.31.2 binary to have cases the rules cannot name
checked against it: a case where zMark and cmark 0.31.2 agree on the
core, and no extension changes either output, differs only in
cmark-gfm's older core.
"""

import json
import os
import re
import resource
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CASES = ROOT / "tests" / "cmark-gfm" / "cases.jsonl"
ZMARK = ROOT / "target" / "release" / "zmark"
CMARK = os.environ.get("CMARK")
WORKER = r"""
import json, sys, cmarkgfm
from cmarkgfm.cmark import Options
for line in sys.stdin:
    case = json.loads(line)
    options = Options.CMARK_OPT_UNSAFE
    if "footnotes" in case["options"]:
        options |= Options.CMARK_OPT_FOOTNOTES
    html = cmarkgfm.markdown_to_html_with_extensions(
        case["input"], options=options,
        extensions=["table", "strikethrough", "autolink", "tagfilter", "tasklist"])
    print(json.dumps(html), flush=True)
"""


class CmarkGfm:
    """cmark-gfm in a child process: on fuzzed input it can abort or
    allocate gigabytes, so the child runs under a memory cap and is
    restarted when it dies. A dead render counts as no difference."""

    def __init__(self):
        self.child = None

    def _start(self):
        cap = 2_000_000_000
        self.child = subprocess.Popen(
            [sys.executable, "-c", WORKER], stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True,
            preexec_fn=lambda: resource.setrlimit(resource.RLIMIT_AS, (cap, cap)))

    def render(self, text, options):
        if self.child is None or self.child.poll() is not None:
            self._start()
        try:
            self.child.stdin.write(json.dumps({"input": text, "options": options}) + "\n")
            self.child.stdin.flush()
            line = self.child.stdout.readline()
            if not line:
                raise BrokenPipeError
            return json.loads(line)
        except (BrokenPipeError, OSError, ValueError):
            self.child.kill()
            self.child = None
            return None


GFM = CmarkGfm()
SCRATCH = tempfile.mkdtemp()


def zmark(text, options):
    path = Path(SCRATCH) / "case.md"
    path.write_bytes(text.encode())
    args = [str(ZMARK), "render"]
    for name in options:
        args += ["--builtin", name]
    out = subprocess.run(args + [str(path)], capture_output=True, check=True).stdout.decode()
    # The CLI ends its output with a line ending of its own.
    return out[:-1] if out.endswith("\n") else out


def cmark(text):
    return subprocess.run([CMARK, "--unsafe"], input=text.encode(), capture_output=True).stdout.decode()


def collapse_strong(html):
    """cmark-gfm's renderer writes no tags for a strong directly inside
    a strong."""
    out, stack = [], []
    for token in re.split(r"(<[^>]*>)", html):
        tag = re.match(r"<(/?)([a-z0-9]+)", token)
        if tag and not token.endswith("/>") and tag.group(2) not in ("br", "hr", "img", "input"):
            if not tag.group(1):
                skip = tag.group(2) == "strong" and bool(stack) and stack[-1][0] == "strong"
                stack.append((tag.group(2), skip))
                if skip:
                    continue
            elif stack and stack.pop()[1]:
                continue
        out.append(token)
    return "".join(out)


FILTERED = re.compile(
    r"&lt;(?=/?(?:title|textarea|style|xmp|iframe|noembed|noframes|script|plaintext)[\s/>])", re.I)


def unfilter(html):
    return FILTERED.sub("<", html)


EMPHASIS = re.compile(r"</?(?:em|strong)>|[*_]")


def no_emphasis(html):
    """Both outputs with every emphasis tag and delimiter character
    taken out: what is left must agree when only the choice of opener
    differs."""
    return EMPHASIS.sub("", html)


def no_title(html):
    return html.replace(' title=""', "")


def no_titles(html):
    return re.sub(r' title="[^"]*"', "", html)


def drops_a_title(text, options):
    """Whether zMark found a definition whose title had text after it."""
    path = Path(SCRATCH) / "case.md"
    path.write_bytes(text.encode())
    args = [str(ZMARK), "render", "--format", "json"]
    for name in options:
        args += ["--builtin", name]
    tree = subprocess.run(args + [str(path)], capture_output=True, check=True).stdout.decode()
    return '"titled":false' in tree


def unbalance_free(text):
    """The input with every link destination that leaves a `(` open
    taken apart: its parentheses become braces, the one that opens an
    inline link's destination included, so neither renderer sees a
    link there. A destination starts after `](` or after a definition's
    `]:`, past spaces, tabs and one line ending, and runs to whitespace
    or a `)` that closes nothing, as cmark-gfm scans it. Taking one
    apart can unbalance another, so it repeats until nothing changes."""
    while True:
        fixed = _unbalance_free_once(text)
        if fixed == text:
            return text
        text = fixed


def _unbalance_free_once(text):
    out = list(text)
    starts = [(m.start() + 1, m.end()) for m in re.finditer(r"\]\(", text)]
    starts += [(None, m.end()) for m in re.finditer(r"\]:", text)]
    for opener, at in starts:
        i = at
        while i < len(text) and text[i] in " \t":
            i += 1
        if i < len(text) and text[i] == "\n":
            i += 1
            while i < len(text) and text[i] in " \t":
                i += 1
        if i < len(text) and text[i] == "<":
            continue
        depth, opens = 0, []
        while i < len(text) and text[i] not in " \t\n\r\v\f":
            if text[i] == "\\" and i + 1 < len(text):
                i += 2
                continue
            if text[i] == "(":
                depth += 1
                opens.append(i)
            elif text[i] == ")":
                if depth == 0:
                    break
                depth -= 1
            i += 1
        if depth > 0:
            for j in opens + ([opener] if opener is not None else []):
                out[j] = "{"
    return "".join(out)


# Each rule: (group, kind, test on the minimal input, fix). An "input"
# fix rewrites the case's input so the cause is gone; an "output" fix
# normalizes both outputs. The groups match differences.json.
RULES = [
    ("tagfilter-inline", "output", lambda m, o: unfilter(zmark(m, o)) == unfilter(GFM.render(m, o) or ""), unfilter),
    ("vt-ff", "input", lambda m, o: bool(re.search(r"[\x0b\x0c]", m)) and not re.search("[\x00�]", m),
     lambda s: s.replace("\x0b", "v").replace("\x0c", "v")),
    ("strong-in-strong", "output", lambda m, o: collapse_strong(zmark(m, o)) == GFM.render(m, o), collapse_strong),
    ("empty-title", "output", lambda m, o: no_title(zmark(m, o)) == GFM.render(m, o), no_title),
    ("definition-title", "output", lambda m, o: drops_a_title(m, o)
     and no_titles(zmark(m, o)) == no_titles(GFM.render(m, o) or ""), no_titles),
    ("html-type4", "input", lambda m, o: bool(re.search(r"<![A-Za-z]", m)),
     lambda s: re.sub(r"<!([A-Za-z])", r"<!-\1", s)),
    ("paren-destination", "input", lambda m, o: bool(re.search(r"\]:\s*\S*\(|\]\([^)\s]*\(", m)),
     unbalance_free),
    ("numeric-ref", "input", lambda m, o: bool(re.search(r"&#\d{8,}", m)), lambda s: re.sub(r"&#0+", "&#", s)),
    ("email-restart", "input", lambda m, o: m.count("@") >= 2,
     lambda s: re.sub(r"@(?=[A-Za-z0-9._/+-]*@)", "#", s)),
    ("footnote-empty", "stop", lambda m, o: "[^" in m and "footnotes" in o, None),
    ("footnote-syntax-off", "input", lambda m, o: "[^" in m and "footnotes" not in o,
     lambda s: s.replace("[^", "[")),
    # Only ASCII without NUL (which becomes U+FFFD), where the flanking
    # rules did not change after 0.29.
    ("emphasis-search", "output", lambda m, o: m.isascii() and "\x00" not in m and bool(re.search(r"[*_]", m))
     and no_emphasis(zmark(m, o)) == no_emphasis(GFM.render(m, o) or ""), no_emphasis),
    ("symbol-punct", "input", lambda m, o: bool(re.search("[\x00�]", m)),
     lambda s: re.sub("[\x00�]", "§", s)),
]


def shrink(text, still_differs):
    """Delta debugging: drops ever smaller chunks while the case still
    differs."""
    chunks = 2
    while len(text) >= 2:
        size = max(1, len(text) // chunks)
        for start in range(0, len(text), size):
            candidate = text[:start] + text[start + size:]
            if candidate and still_differs(candidate):
                text = candidate
                chunks = max(chunks - 1, 2)
                break
        else:
            if size == 1:
                break
            chunks = min(len(text), chunks * 2)
    return text


def causes_of(case):
    text, options = case["input"], case["options"]
    fixes, rewrites, causes = [], [], []

    def differs(candidate):
        theirs = GFM.render(candidate, options)
        if theirs is None:
            return False
        ours = zmark(candidate, options)
        for fix in fixes:
            ours, theirs = fix(ours), fix(theirs)
        return ours != theirs

    while differs(text):
        # A pattern the case's input does not hold is one the shrinking
        # made up; never stop on it.
        absent = [test for _, kind, test, fix in RULES if kind == "input" and fix(text) == text]
        minimal = shrink(text, lambda c: differs(c) and not any(test(c, options) for test in absent))
        rule = next((r for r in RULES if r[0] not in causes and r[2](minimal, options)), None)
        if rule is None:
            if CMARK and zmark(text, options) == zmark(text, []) == cmark(text):
                causes.append("older-core?")
            else:
                causes.append("unknown: " + json.dumps(minimal))
            break
        causes.append(rule[0])
        if rule[1] == "stop":
            break
        if rule[1] == "input":
            # One rewrite can bring back a cause an earlier one removed
            # (a `v` for a form feed can extend a destination), so all
            # of them run again until the input settles.
            rewrites.append(rule[3])
            while True:
                rewritten = text
                for rewrite in rewrites:
                    rewritten = rewrite(rewritten)
                if rewritten == text:
                    break
                text = rewritten
        else:
            fixes.append(rule[3])
    return causes


def main():
    names = set(sys.argv[1:])
    for line in CASES.read_text().splitlines():
        case = json.loads(line)
        if names and case["name"] not in names:
            continue
        if zmark(case["input"], case["options"]) == case["html"]:
            continue
        causes = causes_of(case)
        print(json.dumps({case["name"]: causes[0] if len(causes) == 1 else causes}), flush=True)


if __name__ == "__main__":
    main()
