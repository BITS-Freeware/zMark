//// A link reference definition is a leaf block (specification section 4.7), so a blank line between it and another block of the same list item makes the list loose, as in commonmark.js; cmark 0.31.2 leaves the first two lists tight (decision 0071). A definition inside a paragraph's text, or right before a line, separates nothing.
- a

  [r]: /u

[r]

- [s]: /v

  b

<!-- -->

- c
  [t]: /w

  d

<!-- -->

- [u]: /x
  e
