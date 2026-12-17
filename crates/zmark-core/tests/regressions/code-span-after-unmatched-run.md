//// After an unmatched backtick run, a scan for one code span overwrote
//// the memo of the furthest run of each length, so every later span in
//// the paragraph stayed literal. cmark 0.31.2 does the same; the
//// specification and commonmark.js form every span.
```a `c` `c`

``a `c` *x* `c`

x ```a
`c`*x*`c`

`a` ``` `b` *x* `c`

``x `a` and `b` and `c`
