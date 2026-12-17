//// A backslash before a line ending escapes nothing, so the line ending
//// stands inside the angle brackets, where a link destination holds none:
//// the group is not a link. The inline scan stepped over any byte after
//// a backslash, as cmark 0.31.2 does; the specification, commonmark.js
//// and cmark after 0.31.2 leave the text as it is.
[a](<b\
c>)
