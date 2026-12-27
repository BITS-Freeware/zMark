//! The Python binding: the [`zmark_ffi::safe`] API as a native
//! extension module, packaged as wheels with maturin.
//!
//! The surface mirrors the JavaScript and Swift bindings one for one:
//! `version`, `render_html`, `Options` with `enable_builtin`,
//! `Document` with `html` and `problems`, and one exception type,
//! [`ZMarkError`]. Host extensions (tier 3) supply the same hook
//! shapes tier 2 manifests describe as Python callbacks, registered
//! through `Options.enable_host`. The binding itself is plain safe Rust — the
//! engine's `unsafe` lives only behind `zmark-ffi` (decision 0028),
//! so this crate compiles under the workspace's `forbid(unsafe_code)`.
//!
//! A Python string is always valid Unicode, so the C ABI's null and
//! invalid-UTF-8 rejections are unreachable here, as in the Swift
//! binding; the NUL byte reaches the engine as ordinary content.
//!
//! Errors are one type: an unknown extension name raises
//! [`ZMarkError`] with the valid names in the message, and an engine
//! panic — always a bug — raises it too.

use pyo3::IntoPyObjectExt;
use pyo3::create_exception;
use pyo3::exceptions::PyException;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyList, PyString};
use std::sync::Arc;

mod incremental;
use zmark_ffi::safe::{
    self, AttrValue, BeginRenderHook, BracketClaim, BracketHook, CloseHook, ContinueConsume,
    ContinueDecision, ContinueHook, CoreNode, Extension, FillSlotHook, Format, HostError,
    HostExtension as SafeHostExtension, HostHooks, Incremental, InitHook, KindDecl, LookHook,
    NodeClaim, OptionDecl, OptionValue, Options as SafeOptions, OverrideHook, OwnedDocument,
    PanicReport, ParseError, PostHook, ProblemReport, RenderKindHook, RenderNodeHook, SpanUnits,
    StartConsume, StartDecision, StartHook, SuffixHook, TriggerDecision, TriggerHook,
    UnknownBuiltin, UnknownPolicy,
};

create_exception!(
    zmark,
    ZMarkError,
    PyException,
    "An error from the zMark engine: an unknown extension or raw HTML policy\nname, a source over the input limit, or an engine panic (always a bug)."
);

/// Maps an [`UnknownBuiltin`] onto the binding's one exception type,
/// with the valid names in the message.
fn unknown_error(error: UnknownBuiltin) -> PyErr {
    ZMarkError::new_err(error.to_string())
}

/// Maps a [`PanicReport`] onto the binding's one exception type. The
/// engine must never panic, so this is always a bug.
fn panic_error(error: PanicReport) -> PyErr {
    ZMarkError::new_err(error.to_string())
}

/// Maps a [`ParseError`] onto the binding's one exception type: a
/// source over the input limit, or an engine panic.
fn parse_error(error: ParseError) -> PyErr {
    ZMarkError::new_err(error.to_string())
}

/// Maps an [`UnknownPolicy`] onto the binding's one exception type,
/// with the valid policies in the message.
fn policy_error(error: UnknownPolicy) -> PyErr {
    ZMarkError::new_err(error.to_string())
}

/// The engine version, as in the C header's `zmark_version`.
#[pyfunction]
fn version() -> &'static str {
    safe::version()
}

/// The parse options: which built-in extensions are registered.
///
/// `Options()` is plain CommonMark; `enable_builtin` registers
/// built-ins by name — `tables`, `strikethrough`, `autolink`,
/// `tasklist`, `tagfilter`, `footnotes`, `front_matter`,
/// `heading_identifiers`, `description_lists`, `math`, `wiki_links`,
/// `highlight`, `smart_typography`, or the bundles `gfm` and `all`.
#[pyclass]
struct Options {
    inner: SafeOptions,
}

#[pymethods]
impl Options {
    /// Plain CommonMark, no extensions registered.
    #[new]
    fn new() -> Self {
        Self {
            inner: SafeOptions::new(),
        }
    }

    /// Registers a built-in extension by name. Idempotent: a name
    /// already registered does nothing, so bundles and single names
    /// compose freely.
    ///
    /// Raises `ZMarkError` on an unknown name, with the valid names
    /// in the message.
    fn enable_builtin(&mut self, name: &str) -> PyResult<()> {
        self.inner.enable_builtin(name).map_err(unknown_error)
    }

    /// Registers a host extension: Python callbacks at the engine's
    /// extension points. The extension's declared data is validated
    /// here — as a manifest would be — and a duplicate name raises
    /// `ZMarkError`.
    fn enable_host(&mut self, extension: &HostExtension) -> PyResult<()> {
        let host = extension.to_extension().map_err(host_error)?;
        self.inner.enable_host(host).map_err(host_error)?;
        Ok(())
    }

    /// Loads a declarative extension package from memory and registers
    /// it: the text of its `extension.toml` and of its `spec.md`. The
    /// package works as it does in the CLI and every other binding.
    ///
    /// Raises `ZMarkError` when the manifest fails validation, the spec
    /// is empty, the package is not declarative, or its name or a kind
    /// is already registered.
    fn enable_package(&mut self, manifest: &str, spec: &str) -> PyResult<()> {
        self.inner
            .enable_package(manifest, spec)
            .map_err(|error| ZMarkError::new_err(error.to_string()))?;
        Ok(())
    }

    /// Sets an option of a registered extension (a loaded package or a
    /// host extension): a `str`, `bool` or number of the declared
    /// type. The extension's `init` receives it on every parse.
    ///
    /// Raises `ZMarkError` for an unknown extension or option, or a
    /// value of another type.
    fn set_extension_option(
        &mut self,
        extension: &str,
        name: &str,
        value: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let value = option_from_py(value)?;
        self.inner
            .set_extension_option(extension, name, value)
            .map_err(|error| ZMarkError::new_err(error.to_string()))?;
        Ok(())
    }

    /// Enables built-in syntax highlighting for fenced code blocks in
    /// HTML output. Off by default.
    fn enable_highlighting(&mut self) {
        self.inner.enable_highlighting();
    }

    /// Sets a code highlighter for fenced blocks in HTML output,
    /// replacing any previous one (`enable_highlighting` included).
    /// `highlight(code, language)` returns the inner HTML of the block's
    /// `<code>` element, escaping its own text, or `None` to render the
    /// block as plain code. A highlighter that raises renders that block
    /// as plain code, and the document's problems report the error.
    fn set_highlighter(&mut self, highlight: Py<PyAny>) {
        self.inner
            .set_highlighter(Box::new(move |code: &str, language: &str| {
                Python::attach(|py| {
                    let answer = highlight
                        .bind(py)
                        .call1((code, language))
                        .map_err(py_message)?;
                    if answer.is_none() {
                        return Ok(None);
                    }
                    answer
                        .extract::<String>()
                        .map(Some)
                        .map_err(|_| "the highlighter must return a str or None".to_string())
                })
            }));
    }

    /// The preset for untrusted Markdown: raw HTML omitted and
    /// container nesting limited to 100, with no extension registered
    /// and no input size limit.
    #[staticmethod]
    fn safe() -> Self {
        Self {
            inner: SafeOptions::safe(),
        }
    }

    /// Sets what the renderer does with raw HTML: `"allow"` (the
    /// default) passes it through, `"escape"` shows it as text,
    /// `"omit"` replaces it with `<!-- raw HTML omitted -->`.
    ///
    /// Raises `ZMarkError` on any other name.
    fn set_raw_html(&mut self, policy: &str) -> PyResult<()> {
        self.inner
            .set_raw_html_named(policy)
            .map_err(policy_error)?;
        Ok(())
    }

    /// The raw HTML policy's name.
    #[getter]
    fn raw_html(&self) -> &'static str {
        self.inner.raw_html().name()
    }

    /// Limits container nesting to `depth` block quotes, list items
    /// and block-holding extension blocks; a marker past the limit
    /// stays text.
    fn set_max_nesting(&mut self, depth: usize) {
        self.inner.set_max_nesting(depth);
    }

    /// The nesting limit, or `None` when unlimited.
    #[getter]
    fn max_nesting(&self) -> Option<usize> {
        self.inner.max_nesting()
    }

    /// Limits the input to `size` bytes of UTF-8: parsing or rendering
    /// a longer source raises `ZMarkError`.
    fn set_max_input_bytes(&mut self, size: usize) {
        self.inner.set_max_input_bytes(size);
    }

    /// The input size limit in bytes, or `None` when unlimited.
    #[getter]
    fn max_input_bytes(&self) -> Option<usize> {
        self.inner.max_input_bytes()
    }

    /// Limits highlighting to fenced code of at most `size` bytes of
    /// UTF-8: a longer block renders as plain code, and the highlighter
    /// is never called for it.
    fn set_max_highlight_bytes(&mut self, size: usize) {
        self.inner.set_max_highlight_bytes(size);
    }

    /// The highlighting budget in bytes, or `None` when unlimited.
    #[getter]
    fn max_highlight_bytes(&self) -> Option<usize> {
        self.inner.max_highlight_bytes()
    }
}

/// A parsed document: parse once, render or inspect many times.
///
/// The document owns everything it borrows; dropping the last Python
/// reference frees the parse. The options used at parse time are
/// remembered, so rendering needs no other argument and the options
/// object may be dropped first.
#[pyclass]
struct Document {
    inner: OwnedDocument,
    /// The byte ranges the update that made this document changed;
    /// empty for a fresh parse.
    changed: Vec<(usize, usize)>,
}

#[pymethods]
impl Document {
    /// Parses `source` with the given options, or as plain CommonMark
    /// when they are omitted.
    #[new]
    #[pyo3(signature = (source, options=None))]
    fn parse(source: &str, options: Option<&Options>) -> PyResult<Self> {
        let options = options.map(|options| &options.inner);
        OwnedDocument::parse(source, options)
            .map(|inner| Self {
                inner,
                changed: Vec::new(),
            })
            .map_err(parse_error)
    }

    /// The document for `new_source`, reparsing only what the edit
    /// changed, with the options this document was parsed with. The
    /// result renders exactly as a fresh parse of `new_source` would;
    /// `changed_spans` on it says which byte ranges to repaint.
    ///
    /// Raises `ZMarkError` for a source over the input limit, or on
    /// an engine panic.
    fn update(&self, new_source: &str) -> PyResult<Self> {
        let updated = self.inner.update(new_source).map_err(parse_error)?;
        let changed = updated.spans();
        Ok(Self {
            inner: updated.into_document(),
            changed,
        })
    }

    /// Updates this document to `new_source` in place: the document
    /// `update` would return, without a second one alongside it. The
    /// unchanged blocks move to the new source instead of being
    /// copied, so an editor that keeps only the newest document saves
    /// a copy on every edit. `changed_spans` then reports this
    /// update's ranges.
    ///
    /// Raises `ZMarkError` for a source over the input limit, which
    /// leaves the document as it was, or on an engine panic, after
    /// which the document is parsed again from its source and
    /// `changed_spans` covers all of it.
    fn update_in_place(&mut self, new_source: &str) -> PyResult<()> {
        match self.inner.update_in_place(new_source) {
            Ok(spans) => {
                self.changed = spans.iter().map(|span| (span.start, span.end)).collect();
                Ok(())
            }
            Err(error) => {
                if matches!(error, zmark_ffi::safe::ParseError::Panic(_)) {
                    self.changed = vec![(0, self.inner.source().len())];
                }
                Err(parse_error(error))
            }
        }
    }

    /// The byte ranges, in this document's source, that the update
    /// that made it, or its last `update_in_place`, reparsed or moved,
    /// as `(start, end)` pairs; an empty list for a fresh parse. The ranges extend to block
    /// boundaries, and cover the whole source when the update fell
    /// back to a full parse.
    fn changed_spans(&self) -> Vec<(usize, usize)> {
        self.changed.clone()
    }

    /// The document's HTML, byte for byte as the Rust core renders it.
    ///
    /// Only an engine bug would raise here.
    fn html(&self) -> PyResult<String> {
        self.inner.render_html().map_err(panic_error)
    }

    /// The document as the JSON tree format, `zmark/tree@1`, byte for
    /// byte as `zmark render --format json` prints it (less the final
    /// line ending). `pretty` indents it.
    ///
    /// Only an engine bug would raise here.
    #[pyo3(signature = (pretty=false))]
    fn json(&self, pretty: bool) -> PyResult<String> {
        self.inner.render(Format::Json, pretty).map_err(panic_error)
    }

    /// The document as mdast (unist) JSON, byte for byte as `zmark
    /// render --format mdast` prints it (less the final line ending).
    /// `pretty` indents it.
    ///
    /// Only an engine bug would raise here.
    #[pyo3(signature = (pretty=false))]
    fn mdast(&self, pretty: bool) -> PyResult<String> {
        self.inner
            .render(Format::Mdast, pretty)
            .map_err(panic_error)
    }

    /// The document as normalized Markdown from the CommonMark writer,
    /// byte for byte as `zmark format` prints it.
    ///
    /// Only an engine bug would raise here.
    fn commonmark(&self) -> PyResult<String> {
        self.inner
            .render(Format::CommonMark, false)
            .map_err(panic_error)
    }

    /// The problems the parse noticed: broken references and similar
    /// issues the tree absorbed without changing the output, in
    /// document order. Spans are byte offsets into the UTF-8 encoding
    /// of the source, the same convention the core uses. Errors a host
    /// extension or highlighter raised while rendering follow them.
    fn problems(&self) -> Vec<Problem> {
        self.inner
            .problems()
            .into_iter()
            .map(Problem::from)
            .collect()
    }
}

/// One problem the parse noticed, with its span into the source.
///
/// Spans are byte offsets into the UTF-8 encoding of the source, the
/// same convention the core uses.
#[pyclass]
struct Problem {
    inner: ProblemReport,
}

impl From<ProblemReport> for Problem {
    fn from(inner: ProblemReport) -> Self {
        Self { inner }
    }
}

#[pymethods]
impl Problem {
    /// What the problem is, as one line.
    #[getter]
    fn message(&self) -> &str {
        &self.inner.message
    }

    /// The span's start, as a byte offset into the source.
    #[getter]
    fn start(&self) -> usize {
        self.inner.start
    }

    /// The span's end, exclusive, as a byte offset into the source.
    #[getter]
    fn end(&self) -> usize {
        self.inner.end
    }

    fn __repr__(&self) -> String {
        format!(
            "Problem(message={:?}, start={}, end={})",
            self.inner.message, self.inner.start, self.inner.end
        )
    }
}

// ---------------------------------------------------------------------------
// Host extensions (tier 3): Python callbacks at the engine's hook points.
// ---------------------------------------------------------------------------

/// The message a raised Python exception becomes: the hook's failure
/// message, which latches like a C hook's negative return.
fn py_message(error: PyErr) -> String {
    error.to_string()
}

/// The error for a decision mapping that lacks a required field.
fn missing_field(name: &str) -> String {
    format!("the decision has no `{name}` field")
}

/// Reads one required field from a decision mapping.
fn require_field<'py>(answer: &Bound<'py, PyAny>, name: &str) -> Result<Bound<'py, PyAny>, String> {
    match answer.get_item(name) {
        Ok(item) => Ok(item),
        Err(_) => Err(missing_field(name)),
    }
}

/// Reads one optional field from a decision mapping.
fn optional_field<'py>(
    answer: &Bound<'py, PyAny>,
    name: &str,
) -> Result<Option<Bound<'py, PyAny>>, String> {
    match answer.get_item(name) {
        Ok(item) if item.is_none() => Ok(None),
        Ok(item) => Ok(Some(item)),
        Err(_) => Ok(None),
    }
}

/// Converts one attribute value: bool first — a Python bool is an int
/// too — then int, then string.
fn attr_from_py(value: &Bound<'_, PyAny>) -> Result<AttrValue, String> {
    if value.is_instance_of::<PyBool>() {
        return value
            .extract::<bool>()
            .map(AttrValue::Bool)
            .map_err(py_message);
    }
    if let Ok(int) = value.extract::<i64>() {
        return Ok(AttrValue::Int(int));
    }
    value
        .extract::<String>()
        .map(AttrValue::Str)
        .map_err(py_message)
}

/// Converts a Python mapping of attributes into the engine's list, in
/// the mapping's order. Accepts a mapping from attribute names to
/// values, or a sequence of `(name, value)` pairs.
fn attrs_from_py(value: &Bound<'_, PyAny>) -> Result<Vec<(safe::Name, AttrValue)>, String> {
    if let Ok(pairs) = value.extract::<Vec<(String, Bound<'_, PyAny>)>>() {
        return pairs
            .into_iter()
            .map(|(name, value)| attr_from_py(&value).map(|value| (name.into(), value)))
            .collect();
    }
    let pairs = entry_pairs(Some(value), "attrs").map_err(py_message)?;
    pairs
        .into_iter()
        .map(|(name, value)| attr_from_py(&value).map(|value| (name.into(), value)))
        .collect()
}

/// Reads a block-start consume: `whole_line` or `rest` on its own,
/// or `("columns", n)` / `("claim", n)` as a pair.
fn start_consume_from_py(value: &Bound<'_, PyAny>) -> Result<StartConsume, String> {
    if let Ok(name) = value.extract::<String>() {
        return match name.as_str() {
            "whole_line" => Ok(StartConsume::WholeLine),
            "rest" => Ok(StartConsume::Rest),
            other => Err(format!("unknown block-start consume {other:?}")),
        };
    }
    let (name, columns) = value.extract::<(String, u32)>().map_err(py_message)?;
    match name.as_str() {
        "columns" => Ok(StartConsume::Columns(columns)),
        "claim" => Ok(StartConsume::Claim(columns)),
        other => Err(format!("unknown block-start consume {other:?}")),
    }
}

/// Reads a block-start decision from the mapping Python returned.
/// `kind` is optional when `consume` is `("claim", bytes)` (where
/// `bytes` counts UTF-8 bytes per decision 0035) and required otherwise.
fn start_from_py(answer: &Bound<'_, PyAny>) -> Result<StartDecision, String> {
    let consume = start_consume_from_py(&require_field(answer, "consume")?)?;
    let kind = if matches!(consume, StartConsume::Claim(_)) {
        match optional_field(answer, "kind")? {
            Some(value) => value.extract::<String>().map_err(py_message)?,
            None => String::new(),
        }
    } else {
        require_field(answer, "kind")?
            .extract::<String>()
            .map_err(py_message)?
    };
    Ok(StartDecision {
        consume,
        kind,
        attrs: match optional_field(answer, "attrs")? {
            Some(value) => attrs_from_py(&value)?,
            None => Vec::new(),
        },
    })
}

/// Reads a block-continue consume: `whole_line` or `rest` on its own,
/// or `("columns", n)` as a pair.
fn continue_consume_from_py(value: &Bound<'_, PyAny>) -> Result<ContinueConsume, String> {
    if let Ok(name) = value.extract::<String>() {
        return match name.as_str() {
            "whole_line" => Ok(ContinueConsume::WholeLine),
            "rest" => Ok(ContinueConsume::Rest),
            other => Err(format!("unknown block-continue consume {other:?}")),
        };
    }
    let (name, columns) = value.extract::<(String, u32)>().map_err(py_message)?;
    match name.as_str() {
        "columns" => Ok(ContinueConsume::Columns(columns)),
        other => Err(format!("unknown block-continue consume {other:?}")),
    }
}

/// Reads a block-continue decision: `{"consume": "close_line"}` closes
/// the block and consumes the line; other `{"consume": ...}` shapes
/// keep the block open. Python's `None` declines and never reaches
/// here.
fn continue_from_py(answer: &Bound<'_, PyAny>) -> Result<ContinueDecision, String> {
    let consume = require_field(answer, "consume")?;
    if consume.extract::<String>().ok().as_deref() == Some("close_line") {
        return Ok(ContinueDecision::CloseLine);
    }
    Ok(ContinueDecision::Keep(continue_consume_from_py(&consume)?))
}

/// The byte length of the first `count` characters of `text`; a count
/// past the end takes the whole text (`u32::MAX` stays the
/// The line the last inline trigger call converted: its id, the Python
/// string, and the last byte offset with its character count. Every
/// trigger on a line reuses the string, and the count advances from the
/// last offset, so a long line full of triggers costs one copy and one
/// walk, not one per trigger.
struct TriggerLineCache {
    line_id: u64,
    text: Py<PyString>,
    byte: usize,
    chars: usize,
}

impl TriggerLineCache {
    /// The Python string for `text` and the character offset of byte
    /// `at`, refreshing `slot` when the line changed.
    fn get(
        slot: &mut Option<TriggerLineCache>,
        py: Python<'_>,
        line_id: u64,
        text: &str,
        at: usize,
    ) -> (Py<PyString>, usize) {
        if !matches!(slot, Some(entry) if entry.line_id == line_id) {
            *slot = Some(TriggerLineCache {
                line_id,
                text: PyString::new(py, text).unbind(),
                byte: 0,
                chars: 0,
            });
        }
        let entry = slot.as_mut().expect("filled above");
        if at < entry.byte {
            entry.byte = 0;
            entry.chars = 0;
        }
        entry.chars += text[entry.byte..at].chars().count();
        entry.byte = at;
        (entry.text.clone_ref(py), entry.chars)
    }
}

/// "everything" a claim may ask for).
fn chars_to_bytes(text: &str, count: u32) -> u32 {
    match text.char_indices().nth(count as usize) {
        Some((at, _)) => u32::try_from(at).unwrap_or(u32::MAX),
        None if count == u32::MAX => u32::MAX,
        None => u32::try_from(text.len()).unwrap_or(u32::MAX),
    }
}

/// Reads a bracket claim from the mapping Python returned.
fn bracket_from_py(answer: &Bound<'_, PyAny>) -> Result<BracketClaim, String> {
    Ok(BracketClaim {
        kind: require_field(answer, "kind")?
            .extract::<String>()
            .map_err(py_message)?,
        attrs: match optional_field(answer, "attrs")? {
            Some(value) => attrs_from_py(&value)?,
            None => Vec::new(),
        },
        end: require_field(answer, "end")?
            .extract::<u32>()
            .map_err(py_message)?,
    })
}

/// Reads an `inline_trigger` answer: a kind name tags the delimiter
/// run at the cursor; a mapping `{"kind": ..., "take": n, "attrs":
/// {...}}` claims `take` characters from the cursor as one node; a
/// mapping with `"open": n` in place of `"take"` takes `n` characters
/// ending with `[` as a bracket's marker, and the content up to the
/// matching `]` becomes the node's children.
fn trigger_from_py(answer: &Bound<'_, PyAny>) -> Result<TriggerDecision, String> {
    if let Ok(kind) = answer.extract::<String>() {
        return Ok(TriggerDecision::Delimiter(kind));
    }
    if let Some(open) = optional_field(answer, "open")? {
        if optional_field(answer, "take")?.is_some() {
            return Err("the trigger claim has both 'take' and 'open'".to_string());
        }
        return Ok(TriggerDecision::Bracket(NodeClaim {
            kind: require_field(answer, "kind")?
                .extract::<String>()
                .map_err(py_message)?,
            attrs: match optional_field(answer, "attrs")? {
                Some(value) => attrs_from_py(&value)?,
                None => Vec::new(),
            },
            take: open.extract::<u32>().map_err(py_message)?,
        }));
    }
    Ok(TriggerDecision::Node(NodeClaim {
        kind: require_field(answer, "kind")?
            .extract::<String>()
            .map_err(py_message)?,
        attrs: match optional_field(answer, "attrs")? {
            Some(value) => attrs_from_py(&value)?,
            None => Vec::new(),
        },
        take: require_field(answer, "take")?
            .extract::<u32>()
            .map_err(py_message)?,
    }))
}

/// Converts one engine attribute value to Python.
fn value_to_py(py: Python<'_>, value: &AttrValue) -> Py<PyAny> {
    match value {
        AttrValue::Bool(flag) => (*flag)
            .into_bound_py_any(py)
            .expect("a bool converts")
            .unbind(),
        AttrValue::Int(int) => (*int)
            .into_bound_py_any(py)
            .expect("an int converts")
            .unbind(),
        AttrValue::Str(text) => text
            .as_str()
            .into_bound_py_any(py)
            .expect("a str converts")
            .unbind(),
    }
}

/// Checks a callback argument is callable, for a clear error at
/// construction instead of a failure at the hook.
fn callable(
    py: Python<'_>,
    extension: &str,
    name: &str,
    hook: Option<Py<PyAny>>,
) -> PyResult<Option<Py<PyAny>>> {
    match hook {
        Some(hook) if hook.bind(py).is_callable() => Ok(Some(hook)),
        Some(_) => Err(ZMarkError::new_err(format!(
            "extension {extension:?}: the {name} callback is not callable"
        ))),
        None => Ok(None),
    }
}

/// Maps a binding-side message — bad declared data, a bad decision
/// shape — onto the binding's one exception type.
fn binding_error(message: String) -> PyErr {
    ZMarkError::new_err(message)
}

/// Maps a [`HostError`] — invalid declared data, or a duplicate name
/// — onto the binding's one exception type.
fn host_error(error: HostError) -> PyErr {
    ZMarkError::new_err(error.to_string())
}

/// The optional Python callbacks, stored by hook.
#[derive(Default)]
struct PyHooks {
    init: Option<Py<PyAny>>,
    block_start_look: Option<Py<PyAny>>,
    block_start: Option<Py<PyAny>>,
    block_continue: Option<Py<PyAny>>,
    block_close: Option<Py<PyAny>>,
    inline_trigger: Option<Py<PyAny>>,
    inline_bracket: Option<Py<PyAny>>,
    post_process: Option<Py<PyAny>>,
    render: Option<Py<PyAny>>,
    render_override: Option<Py<PyAny>>,
    render_kind: Option<Py<PyAny>>,
    begin_render: Option<Py<PyAny>>,
    document_suffix: Option<Py<PyAny>>,
    fill_slot: Option<Py<PyAny>>,
}

/// Reads `(name, value)` entries that may arrive as a list of pairs or
/// as a mapping from names to values; `what` names the collection in
/// the error message.
fn entry_pairs<'py>(
    entries: Option<&Bound<'py, PyAny>>,
    what: &str,
) -> PyResult<Vec<(String, Bound<'py, PyAny>)>> {
    let Some(entries) = entries else {
        return Ok(Vec::new());
    };
    if entries.is_instance_of::<PyDict>() {
        let dict = entries.cast::<PyDict>()?;
        let mut out = Vec::new();
        for (name, value) in dict.iter() {
            let name: String = name
                .extract()
                .map_err(|_| binding_error(format!("every {what} name must be a string")))?;
            out.push((name, value));
        }
        return Ok(out);
    }
    entries
        .extract::<Vec<(String, Bound<'py, PyAny>)>>()
        .map_err(|_| {
            binding_error(format!(
                "the {what} must be a mapping or a list of (name, value) pairs"
            ))
        })
}

/// Reads the declared kinds. Each entry maps a kind name either to a
/// mapping with the optional `attrs`, `container` and `inline_text`
/// fields, or to a list of attribute names (an inline kind). The
/// collection of entries itself may be a list of `(name, shape)`
/// pairs or a mapping from kind names to shapes.
fn kinds_from_py(kinds: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<KindDecl>> {
    let mut out = Vec::new();
    for (name, shape) in entry_pairs(kinds, "kinds")? {
        let (container, inline_text, attrs) = if shape.is_instance_of::<PyList>() {
            (false, true, shape.extract::<Vec<String>>()?)
        } else if shape.is_instance_of::<PyDict>() {
            (
                optional_flag(&shape, "container")?,
                optional_flag(&shape, "inline_text")?,
                optional_names(&shape)?,
            )
        } else {
            return Err(ZMarkError::new_err(format!(
                "the kind {name:?} must be a list of attribute names or a mapping"
            )));
        };
        out.push(KindDecl {
            kind: name,
            container,
            inline_text,
            attrs,
        });
    }
    Ok(out)
}

/// Reads an optional bool field from a kind mapping.
fn optional_flag(shape: &Bound<'_, PyAny>, name: &str) -> PyResult<bool> {
    match optional_field(shape, name).map_err(binding_error)? {
        Some(value) => value.extract::<bool>(),
        None => Ok(false),
    }
}

/// Reads the optional `attrs` field from a kind mapping.
fn optional_names(shape: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    match optional_field(shape, "attrs").map_err(binding_error)? {
        Some(value) => value.extract::<Vec<String>>(),
        None => Ok(Vec::new()),
    }
}

/// Reads an option value: a `bool` (checked first, since Python's
/// `bool` is an `int`), a `str`, or an `int` or `float`.
fn option_from_py(value: &Bound<'_, PyAny>) -> PyResult<OptionValue> {
    if value.is_instance_of::<PyBool>() {
        return Ok(OptionValue::Bool(value.extract::<bool>()?));
    }
    if let Ok(text) = value.extract::<String>() {
        return Ok(OptionValue::String(text));
    }
    if let Ok(number) = value.extract::<f64>() {
        return Ok(OptionValue::Number(number));
    }
    Err(ZMarkError::new_err(
        "an option value must be a str, a bool or a number",
    ))
}

/// The option values as the `init` callback receives them: a dict
/// from option name to value.
fn options_to_py<'py>(
    py: Python<'py>,
    values: &[(String, OptionValue)],
) -> PyResult<Bound<'py, PyDict>> {
    let dict = PyDict::new(py);
    for (name, value) in values {
        match value {
            OptionValue::String(text) => dict.set_item(name, text)?,
            OptionValue::Bool(flag) => dict.set_item(name, *flag)?,
            OptionValue::Number(number) => dict.set_item(name, *number)?,
        }
    }
    Ok(dict)
}

/// Reads the declared options: a mapping from option name to default.
fn option_decls_from_py(options: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<OptionDecl>> {
    let mut out = Vec::new();
    for (name, default) in entry_pairs(options, "option")? {
        out.push(OptionDecl {
            name,
            default: option_from_py(&default)?,
        });
    }
    Ok(out)
}

/// Reads the declared incremental class.
fn incremental_from_py(incremental: Option<&str>) -> PyResult<Incremental> {
    match incremental {
        None => Ok(Incremental::FullParse),
        Some(name) => safe::incremental_from_name(name).ok_or_else(|| {
            ZMarkError::new_err(format!(
                "unknown incremental class {name:?}; valid classes: full_parse, block_local, block_local_pass"
            ))
        }),
    }
}

/// Reads the declared inline triggers: each one byte long.
fn triggers_from_py(triggers: Option<Vec<String>>) -> PyResult<Vec<u8>> {
    let mut out = Vec::new();
    for trigger in triggers.unwrap_or_default() {
        let bytes = trigger.as_bytes();
        if bytes.len() != 1 {
            return Err(ZMarkError::new_err(format!(
                "an inline trigger must be one byte, got {trigger:?}"
            )));
        }
        out.push(bytes[0]);
    }
    Ok(out)
}

/// A host extension: Python callbacks the engine calls at its
/// extension points, the tier-3 counterpart of a built-in. Register
/// it on `Options` with `enable_host`.
///
/// Declare the node kinds the extension can open or claim — `kinds`
/// maps a kind name to a mapping with optional `attrs` (attribute
/// names), `container` and `inline_text` flags, or to just a list of
/// attribute names (an inline kind) — and the inline trigger bytes
/// (`triggers`, each one byte). Both are validated when the extension
/// is enabled, as a manifest would be.
///
/// Every callback is optional; an absent callback declines:
///
/// Declare options with `options`, a mapping from option name to its
/// default (a `str`, `bool` or number); `Options.set_extension_option`
/// sets a value, and `init` receives them all. Declare `incremental`
/// as `"block_local"` or `"block_local_pass"` when the hooks keep no
/// state between top-level blocks, so editor updates stay incremental;
/// the default, `"full_parse"`, is always correct.
///
/// - `init(options)` — called once per parse before any other hook,
///   with a dict of every declared option's value.
/// - `block_start_look(line, indented, column)` — return whether the
///   extension might start a block on this line.
/// - `block_start(line, indented, column, container)` — return a
///   decision or `None` to decline. The decision is a mapping with
///   `consume` (`"whole_line"`, `("columns", n)`, `"rest"` or
///   `("claim", n)` — a claim marks the deepest plain container
///   instead of opening a block), `kind` and optional `attrs`.
/// - `block_continue(line, indented, column, blank)` — return
///   `{"consume": "whole_line" | ("columns", n) | "rest"}` to keep the
///   block open, `{"consume": "close_line"}` to close it and consume
///   the line (a closing fence), or `None` to decline: the line then
///   goes to the built-in parser as the block's child content.
/// - `block_close()` — return the block's whole HTML, or `None` to
///   render the children as a plain container's children.
/// - `inline_trigger(text, column)` — return the kind to tag the run
///   at the cursor with, a claim `{"kind": ..., "take": n, "attrs":
///   {...}}` that turns the `n` characters from the cursor into one
///   node, a bracket `{"kind": ..., "open": n, "attrs": {...}}` whose
///   `n` characters, ending with `[` (such as `^[`), open content that
///   runs to the matching `]`, across lines, as the node's children,
///   or `None` to leave the character as text. `text` is a window
///   around the trigger byte: the whole line when it is 4 KiB of UTF-8
///   or shorter, and on a longer line every whole character within
///   2 KiB of UTF-8 of the trigger byte on each side, and never more
///   than 4 KiB on either side. `column` and `n` count characters
///   (code points) within that window, as `str` indexes, so
///   `text[column:]` is the rest of the trigger window.
/// - `inline_bracket(text)` — return a claim `{"kind": ..., "end":
///   n, "attrs": {...}}` — the content length to keep as the node's
///   children, in characters — or `None` to leave the group as text.
/// - `post_process(text)` — return the replacement for one text
///   node's contents, or `None` to leave it unchanged.
/// - `render(kind, attrs, children)` — return the extension node's
///   whole HTML, or `None` to render nothing.
/// - `render_override(kind, attrs, children)` — return a claimed core
///   node's whole HTML, or `None` to fall back to the built-in; the
///   children arrive pre-rendered and the returned HTML is appended.
/// - `render_kind(kind, attrs, children, span)` — renders any node of a
///   kind listed in `render_kinds` (core kinds such as `"link"` or
///   `"paragraph"`, or another extension's kinds): return its whole
///   HTML, or `None` to let it render as usual. `attrs` hold the
///   node's data (a link's `destination`, raw HTML's `literal`),
///   `children` is a list of `(kind, html)` pairs, and `span` is the
///   node's `(start, end)` in the source, in characters, so
///   `source[start:end]` is the node as written.
/// - `begin_render()` — called at the start of every render.
/// - `document_suffix()` — return HTML to follow the document's last
///   block, or `None`.
/// - `fill_slot(key)` — once the render is over, return the HTML for a
///   slot a render hook left (`"\0" + key + "\0"`), or `None` to let
///   the next extension fill it.
///
/// A hook may parse and render another document, with these options
/// or others; that render calls `begin_render` and fills its own
/// slots before the outer one goes on. Callbacks that collect during a
/// render keep one collection per open render, and per thread when
/// documents render on several.
///
/// `front_matter` claims a front matter delimiter such as `"---"`.
///
/// Attributes are strings, ints or bools in, strings, ints or bools
/// out. A callback that raises fails the extension: it declines for
/// the rest of the parse and its message surfaces as a document
/// problem, like a C hook's negative return.
#[pyclass]
struct HostExtension {
    /// The extension's name: how it registers, and the prefix its
    /// problems carry.
    #[pyo3(get)]
    name: String,
    /// The declared kinds.
    kinds: Vec<KindDecl>,
    /// The declared inline trigger bytes.
    triggers: Vec<u8>,
    /// The declared options, with their defaults.
    options: Vec<OptionDecl>,
    /// The declared incremental class.
    incremental: Incremental,
    /// The claimed front matter delimiter, if any.
    front_matter: Option<String>,
    /// The node kinds `render_kind` renders.
    render_kinds: Vec<String>,
    /// The optional Python callbacks, by hook.
    hooks: PyHooks,
}

impl HostExtension {
    /// Builds the closure surface from the callables and hands the
    /// extension to the safe module, which validates the declared
    /// data the same way it validates a tier-2 manifest.
    fn to_extension(&self) -> Result<Arc<dyn Extension>, HostError> {
        let hooks = &self.hooks;
        SafeHostExtension::from_hooks(
            self.name.clone(),
            self.kinds.clone(),
            self.triggers.clone(),
            {
                let mut built = HostHooks::default();
                built.options = self.options.clone();
                built.incremental = self.incremental;
                built.init = hooks.init.clone().map(|hook| -> InitHook {
                    Box::new(move |values: &[(String, OptionValue)]| {
                        Python::attach(|py| {
                            let options = options_to_py(py, values).map_err(py_message)?;
                            hook.bind(py)
                                .call1((options,))
                                .map(|_| ())
                                .map_err(py_message)
                        })
                    })
                });
                built.block_start_look = hooks.block_start_look.clone().map(|hook| -> LookHook {
                    Box::new(move |line: &str, indented: bool, column: u32| {
                        Python::attach(|py| {
                            hook.bind(py)
                                .call1((line, indented, column))
                                .map_err(py_message)?
                                .extract::<bool>()
                                .map_err(py_message)
                        })
                    })
                });
                built.block_start = hooks.block_start.clone().map(|hook| -> StartHook {
                    Box::new(
                        move |line: &str, indented: bool, column: u32, container: Option<&str>| {
                            Python::attach(|py| {
                                let answer = hook
                                    .bind(py)
                                    .call1((line, indented, column, container))
                                    .map_err(py_message)?;
                                if answer.is_none() {
                                    return Ok(None);
                                }
                                start_from_py(&answer)
                                    .map(Some)
                                    .map_err(|message| format!("block-start: {message}"))
                            })
                        },
                    )
                });
                built.block_continue = hooks.block_continue.clone().map(|hook| -> ContinueHook {
                    Box::new(
                        move |line: &str, indented: bool, column: u32, blank: bool| {
                            Python::attach(|py| {
                                let answer = hook
                                    .bind(py)
                                    .call1((line, indented, column, blank))
                                    .map_err(py_message)?;
                                if answer.is_none() {
                                    return Ok(None);
                                }
                                continue_from_py(&answer)
                                    .map(Some)
                                    .map_err(|message| format!("block-continue: {message}"))
                            })
                        },
                    )
                });
                built.block_close = hooks.block_close.clone().map(|hook| -> CloseHook {
                    Box::new(move || {
                        Python::attach(|py| {
                            hook.bind(py)
                                .call0()
                                .map_err(py_message)?
                                .extract::<Option<String>>()
                                .map_err(py_message)
                        })
                    })
                });
                built.inline_trigger = hooks.inline_trigger.clone().map(|hook| -> TriggerHook {
                    // The line the last call converted, reused by every
                    // trigger on it (see `TriggerLineCache`).
                    let cache: std::sync::Mutex<Option<TriggerLineCache>> =
                        std::sync::Mutex::new(None);
                    Box::new(move |text: &str, column: u32, line_id: u64| {
                        // The cursor and a claim's `take` cross in
                        // characters, the units a Python `str` indexes by.
                        let mut at = (column as usize).min(text.len());
                        while !text.is_char_boundary(at) {
                            at -= 1;
                        }
                        Python::attach(|py| {
                            let (line, chars) = {
                                let mut cache = cache.lock().map_err(|_| {
                                    "inline-trigger: the line cache is poisoned".to_owned()
                                })?;
                                TriggerLineCache::get(&mut cache, py, line_id, text, at)
                            };
                            let answer = hook.bind(py).call1((line, chars)).map_err(py_message)?;
                            if answer.is_none() {
                                return Ok(None);
                            }
                            let decision = trigger_from_py(&answer)
                                .map_err(|message| format!("inline-trigger: {message}"))?;
                            Ok(Some(match decision {
                                TriggerDecision::Node(mut claim) => {
                                    claim.take = chars_to_bytes(&text[at..], claim.take);
                                    TriggerDecision::Node(claim)
                                }
                                TriggerDecision::Bracket(mut claim) => {
                                    claim.take = chars_to_bytes(&text[at..], claim.take);
                                    TriggerDecision::Bracket(claim)
                                }
                                delimiter @ TriggerDecision::Delimiter(_) => delimiter,
                            }))
                        })
                    })
                });
                built.inline_bracket = hooks.inline_bracket.clone().map(|hook| -> BracketHook {
                    Box::new(move |text: &str| {
                        Python::attach(|py| {
                            let answer = hook.bind(py).call1((text,)).map_err(py_message)?;
                            if answer.is_none() {
                                return Ok(None);
                            }
                            let mut claim = bracket_from_py(&answer)
                                .map_err(|message| format!("inline-bracket: {message}"))?;
                            // `end` counts characters, as `str` does.
                            claim.end = chars_to_bytes(text, claim.end);
                            Ok(Some(claim))
                        })
                    })
                });
                built.post_process = hooks.post_process.clone().map(|hook| -> PostHook {
                    Box::new(move |text: &str| {
                        Python::attach(|py| {
                            hook.bind(py)
                                .call1((text,))
                                .map_err(py_message)?
                                .extract::<Option<String>>()
                                .map_err(py_message)
                        })
                    })
                });
                built.render = hooks.render.clone().map(|hook| -> RenderNodeHook {
                    Box::new(
                        move |kind: &str, attrs: &[(String, String)], children: &str| {
                            Python::attach(|py| {
                                let mapping = PyDict::new(py);
                                for (name, value) in attrs {
                                    mapping.set_item(name, value).map_err(py_message)?;
                                }
                                hook.bind(py)
                                    .call1((kind, mapping, children))
                                    .map_err(py_message)?
                                    .extract::<Option<String>>()
                                    .map_err(py_message)
                            })
                        },
                    )
                });
                built.render_override = hooks.render_override.clone().map(|hook| -> OverrideHook {
                    Box::new(
                        move |node: &CoreNode<'_>, children: &[String], out: &mut String| {
                            Python::attach(|py| {
                                let mapping = PyDict::new(py);
                                for (name, value) in node.attrs {
                                    mapping
                                        .set_item(name.as_str(), value_to_py(py, value))
                                        .map_err(py_message)?;
                                }
                                let answer = hook
                                    .bind(py)
                                    .call1((node.kind, mapping, children))
                                    .map_err(py_message)?;
                                let html =
                                    answer.extract::<Option<String>>().map_err(py_message)?;
                                if let Some(html) = html {
                                    out.push_str(&html);
                                    return Ok(true);
                                }
                                Ok(false)
                            })
                        },
                    )
                });
                built.front_matter_delimiter = self.front_matter.clone();
                built.render_kinds = self.render_kinds.clone();
                built.span_units = SpanUnits::Chars;
                built.render_kind = hooks.render_kind.clone().map(|hook| -> RenderKindHook {
                    Box::new(
                        move |node: &CoreNode<'_>,
                              span: (usize, usize),
                              children: &[(String, String)]| {
                            Python::attach(|py| {
                                let mapping = PyDict::new(py);
                                for (name, value) in node.attrs {
                                    mapping
                                        .set_item(name.as_str(), value_to_py(py, value))
                                        .map_err(py_message)?;
                                }
                                hook.bind(py)
                                    .call1((node.kind, mapping, children.to_vec(), span))
                                    .map_err(py_message)?
                                    .extract::<Option<String>>()
                                    .map_err(py_message)
                            })
                        },
                    )
                });
                built.begin_render = hooks.begin_render.clone().map(|hook| -> BeginRenderHook {
                    Box::new(move || {
                        Python::attach(|py| hook.bind(py).call0().map(|_| ()).map_err(py_message))
                    })
                });
                built.document_suffix = hooks.document_suffix.clone().map(|hook| -> SuffixHook {
                    Box::new(move || {
                        Python::attach(|py| {
                            hook.bind(py)
                                .call0()
                                .map_err(py_message)?
                                .extract::<Option<String>>()
                                .map_err(py_message)
                        })
                    })
                });
                built.fill_slot = hooks.fill_slot.clone().map(|hook| -> FillSlotHook {
                    Box::new(move |key: &str| {
                        Python::attach(|py| {
                            hook.bind(py)
                                .call1((key,))
                                .map_err(py_message)?
                                .extract::<Option<String>>()
                                .map_err(py_message)
                        })
                    })
                });
                built
            },
        )
        .map(|extension| Arc::new(extension) as Arc<dyn Extension>)
    }
}

#[pymethods]
impl HostExtension {
    /// Declares and collects the extension; validated at
    /// `Options.enable_host`. The class docstring documents each
    /// callback's contract.
    #[new]
    #[pyo3(signature = (
        name,
        kinds = None,
        triggers = None,
        *,
        options = None,
        incremental = None,
        init = None,
        block_start_look = None,
        block_start = None,
        block_continue = None,
        block_close = None,
        inline_trigger = None,
        inline_bracket = None,
        post_process = None,
        render = None,
        render_override = None,
        front_matter = None,
        render_kinds = None,
        render_kind = None,
        begin_render = None,
        document_suffix = None,
        fill_slot = None,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        py: Python<'_>,
        name: String,
        kinds: Option<&Bound<'_, PyAny>>,
        triggers: Option<Vec<String>>,
        options: Option<&Bound<'_, PyAny>>,
        incremental: Option<&str>,
        init: Option<Py<PyAny>>,
        block_start_look: Option<Py<PyAny>>,
        block_start: Option<Py<PyAny>>,
        block_continue: Option<Py<PyAny>>,
        block_close: Option<Py<PyAny>>,
        inline_trigger: Option<Py<PyAny>>,
        inline_bracket: Option<Py<PyAny>>,
        post_process: Option<Py<PyAny>>,
        render: Option<Py<PyAny>>,
        render_override: Option<Py<PyAny>>,
        front_matter: Option<String>,
        render_kinds: Option<Vec<String>>,
        render_kind: Option<Py<PyAny>>,
        begin_render: Option<Py<PyAny>>,
        document_suffix: Option<Py<PyAny>>,
        fill_slot: Option<Py<PyAny>>,
    ) -> PyResult<Self> {
        let hooks = PyHooks {
            init: callable(py, &name, "init", init)?,
            block_start_look: callable(py, &name, "block_start_look", block_start_look)?,
            block_start: callable(py, &name, "block_start", block_start)?,
            block_continue: callable(py, &name, "block_continue", block_continue)?,
            block_close: callable(py, &name, "block_close", block_close)?,
            inline_trigger: callable(py, &name, "inline_trigger", inline_trigger)?,
            inline_bracket: callable(py, &name, "inline_bracket", inline_bracket)?,
            post_process: callable(py, &name, "post_process", post_process)?,
            render: callable(py, &name, "render", render)?,
            render_override: callable(py, &name, "render_override", render_override)?,
            render_kind: callable(py, &name, "render_kind", render_kind)?,
            begin_render: callable(py, &name, "begin_render", begin_render)?,
            document_suffix: callable(py, &name, "document_suffix", document_suffix)?,
            fill_slot: callable(py, &name, "fill_slot", fill_slot)?,
        };
        Ok(Self {
            name,
            kinds: kinds_from_py(kinds)?,
            triggers: triggers_from_py(triggers)?,
            options: option_decls_from_py(options)?,
            incremental: incremental_from_py(incremental)?,
            front_matter,
            render_kinds: render_kinds.unwrap_or_default(),
            hooks,
        })
    }
}

/// Parses and renders in one call, as plain CommonMark. The
/// convenient path for callers who only want HTML; the `options` form
/// of the same call enables built-ins. With options, sources up to
/// 64 KiB convert in working storage the options keep between calls.
#[pyfunction]
#[pyo3(signature = (source, options=None))]
fn render_html(source: &str, options: Option<&Options>) -> PyResult<String> {
    let options = options.map(|options| &options.inner);
    safe::render_html(source, options).map_err(parse_error)
}

/// Parses and renders in one call, in the format named `format`:
/// `"html"`, `"json"`, `"mdast"` or `"commonmark"`, the names the CLI's
/// `--format` takes. `pretty` indents the JSON and mdast output.
///
/// Raises `ZMarkError` on an unknown format name, a source over the
/// input limit, or an engine panic.
#[pyfunction]
#[pyo3(signature = (source, format, options=None, *, pretty=false))]
fn render(source: &str, format: &str, options: Option<&Options>, pretty: bool) -> PyResult<String> {
    let format = Format::from_name(format).ok_or_else(|| {
        ZMarkError::new_err(format!(
            "unknown format \"{format}\"; use html, json, mdast or commonmark"
        ))
    })?;
    let options = options.map(|options| &options.inner);
    safe::render(source, options, format, pretty).map_err(parse_error)
}

/// The extension module Python imports as `zmark._zmark`.
#[pymodule]
fn _zmark(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(version, module)?)?;
    module.add_function(wrap_pyfunction!(render_html, module)?)?;
    module.add_function(wrap_pyfunction!(render, module)?)?;
    module.add_class::<Options>()?;
    module.add_class::<Document>()?;
    module.add_class::<Problem>()?;
    module.add_class::<HostExtension>()?;
    module.add_class::<incremental::IncrementalDoc>()?;
    module.add_class::<incremental::IncrementalSnapshot>()?;
    module.add_class::<incremental::EagerEditReport>()?;
    module.add_class::<incremental::HtmlSplice>()?;
    module.add_class::<incremental::LazyInvalidation>()?;
    module.add("ZMarkError", module.py().get_type::<ZMarkError>())?;
    Ok(())
}
