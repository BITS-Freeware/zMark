//// A whitespace-only line in a fenced code block inside a list item keeps the whitespace past the item's indent, as cmark keeps it; zMark treated the line as blank before consuming the indent and dropped it all.
- a

  ```
  x
      
  y
  ```
