//// A code block's language was its info string up to the first space or
//// tab, so a line ending or a form feed that a character reference
//// stood for stayed inside the class attribute, where HTML reads it as
//// the start of a second class. cmark and commonmark.js end the word at
//// any whitespace.
```a&#10;b
x
```

```a&#12;b c
x
```

~~~a&#13;b
x
~~~

```a&#xA;&#xA;b
x
```

```ab
x
```

```ab
x
```

```a&#9;b
x
```

```a&NewLine;b
x
```
