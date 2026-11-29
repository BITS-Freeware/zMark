//// Bug: the safe URL policy matched dangerous schemes case-sensitively,
//// so JavaScript:, VBSCRIPT:, File: and DATA: destinations, and an
//// uppercase non-image data URL, reached the href or src unchanged and
//// ran in a browser. The match now ignores ASCII case, as the reference
//// implementation's does; an uppercase image data URL stays allowed.
//// The expectation is the reference's default (safe) output, not its
//// --unsafe output, so tools/gen_regressions.py must not regenerate it.
[a](JavaScript:alert(1))
[b](VBSCRIPT:msgbox(1))
[c](File:///x)
[d](DATA:text/html,x)
![e](Data:image/svg+xml,x)
![f](DATA:IMAGE/PNG,x)
