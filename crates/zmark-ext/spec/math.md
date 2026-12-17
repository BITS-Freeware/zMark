# math

Conformance examples for the built-in math extension: `$…$` renders as
`<span data-math-style="inline">` and `$$…$$` as
`<span data-math-style="display">`. The content is TeX source, kept as
written and escaped for HTML, never parsed as Markdown (decision 0082).
A span is found as a code span is: a run of dollars opens, and the next
run of exactly as many dollars closes, within the paragraph. A
backslash makes the byte after it content. No opener is followed by a
space and no closer follows one, and a single dollar does not open
next to a digit. Any output change here is a real behavioral change.

## Examples

The basic inline and display forms render their content as written.

```````````````````````````````` example
$a+b$ and $$c+d$$
.
<p><span data-math-style="inline">a+b</span> and <span data-math-style="display">c+d</span></p>
````````````````````````````````

The border guards: interior spaces are allowed, but a leading space, a
trailing space, a digit after the opener and a digit before the opener
all keep the delimiters literal.

```````````````````````````````` example
$a b$ and $ x$ and $5$ and 5$x$ and $x $.
.
<p><span data-math-style="inline">a b</span> and $ x$ and $5$ and 5$x$ and $x $.</p>
````````````````````````````````

Runs of one dollar are inline and runs of two or more are display, and
a span closes only at a run of its opener's length: a three-dollar
opener and closer form a display span.

```````````````````````````````` example
$$$x$$$
.
<p><span data-math-style="display">x</span></p>
````````````````````````````````

Runs of different lengths do not pair across kinds: a lone dollar
inside a display pair is content.

```````````````````````````````` example
$$a$b$$
.
<p><span data-math-style="display">a$b</span></p>
````````````````````````````````

The space guard holds for display runs too: a run followed by a space
does not open, and one after a space does not close.

```````````````````````````````` example
$$ x $$ and $$a$$
.
<p>$$ x $$ and <span data-math-style="display">a</span></p>
````````````````````````````````

Backslash escapes: an escaped opener does not open, and inside a span
a backslash makes the next byte content, so `\$` does not close and
stays in the source, where TeX reads it as a dollar sign.

```````````````````````````````` example
\$a$ and $a\$b$
.
<p>$a$ and <span data-math-style="inline">a\$b</span></p>
````````````````````````````````

Code spans and math spans are both literal, so whichever starts first
wins: the dollars inside backticks are code, and backticks inside a
math span are TeX source.

```````````````````````````````` example
`$a$` and $`a`$
.
<p><code>$a$</code> and <span data-math-style="inline">`a`</span></p>
````````````````````````````````

Emphasis may hold a math span, but Markdown inside one is source:
asterisks, underscores and angle brackets stay as written.

```````````````````````````````` example
*$a$* and $a*b*c$ and $x_1 + y_2$ and $a<b$
.
<p><em><span data-math-style="inline">a</span></em> and <span data-math-style="inline">a*b*c</span> and <span data-math-style="inline">x_1 + y_2</span> and <span data-math-style="inline">a&lt;b</span></p>
````````````````````````````````

A closer without an opener stays literal.

```````````````````````````````` example
b $ c$
.
<p>b $ c$</p>
````````````````````````````````

A single-dollar opener with no single-dollar closer after it stays
literal, while a later display span forms.

```````````````````````````````` example
$a$$b$$
.
<p>$a<span data-math-style="display">b</span></p>
````````````````````````````````

Display math may hold a soft break: the span stays open across a line
break inside a paragraph, and the line ending stays in the source.

```````````````````````````````` example
$$a
b$$
.
<p><span data-math-style="display">a
b</span></p>
````````````````````````````````

Inline math follows the same rule.

```````````````````````````````` example
$a
b$
.
<p><span data-math-style="inline">a
b</span></p>
````````````````````````````````

The delimiters close at a paragraph's end: an unterminated opener
stays literal text.

```````````````````````````````` example
$a

b
.
<p>$a</p>
<p>b</p>
````````````````````````````````

A run that does not open stays literal as a whole: no shorter run
starts inside it.

```````````````````````````````` example
$$ a$ b$$
.
<p>$$ a$ b$$</p>
````````````````````````````````
