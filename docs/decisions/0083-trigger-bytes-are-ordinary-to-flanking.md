# 0083 — Trigger bytes are ordinary characters to the flanking rules

## Context

The emphasis flanking rules look at the characters on each side of a
delimiter run. cmark-gfm steps over the special characters of an
emphasis-like extension when it looks: with strikethrough on, the
closer in `*a~~b~~*c` sees `b`, not `~`. zMark copied this through
`Extension::inline_skip_bytes`, and made every extension's trigger
bytes skip bytes by default.

The first adopter's re-test of decision 0082 found what that default
does to an extension whose triggers are not delimiters. A host
extension triggering on `^` and `$`, for inline notes and math, that
declined a byte left `_a ^_ b` as literal text, where CommonMark and
zMark with no extension make `a ^` emphasis. The closer stepped over
the `^` to the space before it, so it was not right-flanking. Loading
an extension changed the parse of text it never claimed.

## Decision

- **The default is no skip bytes.** A trigger byte is an ordinary
  character to the flanking rules, whether its hook takes it or
  declines, unless its extension declares it in `inline_skip_bytes`.
- **Extensions whose runs pair as emphasis does declare their bytes.**
  Strikethrough declares `~`, as in cmark-gfm. Highlight declares `=`.
  The declarative package tier declares its span delimiters' bytes,
  since every one of its trigger bytes opens or closes a span.
- **Everything else declares none.** Math, autolink, smart typography,
  WebAssembly components and host extensions see their trigger bytes
  as the punctuation or letters they are. A host or component cannot
  declare skip bytes yet; a minor release can add that, together with
  the follow bytes of decision 0079, which the adopter also asked to
  reach the bindings.

## Consequences

- Output with no extension, or with strikethrough, highlight or a
  declarative package, is unchanged: the cmark-gfm differential, the
  extension conformance examples and the frozen conformance kit all
  pass as they were.
- With a host extension, a component or math loaded, emphasis next to
  a trigger byte that stays text parses as it would with no extension
  loaded. `_a $_ b` with math on is now emphasis, as in micromark.
- A Rust extension that relied on the old default to look through its
  delimiter bytes must now return them from `inline_skip_bytes`.
  Breaking, before 1.0.
- Regression tests: `crates/zmark-core/tests/trigger_flanking.rs`, a
  host test in `crates/zmark-ffi/tests/host_extension.rs`, and a check
  in the JavaScript contract.
