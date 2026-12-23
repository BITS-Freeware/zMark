//// An escaped `&` starts no character reference, and a backslash that a
//// reference stands for escapes nothing. cmark 0.31.2 decodes the
//// references first and removes the backslashes second.
[a](/u\&amp;&#92;* "t\&amp;&#92;*")

``` i\&amp;&#92;*
```