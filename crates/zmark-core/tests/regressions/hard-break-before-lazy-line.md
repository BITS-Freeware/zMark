//// A lazy continuation line is paragraph continuation text, so its
//// leading whitespace is not content: not after a hard break, not in a
//// code span, not in raw HTML. cmark 0.31.2 keeps it in all three;
//// the specification and commonmark.js do not (decision 0066).
> a\
 b

- c\
   d

> e  
 f

> g\
	h

> i
 `j
 k`

> l
 <b
 c="d">
