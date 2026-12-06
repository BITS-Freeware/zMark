//// Bug: a leading byte order mark was kept as content, so a heading,
//// a list or a quote on the first line of a file saved with one
//// rendered as a paragraph starting with U+FEFF. The reference skips
//// one leading byte order mark before the first line. Found by the
//// cmark-gfm differential.
﻿# Heading

- item

﻿ after
