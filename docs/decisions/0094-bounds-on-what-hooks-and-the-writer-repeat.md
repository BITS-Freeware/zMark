# 0094 — Bounds on what hooks and the writer repeat

## Context

Decision 0063 asks every surface for time linear in the input. A review
of the code added since M20 searched for inputs that break it: a program
wrote documents from random fragments, repeated them at two sizes, with
every built-in and every conformance package, and measured the parse,
each output, an update, and the writer. It found places where a line, a
bracket or a byte cost not one step but one for each of the others:

- **Containers without a mark on the line.** A block quote costs each of
  its lines a `>`, so the lines pay for their depth. A container fenced
  by its first and last line costs the lines between them nothing: a
  thousand fences around a thousand lines were a million steps.
- **Nested bracket groups.** Each group was offered to the bracket hooks
  with its content, and a group inside another is content twice. A run of
  nested brackets was copied once for each level.
- **The line of a trigger.** A host's or component's trigger hook got the
  whole line each time, so a line of trigger bytes cost its length
  squared.
- **Delimiter runs side by side.** The flanking rule looks past the bytes
  other extensions skip. In `=~=~=~`, with highlight and strikethrough
  on, each run looked past all the others: 128 KiB took 8.5 seconds.
- **Attribute lists.** Each `{...}` list looked again through the blocks
  before it, and through the text it is written in.
- **The writer's line prefixes.** The writer gives each line the markers
  of all its containers. A lazy continuation line has none in the source,
  so many of those under many containers wrote a text as long as the
  product of the two: 40 KB became 100 MB.

The same review gave the parser an extension that answers every hook
from random bytes. It could make the parser panic: `unput` could take
back the text of a delimiter run or bracket that was still open, and a
run scanned from a trigger byte already consumed was as long as what
followed.

## Decision

Where the work repeats for no reason, it is done once:

- The flanking rule remembers the stretch of skipped bytes it last
  walked, and crosses it in one step.
- Attribute lists attach in one pass over each parent.
- Unwrapping the spans that may not cross lines is one pass over the
  tree.

Where the work grows by what the input asks for, it has a bound, set
where no document people write comes near:

- **100 unmarked containers.** Once a line has passed through a hundred
  extension containers without taking any of it, it opens no more. The
  marker stays text, as it does past the nesting limit.
- **Bracket groups up to sixteen times the text, and 4 KiB.** A block's
  text may reach the bracket hooks as the content of nested groups that
  many times over. A group past that reads as one whose content is not
  plain text, which the hooks already have to expect.
- **4 KiB of line on each side of a trigger** for a host's or
  component's trigger hook. A Rust extension borrows the line and sees
  all of it.
- **Line prefixes of eight times the source, and 64 KiB.** Past that the
  writer leaves lines that mean the same without their prefix as bare as
  the source had them: lazy continuation lines, blank lines, and
  consecutive definitions.

A hook can also ask for what makes no sense:

- `unput` stops at a delimiter run or bracket that may still match.
- `scan_run` and `scan_one` give an empty run when the hook has already
  taken the trigger byte.
- `convert_paragraph` rounds a count to a character, and a span from an
  extension stays inside its text.

## Consequences

- The limits are part of the extension guide and, for packages, of the
  format.
- `hostile_hooks.rs` runs 20,000 rounds of an extension that misuses
  every hook on each test run; 600,000 ran clean when it was written.
  The pathological suites have a family for each finding.
- A CommonMark document renders as before at any depth: none of the
  bounds applies without an extension, except the writer's, whose output
  still parses to the same document.

## Amendments

- **What a trigger hook can count on (2026-12-27).** The 4 KiB above is
  a ceiling. A host that scans its line needs a floor too, and an
  adopter measured one: between 2 and 4 KiB on each side. That floor
  is now part of the 1.0 promise. A host's hook sees the whole line
  when the line is 4 KiB or shorter, and otherwise a window that moves
  in 2 KiB steps, so the triggers near one another share one window and
  one line id. Such a window always holds every whole character within
  2 KiB of the trigger byte on each side, up to the line's ends. A
  component's hook keeps every whole character within 4 KiB on each
  side. The extension guide and each binding's documentation say so,
  and a unit test of the window holds both bounds where the window
  moves.
