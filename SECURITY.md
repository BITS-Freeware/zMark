# Security

## Reporting a Vulnerability

Please report security problems privately through GitHub's [private vulnerability reporting](../../security/advisories/new) for this repository, not in a public issue. Include the input that triggers the problem and the version or commit you tested.

## What Counts

The engine is meant to process untrusted Markdown safely. Any of these is a security bug:

- a panic, crash, hang, or super-linear running time on any input;
- unbounded memory use on any input;
- a link or image whose destination the URL policy should drop, such as a `javascript:` link, reaching the output;
- an extension escaping its sandbox, or exceeding its time or memory limits without being stopped.

Raw HTML in the source renders as written by default, as CommonMark requires, so that is not a bug in itself. A page that shows untrusted Markdown should use the safe preset (or the `escape` or `omit` raw HTML policy) or sanitize the HTML zMark produces. Raw HTML that gets through under `escape` or `omit` is a bug. The threat model and every default are documented in [`docs/security-model.md`](docs/security-model.md).
