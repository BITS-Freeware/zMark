//// A comment, an instruction and a CDATA section end at the first `-->`,
//// `?>` or `]]>`, whatever stands before it. cmark 0.31.2 steps over the
//// characters before the closer and the start of the closer with them.
x <!-- a ---> <?a??> <![CDATA[a]]]> y