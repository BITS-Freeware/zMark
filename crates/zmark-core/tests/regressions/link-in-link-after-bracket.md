//// A link deactivated the `[` before it only until the next `[` opened,
//// so after a bracket that matched nothing the outer `[` made a link
//// around the inner one. cmark 0.31.2 does the same; the specification
//// and commonmark.js let no link hold another at any depth.
[[a](b)[x]](c)

[[a](b)[x][y]](c)

[![[a](b)[x]](c)](d)

[[[a](b)[x]](c)[y]](d)

[[a](b)![x]](c)

[[a](b) [c](d)](e) [f](g)
