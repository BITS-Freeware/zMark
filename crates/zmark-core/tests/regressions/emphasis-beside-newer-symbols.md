//// Bug: the punctuation-or-symbol table came from Unicode 13, so the
//// 250 punctuation marks and symbols of Unicode 14 and 15 (the 2021
//// to 2023 emoji among them) counted as letters for emphasis
//// flanking. A delimiter run between a word and one of them opened
//// emphasis where the reference implementation, whose table holds
//// them, does not.
a*🫠*b

a*⃀b*c

🫠*b* and *b*🫠

a_🛜_b and 🛜_b_
