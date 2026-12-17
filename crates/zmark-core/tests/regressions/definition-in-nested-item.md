//// A blank line before a link reference definition in a nested item is inside that item: it loosens the nested list (decision 0071) but not the list around it, whose items have no blank line between them or at their end, as in commonmark.js. cmark 0.31.2 drops the definition first and sees the nested item end with the blank line, so it loosens the outer list and leaves the nested one tight.
- a
  - b

    [r]: /u
- c
