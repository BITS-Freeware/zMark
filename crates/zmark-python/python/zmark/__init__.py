"""zMark: a CommonMark-conformant Markdown engine, native Python binding.

The surface mirrors the engine's other bindings: `version`, `render_html`,
`render` (any output format in one call), `Options` with
`enable_builtin`, `enable_host`, `enable_package` (a declarative
extension package from memory), `set_extension_option`,
`set_highlighter` (a Python code highlighter), the raw HTML policy and
the limits (`Options.safe()` is the preset for untrusted Markdown),
`HostExtension` for host extensions with Python callbacks, and
`Document` with `html`, `json`, `mdast`, `commonmark`, `problems`,
`update`, `update_in_place` and `changed_spans`. Errors are one type, `ZMarkError`.
"""

from ._zmark import (
    Document,
    EagerEditReport,
    HostExtension,
    HtmlSplice,
    IncrementalDoc,
    IncrementalSnapshot,
    LazyInvalidation,
    Options,
    Problem,
    ZMarkError,
    render,
    render_html,
    version,
)

__all__ = [
    "Document",
    "EagerEditReport",
    "HostExtension",
    "HtmlSplice",
    "IncrementalDoc",
    "IncrementalSnapshot",
    "LazyInvalidation",
    "Options",
    "Problem",
    "ZMarkError",
    "render",
    "render_html",
    "version",
]
