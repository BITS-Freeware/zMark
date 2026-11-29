# Raw HTML: escape

The CommonMark specification's examples that hold raw HTML, rendered
with the raw HTML policy `escape`: every HTML block and inline HTML
literal renders as visible text, with `&`, `<`, `>` and `"` escaped.
The other 580 examples render exactly as the specification says
under every policy, and `crates/zmark-core/tests/raw_html.rs` checks
that too.

Every expected output here is comrak 0.55's with `render.escape` set;
comrak's output without it equals the specification's on all 652
examples. Decision 0054 records the policy.

## Examples

Specification example 21, from "Backslash escapes".

```````````````````````````````` example
<a href="/bar\/)">
.
&lt;a href=&quot;/bar\/)&quot;&gt;
````````````````````````````````

Specification example 31, from "Entity and numeric character references".

```````````````````````````````` example
<a href="&ouml;&ouml;.html">
.
&lt;a href=&quot;&amp;ouml;&amp;ouml;.html&quot;&gt;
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
&lt;table&gt;&lt;tr&gt;&lt;td&gt;
&lt;pre&gt;
**Hello**,
<p><em>world</em>.
&lt;/pre&gt;</p>
&lt;/td&gt;&lt;/tr&gt;&lt;/table&gt;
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
&lt;table&gt;
  &lt;tr&gt;
    &lt;td&gt;
           hi
    &lt;/td&gt;
  &lt;/tr&gt;
&lt;/table&gt;
<p>okay.</p>
````````````````````````````````

Specification example 150, from "HTML blocks".

```````````````````````````````` example
 <div>
  *hello*
         <foo><a>
.
 &lt;div&gt;
  *hello*
         &lt;foo&gt;&lt;a&gt;
````````````````````````````````

Specification example 151, from "HTML blocks".

```````````````````````````````` example
</div>
*foo*
.
&lt;/div&gt;
*foo*
````````````````````````````````

Specification example 152, from "HTML blocks".

```````````````````````````````` example
<DIV CLASS="foo">

*Markdown*

</DIV>
.
&lt;DIV CLASS=&quot;foo&quot;&gt;
<p><em>Markdown</em></p>
&lt;/DIV&gt;
````````````````````````````````

Specification example 153, from "HTML blocks".

```````````````````````````````` example
<div id="foo"
  class="bar">
</div>
.
&lt;div id=&quot;foo&quot;
  class=&quot;bar&quot;&gt;
&lt;/div&gt;
````````````````````````````````

Specification example 154, from "HTML blocks".

```````````````````````````````` example
<div id="foo" class="bar
  baz">
</div>
.
&lt;div id=&quot;foo&quot; class=&quot;bar
  baz&quot;&gt;
&lt;/div&gt;
````````````````````````````````

Specification example 155, from "HTML blocks".

```````````````````````````````` example
<div>
*foo*

*bar*
.
&lt;div&gt;
*foo*
<p><em>bar</em></p>
````````````````````````````````

Specification example 156, from "HTML blocks".

```````````````````````````````` example
<div id="foo"
*hi*
.
&lt;div id=&quot;foo&quot;
*hi*
````````````````````````````````

Specification example 157, from "HTML blocks".

```````````````````````````````` example
<div class
foo
.
&lt;div class
foo
````````````````````````````````

Specification example 158, from "HTML blocks".

```````````````````````````````` example
<div *???-&&&-<---
*foo*
.
&lt;div *???-&amp;&amp;&amp;-&lt;---
*foo*
````````````````````````````````

Specification example 159, from "HTML blocks".

```````````````````````````````` example
<div><a href="bar">*foo*</a></div>
.
&lt;div&gt;&lt;a href=&quot;bar&quot;&gt;*foo*&lt;/a&gt;&lt;/div&gt;
````````````````````````````````

Specification example 160, from "HTML blocks".

```````````````````````````````` example
<table><tr><td>
foo
</td></tr></table>
.
&lt;table&gt;&lt;tr&gt;&lt;td&gt;
foo
&lt;/td&gt;&lt;/tr&gt;&lt;/table&gt;
````````````````````````````````

Specification example 161, from "HTML blocks".

```````````````````````````````` example
<div></div>
``` c
int x = 33;
```
.
&lt;div&gt;&lt;/div&gt;
``` c
int x = 33;
```
````````````````````````````````

Specification example 162, from "HTML blocks".

```````````````````````````````` example
<a href="foo">
*bar*
</a>
.
&lt;a href=&quot;foo&quot;&gt;
*bar*
&lt;/a&gt;
````````````````````````````````

Specification example 163, from "HTML blocks".

```````````````````````````````` example
<Warning>
*bar*
</Warning>
.
&lt;Warning&gt;
*bar*
&lt;/Warning&gt;
````````````````````````````````

Specification example 164, from "HTML blocks".

```````````````````````````````` example
<i class="foo">
*bar*
</i>
.
&lt;i class=&quot;foo&quot;&gt;
*bar*
&lt;/i&gt;
````````````````````````````````

Specification example 165, from "HTML blocks".

```````````````````````````````` example
</ins>
*bar*
.
&lt;/ins&gt;
*bar*
````````````````````````````````

Specification example 166, from "HTML blocks".

```````````````````````````````` example
<del>
*foo*
</del>
.
&lt;del&gt;
*foo*
&lt;/del&gt;
````````````````````````````````

Specification example 167, from "HTML blocks".

```````````````````````````````` example
<del>

*foo*

</del>
.
&lt;del&gt;
<p><em>foo</em></p>
&lt;/del&gt;
````````````````````````````````

Specification example 168, from "HTML blocks".

```````````````````````````````` example
<del>*foo*</del>
.
<p>&lt;del&gt;<em>foo</em>&lt;/del&gt;</p>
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
&lt;pre language=&quot;haskell&quot;&gt;&lt;code&gt;
import Text.HTML.TagSoup

main :: IO ()
main = print $ parseTags tags
&lt;/code&gt;&lt;/pre&gt;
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
&lt;script type=&quot;text/javascript&quot;&gt;
// JavaScript example

document.getElementById(&quot;demo&quot;).innerHTML = &quot;Hello JavaScript!&quot;;
&lt;/script&gt;
<p>okay</p>
````````````````````````````````

Specification example 171, from "HTML blocks".

```````````````````````````````` example
<textarea>

*foo*

_bar_

</textarea>
.
&lt;textarea&gt;

*foo*

_bar_

&lt;/textarea&gt;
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
&lt;style
  type=&quot;text/css&quot;&gt;
h1 {color:red;}

p {color:blue;}
&lt;/style&gt;
<p>okay</p>
````````````````````````````````

Specification example 173, from "HTML blocks".

```````````````````````````````` example
<style
  type="text/css">

foo
.
&lt;style
  type=&quot;text/css&quot;&gt;

foo
````````````````````````````````

Specification example 174, from "HTML blocks".

```````````````````````````````` example
> <div>
> foo

bar
.
<blockquote>
&lt;div&gt;
foo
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
&lt;div&gt;
</li>
<li>foo</li>
</ul>
````````````````````````````````

Specification example 176, from "HTML blocks".

```````````````````````````````` example
<style>p{color:red;}</style>
*foo*
.
&lt;style&gt;p{color:red;}&lt;/style&gt;
<p><em>foo</em></p>
````````````````````````````````

Specification example 177, from "HTML blocks".

```````````````````````````````` example
<!-- foo -->*bar*
*baz*
.
&lt;!-- foo --&gt;*bar*
<p><em>baz</em></p>
````````````````````````````````

Specification example 178, from "HTML blocks".

```````````````````````````````` example
<script>
foo
</script>1. *bar*
.
&lt;script&gt;
foo
&lt;/script&gt;1. *bar*
````````````````````````````````

Specification example 179, from "HTML blocks".

```````````````````````````````` example
<!-- Foo

bar
   baz -->
okay
.
&lt;!-- Foo

bar
   baz --&gt;
<p>okay</p>
````````````````````````````````

Specification example 180, from "HTML blocks".

```````````````````````````````` example
<?php

  echo '>';

?>
okay
.
&lt;?php

  echo '&gt;';

?&gt;
<p>okay</p>
````````````````````````````````

Specification example 181, from "HTML blocks".

```````````````````````````````` example
<!DOCTYPE html>
.
&lt;!DOCTYPE html&gt;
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
&lt;![CDATA[
function matchwo(a,b)
{
  if (a &lt; b &amp;&amp; a &lt; 0) then {
    return 1;

  } else {

    return 0;
  }
}
]]&gt;
<p>okay</p>
````````````````````````````````

Specification example 183, from "HTML blocks".

```````````````````````````````` example
  <!-- foo -->

    <!-- foo -->
.
  &lt;!-- foo --&gt;
<pre><code>&lt;!-- foo --&gt;
</code></pre>
````````````````````````````````

Specification example 184, from "HTML blocks".

```````````````````````````````` example
  <div>

    <div>
.
  &lt;div&gt;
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
&lt;div&gt;
bar
&lt;/div&gt;
````````````````````````````````

Specification example 186, from "HTML blocks".

```````````````````````````````` example
<div>
bar
</div>
*foo*
.
&lt;div&gt;
bar
&lt;/div&gt;
*foo*
````````````````````````````````

Specification example 187, from "HTML blocks".

```````````````````````````````` example
Foo
<a href="bar">
baz
.
<p>Foo
&lt;a href=&quot;bar&quot;&gt;
baz</p>
````````````````````````````````

Specification example 188, from "HTML blocks".

```````````````````````````````` example
<div>

*Emphasized* text.

</div>
.
&lt;div&gt;
<p><em>Emphasized</em> text.</p>
&lt;/div&gt;
````````````````````````````````

Specification example 189, from "HTML blocks".

```````````````````````````````` example
<div>
*Emphasized* text.
</div>
.
&lt;div&gt;
*Emphasized* text.
&lt;/div&gt;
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
&lt;table&gt;
&lt;tr&gt;
&lt;td&gt;
Hi
&lt;/td&gt;
&lt;/tr&gt;
&lt;/table&gt;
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
&lt;table&gt;
  &lt;tr&gt;
<pre><code>&lt;td&gt;
  Hi
&lt;/td&gt;
</code></pre>
  &lt;/tr&gt;
&lt;/table&gt;
````````````````````````````````

Specification example 201, from "Link reference definitions".

```````````````````````````````` example
[foo]: <bar>(baz)

[foo]
.
<p>[foo]: &lt;bar&gt;(baz)</p>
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
&lt;!-- --&gt;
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
&lt;!-- --&gt;
<pre><code>code
</code></pre>
````````````````````````````````

Specification example 344, from "Code spans".

```````````````````````````````` example
<a href="`">`
.
<p>&lt;a href=&quot;`&quot;&gt;`</p>
````````````````````````````````

Specification example 475, from "Emphasis and strong emphasis".

```````````````````````````````` example
*<img src="foo" title="*"/>
.
<p>*&lt;img src=&quot;foo&quot; title=&quot;*&quot;/&gt;</p>
````````````````````````````````

Specification example 476, from "Emphasis and strong emphasis".

```````````````````````````````` example
**<a href="**">
.
<p>**&lt;a href=&quot;**&quot;&gt;</p>
````````````````````````````````

Specification example 477, from "Emphasis and strong emphasis".

```````````````````````````````` example
__<a href="__">
.
<p>__&lt;a href=&quot;__&quot;&gt;</p>
````````````````````````````````

Specification example 491, from "Links".

```````````````````````````````` example
[link](<foo
bar>)
.
<p>[link](&lt;foo
bar&gt;)</p>
````````````````````````````````

Specification example 494, from "Links".

```````````````````````````````` example
[a](<b)c
[a](<b)c>
[a](<b>c)
.
<p>[a](&lt;b)c
[a](&lt;b)c&gt;
[a](&lt;b&gt;c)</p>
````````````````````````````````

Specification example 524, from "Links".

```````````````````````````````` example
[foo <bar attr="](baz)">
.
<p>[foo &lt;bar attr=&quot;](baz)&quot;&gt;</p>
````````````````````````````````

Specification example 536, from "Links".

```````````````````````````````` example
[foo <bar attr="][ref]">

[ref]: /uri
.
<p>[foo &lt;bar attr=&quot;][ref]&quot;&gt;</p>
````````````````````````````````

Specification example 613, from "Raw HTML".

```````````````````````````````` example
<a><bab><c2c>
.
<p>&lt;a&gt;&lt;bab&gt;&lt;c2c&gt;</p>
````````````````````````````````

Specification example 614, from "Raw HTML".

```````````````````````````````` example
<a/><b2/>
.
<p>&lt;a/&gt;&lt;b2/&gt;</p>
````````````````````````````````

Specification example 615, from "Raw HTML".

```````````````````````````````` example
<a  /><b2
data="foo" >
.
<p>&lt;a  /&gt;&lt;b2
data=&quot;foo&quot; &gt;</p>
````````````````````````````````

Specification example 616, from "Raw HTML".

```````````````````````````````` example
<a foo="bar" bam = 'baz <em>"</em>'
_boolean zoop:33=zoop:33 />
.
<p>&lt;a foo=&quot;bar&quot; bam = 'baz &lt;em&gt;&quot;&lt;/em&gt;'
_boolean zoop:33=zoop:33 /&gt;</p>
````````````````````````````````

Specification example 617, from "Raw HTML".

```````````````````````````````` example
Foo <responsive-image src="foo.jpg" />
.
<p>Foo &lt;responsive-image src=&quot;foo.jpg&quot; /&gt;</p>
````````````````````````````````

Specification example 623, from "Raw HTML".

```````````````````````````````` example
</a></foo >
.
<p>&lt;/a&gt;&lt;/foo &gt;</p>
````````````````````````````````

Specification example 625, from "Raw HTML".

```````````````````````````````` example
foo <!-- this is a --
comment - with hyphens -->
.
<p>foo &lt;!-- this is a --
comment - with hyphens --&gt;</p>
````````````````````````````````

Specification example 626, from "Raw HTML".

```````````````````````````````` example
foo <!--> foo -->

foo <!---> foo -->
.
<p>foo &lt;!--&gt; foo --&gt;</p>
<p>foo &lt;!---&gt; foo --&gt;</p>
````````````````````````````````

Specification example 627, from "Raw HTML".

```````````````````````````````` example
foo <?php echo $a; ?>
.
<p>foo &lt;?php echo $a; ?&gt;</p>
````````````````````````````````

Specification example 628, from "Raw HTML".

```````````````````````````````` example
foo <!ELEMENT br EMPTY>
.
<p>foo &lt;!ELEMENT br EMPTY&gt;</p>
````````````````````````````````

Specification example 629, from "Raw HTML".

```````````````````````````````` example
foo <![CDATA[>&<]]>
.
<p>foo &lt;![CDATA[&gt;&amp;&lt;]]&gt;</p>
````````````````````````````````

Specification example 630, from "Raw HTML".

```````````````````````````````` example
foo <a href="&ouml;">
.
<p>foo &lt;a href=&quot;&amp;ouml;&quot;&gt;</p>
````````````````````````````````

Specification example 631, from "Raw HTML".

```````````````````````````````` example
foo <a href="\*">
.
<p>foo &lt;a href=&quot;\*&quot;&gt;</p>
````````````````````````````````

Specification example 642, from "Hard line breaks".

```````````````````````````````` example
<a href="foo  
bar">
.
<p>&lt;a href=&quot;foo  
bar&quot;&gt;</p>
````````````````````````````````

Specification example 643, from "Hard line breaks".

```````````````````````````````` example
<a href="foo\
bar">
.
<p>&lt;a href=&quot;foo\
bar&quot;&gt;</p>
````````````````````````````````
