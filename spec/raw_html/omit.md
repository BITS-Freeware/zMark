# Raw HTML: omit

The CommonMark specification's examples that hold raw HTML, rendered
with the raw HTML policy `omit`: every HTML block and inline HTML
literal is replaced by `<!-- raw HTML omitted -->`, as the reference
implementation's default safe mode does it. The other 580
examples render exactly as the specification says under every
policy, and `crates/zmark-core/tests/raw_html.rs` checks that too.

Every expected output here is comrak 0.55's default (safe) output,
and equals `cmark` 0.30.2's output without `--unsafe` on every
example where that version agrees with the 0.31.2 specification (all
but examples 625 and 626, whose comment rules changed in 0.31).
Decision 0054 records the policy.

## Examples

Specification example 21, from "Backslash escapes".

```````````````````````````````` example
<a href="/bar\/)">
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 31, from "Entity and numeric character references".

```````````````````````````````` example
<a href="&ouml;&ouml;.html">
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 148, from "HTML blocks".

```````````````````````````````` example
<table><tr><td>
<pre>
**Hello**,

_world_.
</pre>
</td></tr></table>
.
<!-- raw HTML omitted -->
<p><em>world</em>.
<!-- raw HTML omitted --></p>
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 149, from "HTML blocks".

```````````````````````````````` example
<table>
  <tr>
    <td>
           hi
    </td>
  </tr>
</table>

okay.
.
<!-- raw HTML omitted -->
<p>okay.</p>
````````````````````````````````

Specification example 150, from "HTML blocks".

```````````````````````````````` example
 <div>
  *hello*
         <foo><a>
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 151, from "HTML blocks".

```````````````````````````````` example
</div>
*foo*
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 152, from "HTML blocks".

```````````````````````````````` example
<DIV CLASS="foo">

*Markdown*

</DIV>
.
<!-- raw HTML omitted -->
<p><em>Markdown</em></p>
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 153, from "HTML blocks".

```````````````````````````````` example
<div id="foo"
  class="bar">
</div>
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 154, from "HTML blocks".

```````````````````````````````` example
<div id="foo" class="bar
  baz">
</div>
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 155, from "HTML blocks".

```````````````````````````````` example
<div>
*foo*

*bar*
.
<!-- raw HTML omitted -->
<p><em>bar</em></p>
````````````````````````````````

Specification example 156, from "HTML blocks".

```````````````````````````````` example
<div id="foo"
*hi*
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 157, from "HTML blocks".

```````````````````````````````` example
<div class
foo
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 158, from "HTML blocks".

```````````````````````````````` example
<div *???-&&&-<---
*foo*
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 159, from "HTML blocks".

```````````````````````````````` example
<div><a href="bar">*foo*</a></div>
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 160, from "HTML blocks".

```````````````````````````````` example
<table><tr><td>
foo
</td></tr></table>
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 161, from "HTML blocks".

```````````````````````````````` example
<div></div>
``` c
int x = 33;
```
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 162, from "HTML blocks".

```````````````````````````````` example
<a href="foo">
*bar*
</a>
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 163, from "HTML blocks".

```````````````````````````````` example
<Warning>
*bar*
</Warning>
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 164, from "HTML blocks".

```````````````````````````````` example
<i class="foo">
*bar*
</i>
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 165, from "HTML blocks".

```````````````````````````````` example
</ins>
*bar*
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 166, from "HTML blocks".

```````````````````````````````` example
<del>
*foo*
</del>
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 167, from "HTML blocks".

```````````````````````````````` example
<del>

*foo*

</del>
.
<!-- raw HTML omitted -->
<p><em>foo</em></p>
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 168, from "HTML blocks".

```````````````````````````````` example
<del>*foo*</del>
.
<p><!-- raw HTML omitted --><em>foo</em><!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 169, from "HTML blocks".

```````````````````````````````` example
<pre language="haskell"><code>
import Text.HTML.TagSoup

main :: IO ()
main = print $ parseTags tags
</code></pre>
okay
.
<!-- raw HTML omitted -->
<p>okay</p>
````````````````````````````````

Specification example 170, from "HTML blocks".

```````````````````````````````` example
<script type="text/javascript">
// JavaScript example

document.getElementById("demo").innerHTML = "Hello JavaScript!";
</script>
okay
.
<!-- raw HTML omitted -->
<p>okay</p>
````````````````````````````````

Specification example 171, from "HTML blocks".

```````````````````````````````` example
<textarea>

*foo*

_bar_

</textarea>
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 172, from "HTML blocks".

```````````````````````````````` example
<style
  type="text/css">
h1 {color:red;}

p {color:blue;}
</style>
okay
.
<!-- raw HTML omitted -->
<p>okay</p>
````````````````````````````````

Specification example 173, from "HTML blocks".

```````````````````````````````` example
<style
  type="text/css">

foo
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 174, from "HTML blocks".

```````````````````````````````` example
> <div>
> foo

bar
.
<blockquote>
<!-- raw HTML omitted -->
</blockquote>
<p>bar</p>
````````````````````````````````

Specification example 175, from "HTML blocks".

```````````````````````````````` example
- <div>
- foo
.
<ul>
<li>
<!-- raw HTML omitted -->
</li>
<li>foo</li>
</ul>
````````````````````````````````

Specification example 176, from "HTML blocks".

```````````````````````````````` example
<style>p{color:red;}</style>
*foo*
.
<!-- raw HTML omitted -->
<p><em>foo</em></p>
````````````````````````````````

Specification example 177, from "HTML blocks".

```````````````````````````````` example
<!-- foo -->*bar*
*baz*
.
<!-- raw HTML omitted -->
<p><em>baz</em></p>
````````````````````````````````

Specification example 178, from "HTML blocks".

```````````````````````````````` example
<script>
foo
</script>1. *bar*
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 179, from "HTML blocks".

```````````````````````````````` example
<!-- Foo

bar
   baz -->
okay
.
<!-- raw HTML omitted -->
<p>okay</p>
````````````````````````````````

Specification example 180, from "HTML blocks".

```````````````````````````````` example
<?php

  echo '>';

?>
okay
.
<!-- raw HTML omitted -->
<p>okay</p>
````````````````````````````````

Specification example 181, from "HTML blocks".

```````````````````````````````` example
<!DOCTYPE html>
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 182, from "HTML blocks".

```````````````````````````````` example
<![CDATA[
function matchwo(a,b)
{
  if (a < b && a < 0) then {
    return 1;

  } else {

    return 0;
  }
}
]]>
okay
.
<!-- raw HTML omitted -->
<p>okay</p>
````````````````````````````````

Specification example 183, from "HTML blocks".

```````````````````````````````` example
  <!-- foo -->

    <!-- foo -->
.
<!-- raw HTML omitted -->
<pre><code>&lt;!-- foo --&gt;
</code></pre>
````````````````````````````````

Specification example 184, from "HTML blocks".

```````````````````````````````` example
  <div>

    <div>
.
<!-- raw HTML omitted -->
<pre><code>&lt;div&gt;
</code></pre>
````````````````````````````````

Specification example 185, from "HTML blocks".

```````````````````````````````` example
Foo
<div>
bar
</div>
.
<p>Foo</p>
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 186, from "HTML blocks".

```````````````````````````````` example
<div>
bar
</div>
*foo*
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 187, from "HTML blocks".

```````````````````````````````` example
Foo
<a href="bar">
baz
.
<p>Foo
<!-- raw HTML omitted -->
baz</p>
````````````````````````````````

Specification example 188, from "HTML blocks".

```````````````````````````````` example
<div>

*Emphasized* text.

</div>
.
<!-- raw HTML omitted -->
<p><em>Emphasized</em> text.</p>
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 189, from "HTML blocks".

```````````````````````````````` example
<div>
*Emphasized* text.
</div>
.
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 190, from "HTML blocks".

```````````````````````````````` example
<table>

<tr>

<td>
Hi
</td>

</tr>

</table>
.
<!-- raw HTML omitted -->
<!-- raw HTML omitted -->
<!-- raw HTML omitted -->
<!-- raw HTML omitted -->
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 191, from "HTML blocks".

```````````````````````````````` example
<table>

  <tr>

    <td>
      Hi
    </td>

  </tr>

</table>
.
<!-- raw HTML omitted -->
<!-- raw HTML omitted -->
<pre><code>&lt;td&gt;
  Hi
&lt;/td&gt;
</code></pre>
<!-- raw HTML omitted -->
<!-- raw HTML omitted -->
````````````````````````````````

Specification example 201, from "Link reference definitions".

```````````````````````````````` example
[foo]: <bar>(baz)

[foo]
.
<p>[foo]: <!-- raw HTML omitted -->(baz)</p>
<p>[foo]</p>
````````````````````````````````

Specification example 308, from "Lists".

```````````````````````````````` example
- foo
- bar

<!-- -->

- baz
- bim
.
<ul>
<li>foo</li>
<li>bar</li>
</ul>
<!-- raw HTML omitted -->
<ul>
<li>baz</li>
<li>bim</li>
</ul>
````````````````````````````````

Specification example 309, from "Lists".

```````````````````````````````` example
-   foo

    notcode

-   foo

<!-- -->

    code
.
<ul>
<li>
<p>foo</p>
<p>notcode</p>
</li>
<li>
<p>foo</p>
</li>
</ul>
<!-- raw HTML omitted -->
<pre><code>code
</code></pre>
````````````````````````````````

Specification example 344, from "Code spans".

```````````````````````````````` example
<a href="`">`
.
<p><!-- raw HTML omitted -->`</p>
````````````````````````````````

Specification example 475, from "Emphasis and strong emphasis".

```````````````````````````````` example
*<img src="foo" title="*"/>
.
<p>*<!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 476, from "Emphasis and strong emphasis".

```````````````````````````````` example
**<a href="**">
.
<p>**<!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 477, from "Emphasis and strong emphasis".

```````````````````````````````` example
__<a href="__">
.
<p>__<!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 491, from "Links".

```````````````````````````````` example
[link](<foo
bar>)
.
<p>[link](<!-- raw HTML omitted -->)</p>
````````````````````````````````

Specification example 494, from "Links".

```````````````````````````````` example
[a](<b)c
[a](<b)c>
[a](<b>c)
.
<p>[a](&lt;b)c
[a](&lt;b)c&gt;
[a](<!-- raw HTML omitted -->c)</p>
````````````````````````````````

Specification example 524, from "Links".

```````````````````````````````` example
[foo <bar attr="](baz)">
.
<p>[foo <!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 536, from "Links".

```````````````````````````````` example
[foo <bar attr="][ref]">

[ref]: /uri
.
<p>[foo <!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 613, from "Raw HTML".

```````````````````````````````` example
<a><bab><c2c>
.
<p><!-- raw HTML omitted --><!-- raw HTML omitted --><!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 614, from "Raw HTML".

```````````````````````````````` example
<a/><b2/>
.
<p><!-- raw HTML omitted --><!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 615, from "Raw HTML".

```````````````````````````````` example
<a  /><b2
data="foo" >
.
<p><!-- raw HTML omitted --><!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 616, from "Raw HTML".

```````````````````````````````` example
<a foo="bar" bam = 'baz <em>"</em>'
_boolean zoop:33=zoop:33 />
.
<p><!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 617, from "Raw HTML".

```````````````````````````````` example
Foo <responsive-image src="foo.jpg" />
.
<p>Foo <!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 623, from "Raw HTML".

```````````````````````````````` example
</a></foo >
.
<p><!-- raw HTML omitted --><!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 625, from "Raw HTML".

```````````````````````````````` example
foo <!-- this is a --
comment - with hyphens -->
.
<p>foo <!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 626, from "Raw HTML".

```````````````````````````````` example
foo <!--> foo -->

foo <!---> foo -->
.
<p>foo <!-- raw HTML omitted --> foo --&gt;</p>
<p>foo <!-- raw HTML omitted --> foo --&gt;</p>
````````````````````````````````

Specification example 627, from "Raw HTML".

```````````````````````````````` example
foo <?php echo $a; ?>
.
<p>foo <!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 628, from "Raw HTML".

```````````````````````````````` example
foo <!ELEMENT br EMPTY>
.
<p>foo <!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 629, from "Raw HTML".

```````````````````````````````` example
foo <![CDATA[>&<]]>
.
<p>foo <!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 630, from "Raw HTML".

```````````````````````````````` example
foo <a href="&ouml;">
.
<p>foo <!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 631, from "Raw HTML".

```````````````````````````````` example
foo <a href="\*">
.
<p>foo <!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 642, from "Hard line breaks".

```````````````````````````````` example
<a href="foo  
bar">
.
<p><!-- raw HTML omitted --></p>
````````````````````````````````

Specification example 643, from "Hard line breaks".

```````````````````````````````` example
<a href="foo\
bar">
.
<p><!-- raw HTML omitted --></p>
````````````````````````````````
