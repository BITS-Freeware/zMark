# smart_typography

Conformance examples for the built-in smart typography extension:
straight quotes become curly quotes, runs of hyphens become en and em
dashes, and three periods become an ellipsis. The expected output is
the reference implementation's smart punctuation (`cmark --smart`),
so any output change here is a real behavioral change.

The extension changes text only. It adds no node kinds, and it leaves
code spans, code blocks, autolinks, raw HTML, link destinations and
link titles alone.

## Examples

Straight double quotes become curly quotes: an opener on the left of a word, a closer on the right.

```````````````````````````````` example
"Hello," she said.
.
<p>“Hello,” she said.</p>
````````````````````````````````

Single quotes pair the same way, and a single quote inside a word is an apostrophe.

```````````````````````````````` example
'Twas the night. Don't 'quote' me.
.
<p>‘Twas the night. Don’t ‘quote’ me.</p>
````````````````````````````````

Quotes nest, and a quote right after `(` or `[` may open even when the next character is punctuation.

```````````````````````````````` example
"A 'nested' quote" and (".dotted") and ['.x']
.
<p>“A ‘nested’ quote” and (“.dotted”) and [‘.x’]</p>
````````````````````````````````

A quote right after `]` or `)` never opens. A double quote that can neither open nor close still renders as an opening quote.

```````````````````````````````` example
[link](/url)"s and (a)'b
.
<p><a href="/url">link</a>“s and (a)’b</p>
````````````````````````````````

A double quote with no partner renders as a closing quote when it could close and as an opening quote otherwise. A single quote with no partner is always an apostrophe.

```````````````````````````````` example
He said "hi and 'bye
.
<p>He said “hi and ’bye</p>
````````````````````````````````

Two hyphens make an en dash and three make an em dash.

```````````````````````````````` example
pages 10--20 and wait---what
.
<p>pages 10–20 and wait—what</p>
````````````````````````````````

Longer runs split into dashes: all em dashes when the length divides by three, all en dashes when it divides by two, and otherwise a mix with the em dashes first.

```````````````````````````````` example
a----b a-----b a------b a-------b
.
<p>a––b a—–b a——b a—––b</p>
````````````````````````````````

A single hyphen stays a hyphen, and three periods make an ellipsis.

```````````````````````````````` example
well-known... and . . .
.
<p>well-known… and . . .</p>
````````````````````````````````

Code spans, code blocks, autolinks and raw HTML keep their straight punctuation.

```````````````````````````````` example
`"code" -- ...` and <https://example.com/a--b> and <span title="x">

    "indented" --
.
<p><code>&quot;code&quot; -- ...</code> and <a href="https://example.com/a--b">https://example.com/a--b</a> and <span title="x"></p>
<pre><code>&quot;indented&quot; --
</code></pre>
````````````````````````````````

Backslash escapes keep a quote, hyphen or period literal.

```````````````````````````````` example
\"not curly\" and a\--b and \...
.
<p>&quot;not curly&quot; and a--b and ...</p>
````````````````````````````````

Link text is smartened, but link destinations and titles are not.

```````````````````````````````` example
["quoted" -- text](/a--b "t--itle")
.
<p><a href="/a--b" title="t--itle">“quoted” – text</a></p>
````````````````````````````````

Emphasis delimiters and quotes interleave.

```````````````````````````````` example
*"emphasis"* and "*inside*" and **'strong'**
.
<p><em>“emphasis”</em> and “<em>inside</em>” and <strong>‘strong’</strong></p>
````````````````````````````````

Quotes do not pair across a paragraph break.

```````````````````````````````` example
"open

close"
.
<p>“open</p>
<p>close”</p>
````````````````````````````````

Quotes pair across a soft line break inside one paragraph.

```````````````````````````````` example
"first line
second line"
.
<p>“first line
second line”</p>
````````````````````````````````
