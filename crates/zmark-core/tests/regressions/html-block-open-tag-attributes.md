//// Bug: the HTML block scanner had its own copy of the open tag rule,
//// and it differed from the inline one. An attribute without a value
//// swallowed the whitespace after it, so a second attribute never
//// matched and the tag was paragraph text; and `=` with an empty
//// unquoted value was accepted. Both now use the inline scanner, which
//// follows the reference.
<b a c="d">

<b a  c>

<b a=>

<b a = "x" c>

</b >
