"""zMark: a CommonMark-conformant Markdown engine, native Python binding.

The surface mirrors the engine's other bindings: `version`, `render_html`,
`Options` with `enable_builtin`, `enable_host`, the raw HTML policy and
the limits (`Options.safe()` is the preset for untrusted Markdown),
`HostExtension` for host extensions with Python callbacks, and
`Document` with `html` and `problems`. Errors are one type, `ZMarkError`.
"""

from ._zmark import (
    Document,
    ZMarkError,
    HostExtension,
    Options,
    Problem,
    render_html,
    version,
)

__all__ = [
    "Document",
    "ZMarkError",
    "HostExtension",
    "Options",
    "Problem",
    "render_html",
    "version",
]
