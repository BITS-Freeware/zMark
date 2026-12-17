# 0079 — Extensions declare where their hooks can act

## Context

With the GFM extensions registered, the 256 KiB document of decision
0077 took 21.4M instructions where plain CommonMark took 14.4M, and
the document has few tables, strikethroughs, or bare links. Most of
the difference was the engine asking extensions about text they could
do nothing with.

- **Inline triggers.** An extension lists trigger bytes, and the
  inline scan stops at each one and calls the extension's hook. The
  autolink lists `w` (for `www.`) and `:` (for `http://`), and smart
  typography lists `-` and `.`, so the scan stopped at every `w`,
  colon, hyphen, and period of the document, made a text node of what
  came before, called a hook that looked at the next bytes and
  declined, and made a text node of the byte.
- **Block starts.** `try_start` is offered every line the built-in
  block starts did not take, for every registered extension, and a
  parser with extensions could not use the short way for lines of
  paragraph text (decision 0077), since any extension might want any
  line.
- **Trigger order.** Two extensions can list the same byte. The walk
  over their hooks stopped at the first hook, whether or not it took
  the byte, so a later extension on the same byte was never asked when
  the first declined, and when the first did take the byte the others
  were still called, at a position past it.

## Decision

- **`Extension::inline_trigger_follow(byte)`** returns the bytes that
  must come right after a trigger byte for the hook to act. Where the
  text does not go on with them, the hook is not called and the byte
  is literal text, exactly as if the hook had run and declined; the
  scan does not stop there, so the byte does not end the text run it
  is in. The default is no bytes, which calls the hook at every
  occurrence, as before. The autolink declares `ww.` after `w` and
  `//` after `:`; smart typography declares `-` after `-` and `..`
  after `.`.
- **`Extension::block_start_bytes()`** returns the bytes one of which
  must begin a line's content for `try_start` to open or convert a
  block there. The parser builds one table from every extension's
  declaration, a line whose first byte no extension declared takes the
  short way of decision 0077, and each hook is called only on the
  lines it declared. While the innermost open block is an extension's
  own (a table taking its next row), that extension still sees every
  line. The default, `None`, declares nothing, and such a hook is
  called on every line, as before. An extension that starts no blocks
  returns an empty list.
- **Every built-in extension declares its bytes.** Tables declare the
  bytes a delimiter row can begin with, description lists `:` and `~`,
  footnotes `[`, and task lists the bytes a list item or a checkbox
  can begin with. The rest start no blocks and say so. A test fails when a built-in is added without a
  declaration, and another checks that each declared set lets every
  construct of its extension start.
- **Each hook on a trigger byte is asked in turn until one takes
  it.** Extensions are asked in registration order, the first hook
  that moves the cursor ends the walk, and a byte that none took is
  literal text.

## Consequences

Instructions for one parse and render of the 256 KiB document with
the GFM extensions:

| State | Instructions |
|---|---|
| Before | 21.4M |
| Trigger follow bytes | 18.9M |
| Block start bytes | 18.4M |
| With decision 0078 and the email pass's scan | 18.1M |

- The extension API grows by two defaulted methods. An extension that
  declares nothing behaves as before, except for the trigger order:
  an extension that shared a trigger byte with an earlier one and was
  never reached is now asked when the earlier one declines.
- A declaration is a promise. A hook whose declared bytes leave out a
  line it could have started on is not called there, so the
  declaration belongs beside the scanner it describes, and the
  built-ins' test of every construct is the pattern to follow.
- Host extensions in the bindings, WebAssembly components, and
  declarative packages keep the defaults. Their hooks are called
  wherever they were, and a document parsed with one registered does
  not take the short way for lines of text. Deriving the declarations
  for declarative packages, whose scanners the loader can read, is
  open.
- GFM still costs 3.5M instructions over CommonMark on this document.
  The largest parts are the tables (about 1.0M) and the email pass,
  which walks the finished tree for `@` (0.8M).
