# math

Conformance examples for the built-in math extension: `$…$` renders as
`<span data-math-style="inline">`, and `$$…$$` and the lines between two
`$$` fences as `<span data-math-style="display">`. The content is TeX
source, kept as written and escaped for HTML, never parsed as Markdown
(decision 0082).

A span is found as a code span is: a run of dollars opens, and the next
run of exactly as many dollars closes, within the paragraph. A
backslash makes the byte after it content. A single dollar does not open
before a space, close after one, or open next to a digit; a display run
may have spaces inside it.

A block opens at a line of two or more dollars alone and closes at the
first line that ends with at least as many (decision 0107). Any output
change here is a real behavioral change.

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

The space guard is the single dollar's alone: a display span may have
spaces inside its dollars, which stay in the source.

```````````````````````````````` example
$$ x $$ and $$a$$
.
<p><span data-math-style="display"> x </span> and <span data-math-style="display">a</span></p>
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
$$ a$ b$
.
<p>$$ a$ b$</p>
````````````````````````````````

A display span holds more than whitespace.

```````````````````````````````` example
$$ $$ holds nothing
.
<p>$$ $$ holds nothing</p>
````````````````````````````````

A line of two or more dollars alone opens a math block, which the next
such line closes. It renders as a paragraph holding one display span
would.

```````````````````````````````` example
$$
E = mc^2
$$
.
<p><span data-math-style="display">E = mc^2</span></p>
````````````````````````````````

Everything between the fences is source: blank lines, and lines that
would start a list, a heading, or a quote in Markdown.

```````````````````````````````` example
$$
a

- b
+ c
# d
> e
$$
.
<p><span data-math-style="display">a

- b
+ c
# d
&gt; e</span></p>
````````````````````````````````

A block may interrupt a paragraph, and needs no blank line after it.

```````````````````````````````` example
Before
$$
x
$$
after
.
<p>Before</p>
<p><span data-math-style="display">x</span></p>
<p>after</p>
````````````````````````````````

A closing run may end a line of source, and may be longer than the
opening one. A shorter run, or one a backslash cuts short, is source.

```````````````````````````````` example
$$$
a $$
b \$$$
c $$$$
d
.
<p><span data-math-style="display">a $$
b \$$$
c</span></p>
<p>d</p>
````````````````````````````````

Text after the dollars keeps a line from being a fence, on the opening
line and inside the block.

```````````````````````````````` example
$$ a
b

$$
c
$$ d
$$
.
<p>$$ a
b</p>
<p><span data-math-style="display">c
$$ d</span></p>
````````````````````````````````

A fence line that closes a display span its paragraph left open belongs
to the span.

```````````````````````````````` example
$$ a
b
$$
c
.
<p><span data-math-style="display"> a
b
</span>
c</p>
````````````````````````````````

The opening fence may be indented up to three columns, and the block's
lines lose as much indentation. Four columns make an indented code
block.

```````````````````````````````` example
  $$
  a
    b
 c
  $$

    $$
.
<p><span data-math-style="display">a
  b
c</span></p>
<pre><code>$$
</code></pre>
````````````````````````````````

Without a closing fence, a block runs to the end of its container, as a
fenced code block does.

```````````````````````````````` example
> $$
> a

$$
b

c
.
<blockquote>
<p><span data-math-style="display">a</span></p>
</blockquote>
<p><span data-math-style="display">b

c</span></p>
````````````````````````````````

A fence outside a block quote is not a lazy continuation of a paragraph
inside it.

```````````````````````````````` example
> a
$$
b
$$
.
<blockquote>
<p>a</p>
</blockquote>
<p><span data-math-style="display">b</span></p>
````````````````````````````````

A block in a list item leaves the list tight.

```````````````````````````````` example
- $$
  a
  $$
- b
.
<ul>
<li>
<p><span data-math-style="display">a</span></p>
</li>
<li>b</li>
</ul>
````````````````````````````````

A block may be empty.

```````````````````````````````` example
$$
$$
.
<p><span data-math-style="display"></span></p>
````````````````````````````````

A code block marked `math` stays a code block.

```````````````````````````````` example
```math
a
```
.
<pre><code class="language-math">a
</code></pre>
````````````````````````````````
