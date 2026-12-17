//! The WebAssembly binding: JavaScript — and anything with a JS engine
//! and a WebAssembly runtime — speaks to the engine through the same
//! boundary the C ABI defines (decision 0028), via `zmark-ffi`'s safe
//! module. This crate contains no `unsafe`: it maps the safe Rust
//! contract onto JavaScript idioms, where an error becomes a thrown
//! `Error` and the input is always a JS string.
//!
//! The generated glue and TypeScript types live in `pkg/`, checked in
//! like the C header so callers never need the Rust toolchain to consume
//! them; `scripts/check.sh` verifies they are current (decision 0029).
//!
//! Host extensions register JavaScript callbacks at the engine's hook
//! points through `HostExtension` and `Options.enableHost`, the same
//! vocabulary the tier-2 adapter exposes and the other bindings share.

use js_sys::{Array, Function, Object, Reflect};
use wasm_bindgen::prelude::*;
use zmark_ffi::safe::{
    AttrValue, BeginRenderHook, BracketClaim, BracketHook, CloseHook, ContinueConsume,
    ContinueDecision, ContinueHook, CoreNode, FillSlotHook, Format,
    HostExtension as SafeHostExtension, HostHooks, Incremental, InitHook, KindDecl, LookHook,
    NodeClaim, OptionDecl, OptionValue, Options as SafeOptions, OverrideHook, OwnedDocument,
    PostHook, RenderKindHook, RenderNodeHook, SpanUnits, StartConsume, StartDecision, StartHook,
    SuffixHook, TriggerDecision, TriggerHook, incremental_from_name,
};

/// The engine version, as in the C header's `zmark_version`.
#[wasm_bindgen]
pub fn version() -> String {
    zmark_ffi::safe::version().to_string()
}

/// The parse options: which built-in extensions are registered.
///
/// `new` is plain CommonMark; `enableBuiltin` registers built-ins by
/// name — `tables`, `strikethrough`, `autolink`, `tasklist`,
/// `tagfilter`, `footnotes`, `front_matter`, `heading_identifiers`,
/// `description_lists`, `math`, `wiki_links`, `highlight`,
/// `smart_typography`, or the bundles `gfm` and `all`. An unknown name
/// throws with the valid names listed; a name registered twice does
/// nothing, so bundles and single names compose freely.
#[wasm_bindgen]
pub struct Options {
    inner: SafeOptions,
}

#[wasm_bindgen]
impl Options {
    /// Plain CommonMark, no extensions registered.
    #[wasm_bindgen(constructor)]
    pub fn new() -> Options {
        Options {
            inner: SafeOptions::new(),
        }
    }

    /// Registers a built-in extension by name.
    ///
    /// # Errors
    /// An unknown name, with the valid names in the message.
    #[wasm_bindgen(js_name = enableBuiltin)]
    pub fn enable_builtin(&mut self, name: &str) -> Result<(), JsError> {
        self.inner
            .enable_builtin(name)
            .map_err(|error| JsError::new(&error.to_string()))
    }

    /// Registers a host extension: JavaScript callbacks at the engine's
    /// hook points, the same vocabulary the tier-2 adapter exposes.
    ///
    /// The extension's declared data is validated exactly like a
    /// tier-2 manifest's, and its name is checked against the
    /// built-ins' and every earlier extension's.
    ///
    /// # Errors
    /// Invalid declared data — a reserved name, a malformed kind, a
    /// trigger that is not one byte — or a name already registered.
    #[wasm_bindgen(js_name = enableHost)]
    pub fn enable_host(&mut self, extension: &HostExtension) -> Result<(), JsError> {
        let host = extension
            .to_extension()
            .map_err(|error| JsError::new(&error.to_string()))?;
        self.inner
            .enable_host(host)
            .map(|_| ())
            .map_err(|error| JsError::new(&error.to_string()))
    }

    /// Loads a declarative extension package from memory and registers
    /// it: the text of its `extension.toml` and of its `spec.md`, as a
    /// page fetches or bundles them. The package renders exactly as it
    /// does in the CLI and every other binding.
    ///
    /// # Errors
    /// A manifest that fails validation, an empty spec, a package that
    /// is not declarative, or a name or kind already registered.
    #[wasm_bindgen(js_name = enablePackage)]
    pub fn enable_package(&mut self, manifest: &str, spec: &str) -> Result<(), JsError> {
        self.inner
            .enable_package(manifest, spec)
            .map(|_| ())
            .map_err(|error| JsError::new(&error.to_string()))
    }

    /// Sets an option of a registered extension (a loaded package or a
    /// host extension): a string, boolean or number of the declared
    /// type. The extension's `init` receives it on every parse.
    ///
    /// # Errors
    /// An unknown extension or option, or a value of another type.
    #[wasm_bindgen(js_name = setExtensionOption)]
    pub fn set_extension_option(
        &mut self,
        extension: &str,
        name: &str,
        value: &JsValue,
    ) -> Result<(), JsError> {
        let value = option_from_js(value).map_err(|message| JsError::new(&message))?;
        self.inner
            .set_extension_option(extension, name, value)
            .map(|_| ())
            .map_err(|error| JsError::new(&error.to_string()))
    }

    /// Enables built-in syntax highlighting for fenced code blocks in
    /// HTML output. Off by default.
    #[wasm_bindgen(js_name = enableHighlighting)]
    pub fn enable_highlighting(&mut self) {
        self.inner.enable_highlighting();
    }

    /// Sets a code highlighter for fenced blocks in HTML output,
    /// replacing any previous one. `highlight(code, language)` returns
    /// the inner HTML of the block's `<code>` element, escaping its own
    /// text, or `null` or `undefined` to render the block as plain code.
    /// A highlighter that throws renders that block as plain code, and
    /// the document's problems report the error.
    #[wasm_bindgen(js_name = setHighlighter)]
    pub fn set_highlighter(&mut self, highlight: &Function) {
        let index = table_index(highlight);
        self.inner
            .set_highlighter(Box::new(move |code: &str, language: &str| {
                let hook = table_call(index);
                let answer = hook
                    .call2(
                        &JsValue::UNDEFINED,
                        &JsValue::from(code),
                        &JsValue::from(language),
                    )
                    .map_err(js_message)?;
                if declined(&answer) {
                    return Ok(None);
                }
                answer
                    .as_string()
                    .map(Some)
                    .ok_or_else(|| "the highlighter must return a string or null".to_string())
            }));
    }

    /// The preset for untrusted Markdown: raw HTML omitted and
    /// container nesting limited to 100, with no extension registered
    /// and no input size limit.
    pub fn safe() -> Options {
        Options {
            inner: SafeOptions::safe(),
        }
    }

    /// Sets what the renderer does with raw HTML: `"allow"` (the
    /// default) passes it through, `"escape"` shows it as text,
    /// `"omit"` replaces it with `<!-- raw HTML omitted -->`.
    ///
    /// # Errors
    /// Any other name, with the valid names in the message.
    #[wasm_bindgen(js_name = setRawHtml)]
    pub fn set_raw_html(&mut self, policy: &str) -> Result<(), JsError> {
        self.inner
            .set_raw_html_named(policy)
            .map(|_| ())
            .map_err(|error| JsError::new(&error.to_string()))
    }

    /// Limits container nesting to `depth` block quotes, list items
    /// and block-holding extension blocks; a marker past the limit
    /// stays text.
    #[wasm_bindgen(js_name = setMaxNesting)]
    pub fn set_max_nesting(&mut self, depth: usize) {
        self.inner.set_max_nesting(depth);
    }

    /// Limits the input to `bytes` bytes of UTF-8: parsing, updating
    /// or rendering a longer source throws.
    #[wasm_bindgen(js_name = setMaxInputBytes)]
    pub fn set_max_input_bytes(&mut self, bytes: usize) {
        self.inner.set_max_input_bytes(bytes);
    }

    /// Limits highlighting to fenced code of at most `bytes` bytes of
    /// UTF-8: a longer block renders as plain code, and the highlighter
    /// is never called for it, so its code is never copied into
    /// JavaScript.
    #[wasm_bindgen(js_name = setMaxHighlightBytes)]
    pub fn set_max_highlight_bytes(&mut self, bytes: usize) {
        self.inner.set_max_highlight_bytes(bytes);
    }
}

impl Default for Options {
    fn default() -> Self {
        Self::new()
    }
}

/// One problem the parse noticed, with its span into the source.
///
/// Spans are byte offsets into the UTF-8 encoding of the source, the
/// same convention the core uses; JavaScript callers indexing the
/// source as UTF-16 should convert with `TextEncoder`.
#[wasm_bindgen]
pub struct Problem {
    message: String,
    start: usize,
    end: usize,
}

#[wasm_bindgen]
impl Problem {
    /// What the problem is, as one line.
    #[wasm_bindgen(getter)]
    pub fn message(&self) -> String {
        self.message.clone()
    }

    /// The span's start, as a byte offset into the source.
    #[wasm_bindgen(getter)]
    pub fn start(&self) -> usize {
        self.start
    }

    /// The span's end, exclusive, as a byte offset into the source.
    #[wasm_bindgen(getter)]
    pub fn end(&self) -> usize {
        self.end
    }
}

/// A parsed document: parse once, render or inspect many times.
///
/// The document owns everything it borrows; dropping it (letting the
/// JavaScript reference go) frees the parse. The options used at parse
/// time are remembered, so rendering needs no other argument and the
/// options object may be dropped first.
#[wasm_bindgen]
pub struct Document {
    inner: OwnedDocument,
    /// The changed byte ranges of the last `updateInPlace`; empty for
    /// a fresh parse.
    spans: Vec<(usize, usize)>,
}

/// The document an `update` returns: the same surface a parsed
/// `Document` has — `html`, `problems`, and another `update` — plus
/// the changed spans of the update that produced it, so an editor can
/// re-render only what moved.
#[wasm_bindgen]
pub struct UpdatedDocument {
    inner: OwnedDocument,
    spans: Vec<(usize, usize)>,
}

#[wasm_bindgen]
impl UpdatedDocument {
    /// The changed byte ranges of the update that produced this
    /// document, each as `[start, end]` bytes into the new source;
    /// the reparse window extends to block boundaries and covers the
    /// whole source on any fallback, so the pairs are a superset of
    /// the real edit, never a minimal diff. An update whose source is
    /// identical reports an empty list.
    #[wasm_bindgen(js_name = changedSpans)]
    pub fn changed_spans(&self) -> Vec<u32> {
        flat_spans(&self.spans)
    }

    /// The same changed ranges as [`changed_spans`](Self::changed_spans),
    /// each as `[start, end]` in UTF-16 code units: the offsets a
    /// JavaScript string, and so an editor or a Yjs document, indexes
    /// the new source by. The JSON tree's positions use the same
    /// units.
    #[wasm_bindgen(js_name = changedSpansUtf16)]
    pub fn changed_spans_utf16(&self) -> Vec<u32> {
        utf16_spans(&self.inner, &self.spans)
    }

    /// Updates this document to `new_source` in place, as
    /// `Document.updateInPlace` does; `changedSpans` then reports this
    /// update's ranges.
    ///
    /// # Errors
    /// A new source over the options' input limit, which leaves the
    /// document as it was; otherwise only an engine bug would throw
    /// here.
    #[wasm_bindgen(js_name = updateInPlace)]
    pub fn update_in_place(&mut self, new_source: &str) -> Result<(), JsError> {
        update_in_place(&mut self.inner, &mut self.spans, new_source)
    }

    /// The document's HTML, byte for byte as the Rust core renders it.
    ///
    /// # Errors
    /// Only an engine bug would throw here.
    pub fn html(&self) -> Result<String, JsError> {
        self.inner
            .render_html()
            .map_err(|error| JsError::new(&error.to_string()))
    }

    /// The document as the JSON tree format, as `Document.json` gives
    /// it.
    ///
    /// # Errors
    /// Only an engine bug would throw here.
    pub fn json(&self, pretty: Option<bool>) -> Result<String, JsError> {
        render_owned(&self.inner, Format::Json, pretty)
    }

    /// The document as mdast JSON, as `Document.mdast` gives it.
    ///
    /// # Errors
    /// Only an engine bug would throw here.
    pub fn mdast(&self, pretty: Option<bool>) -> Result<String, JsError> {
        render_owned(&self.inner, Format::Mdast, pretty)
    }

    /// The document as normalized Markdown, as `Document.commonMark`
    /// gives it.
    ///
    /// # Errors
    /// Only an engine bug would throw here.
    #[wasm_bindgen(js_name = commonMark)]
    pub fn common_mark(&self) -> Result<String, JsError> {
        render_owned(&self.inner, Format::CommonMark, None)
    }

    /// The problems the parse noticed, in document order.
    pub fn problems(&self) -> Vec<Problem> {
        self.inner
            .problems()
            .into_iter()
            .map(|problem| Problem {
                message: problem.message,
                start: problem.start,
                end: problem.end,
            })
            .collect()
    }

    /// Updates again from this document, chaining an edit sequence.
    ///
    /// # Errors
    /// Only an engine bug would throw here.
    pub fn update(&self, new_source: &str) -> Result<UpdatedDocument, JsError> {
        self.inner
            .update(new_source)
            .map(|updated| {
                let spans = updated.spans();
                UpdatedDocument {
                    inner: updated.into_document(),
                    spans,
                }
            })
            .map_err(|error| JsError::new(&error.to_string()))
    }
}

#[wasm_bindgen]
impl Document {
    /// Parses `source` as plain CommonMark. The `parse_with` form takes
    /// an options object with built-ins enabled; the two produce
    /// identical documents when no extension is registered.
    ///
    /// # Errors
    /// A source over the options' input limit; otherwise only an
    /// engine bug would throw here.
    #[wasm_bindgen(js_name = parse)]
    pub fn parse(source: &str) -> Result<Document, JsError> {
        Self::build(OwnedDocument::parse(source, None))
    }

    /// Parses `source` with the given options.
    ///
    /// # Errors
    /// A source over the options' input limit; otherwise only an
    /// engine bug would throw here.
    #[wasm_bindgen(js_name = parseWith)]
    pub fn parse_with(source: &str, options: &Options) -> Result<Document, JsError> {
        Self::build(OwnedDocument::parse(source, Some(&options.inner)))
    }

    fn build(
        inner: Result<OwnedDocument, zmark_ffi::safe::ParseError>,
    ) -> Result<Document, JsError> {
        inner
            .map(|inner| Document {
                inner,
                spans: Vec::new(),
            })
            .map_err(|error| JsError::new(&error.to_string()))
    }

    /// Produces the document for `new_source` by updating `self`, the
    /// way an editor drives the engine: the previous document stays
    /// usable until dropped, the returned document is value-identical
    /// to a fresh `parse`, and the changed spans describe what was
    /// reparsed or moved.
    ///
    /// The spans are `[start, end]` byte pairs into the new source;
    /// the reparse window extends to block boundaries and covers the
    /// whole source on any fallback, so treat them as a superset of
    /// the real edit, never as a minimal diff.
    ///
    /// # Errors
    /// A new source over the options' input limit; otherwise only an
    /// engine bug would throw here.
    pub fn update(&self, new_source: &str) -> Result<UpdatedDocument, JsError> {
        self.inner
            .update(new_source)
            .map(|updated| {
                let spans = updated.spans();
                UpdatedDocument {
                    inner: updated.into_document(),
                    spans,
                }
            })
            .map_err(|error| JsError::new(&error.to_string()))
    }

    /// Updates this document to `new_source` in place: the same
    /// document `update` returns, without a second one alongside it.
    /// The unchanged blocks move to the new source instead of being
    /// copied, so an editor that keeps only the newest document saves
    /// a copy and a free on every edit. `changedSpans` then reports
    /// this update's ranges.
    ///
    /// # Errors
    /// A new source over the options' input limit, which leaves the
    /// document as it was; otherwise only an engine bug would throw
    /// here.
    #[wasm_bindgen(js_name = updateInPlace)]
    pub fn update_in_place(&mut self, new_source: &str) -> Result<(), JsError> {
        update_in_place(&mut self.inner, &mut self.spans, new_source)
    }

    /// The changed byte ranges of the last `updateInPlace`, each as
    /// `[start, end]` bytes into the current source, as
    /// `UpdatedDocument.changedSpans` gives them; empty for a fresh
    /// parse.
    #[wasm_bindgen(js_name = changedSpans)]
    pub fn changed_spans(&self) -> Vec<u32> {
        flat_spans(&self.spans)
    }

    /// The same ranges as [`changed_spans`](Self::changed_spans) in
    /// UTF-16 code units, as `UpdatedDocument.changedSpansUtf16` gives
    /// them.
    #[wasm_bindgen(js_name = changedSpansUtf16)]
    pub fn changed_spans_utf16(&self) -> Vec<u32> {
        utf16_spans(&self.inner, &self.spans)
    }

    /// The document's HTML, byte for byte as the Rust core renders it.
    ///
    /// # Errors
    /// Only an engine bug would throw here.
    pub fn html(&self) -> Result<String, JsError> {
        self.inner
            .render_html()
            .map_err(|error| JsError::new(&error.to_string()))
    }

    /// The document as the JSON tree format, `zmark/tree@1`, byte for
    /// byte as `zmark render --format json` prints it (less the final
    /// line ending). `pretty` indents it.
    ///
    /// # Errors
    /// Only an engine bug would throw here.
    pub fn json(&self, pretty: Option<bool>) -> Result<String, JsError> {
        render_owned(&self.inner, Format::Json, pretty)
    }

    /// The document as mdast (unist) JSON, byte for byte as `zmark
    /// render --format mdast` prints it (less the final line ending).
    /// `pretty` indents it.
    ///
    /// # Errors
    /// Only an engine bug would throw here.
    pub fn mdast(&self, pretty: Option<bool>) -> Result<String, JsError> {
        render_owned(&self.inner, Format::Mdast, pretty)
    }

    /// The document as normalized Markdown from the CommonMark writer,
    /// byte for byte as `zmark format` prints it.
    ///
    /// # Errors
    /// Only an engine bug would throw here.
    #[wasm_bindgen(js_name = commonMark)]
    pub fn common_mark(&self) -> Result<String, JsError> {
        render_owned(&self.inner, Format::CommonMark, None)
    }

    /// The problems the parse noticed: broken references and similar
    /// issues the tree absorbed without changing the output, in
    /// document order.
    pub fn problems(&self) -> Vec<Problem> {
        self.inner
            .problems()
            .into_iter()
            .map(|problem| Problem {
                message: problem.message,
                start: problem.start,
                end: problem.end,
            })
            .collect()
    }
}

/// Parses and renders in one call, as plain CommonMark.
///
/// The convenient path for callers who only want HTML. The `renderHtml`
/// form of the same call takes an options object.
///
/// # Errors
/// Only an engine bug would throw here.
#[wasm_bindgen(js_name = renderHtml)]
pub fn render_html(source: &str) -> Result<String, JsError> {
    zmark_ffi::safe::render_html(source, None).map_err(|error| JsError::new(&error.to_string()))
}

/// Parses and renders in one call with the given options.
///
/// # Errors
/// A source over the options' input limit; otherwise only an engine
/// bug would throw here.
#[wasm_bindgen(js_name = renderHtmlWith)]
pub fn render_html_with(source: &str, options: &Options) -> Result<String, JsError> {
    zmark_ffi::safe::render_html(source, Some(&options.inner))
        .map_err(|error| JsError::new(&error.to_string()))
}

/// Renders an owned document in `format` for the two document types.
/// Changed spans as a flat `[start, end, ...]` list of byte offsets.
fn flat_spans(spans: &[(usize, usize)]) -> Vec<u32> {
    let mut flat = Vec::with_capacity(spans.len() * 2);
    for (start, end) in spans {
        // The spans index the new source, which is a JS string;
        // anything larger than u32 would not fit the buffer API.
        #[allow(clippy::cast_possible_truncation)]
        flat.push(*start as u32);
        #[allow(clippy::cast_possible_truncation)]
        flat.push(*end as u32);
    }
    flat
}

/// Changed spans as a flat list of UTF-16 offsets into `document`'s
/// source.
fn utf16_spans(document: &OwnedDocument, spans: &[(usize, usize)]) -> Vec<u32> {
    let bytes: Vec<usize> = spans
        .iter()
        .flat_map(|(start, end)| [*start, *end])
        .collect();
    zmark_ffi::safe::utf16_offsets(document.source(), &bytes)
        .into_iter()
        // A JS string's length fits in u32.
        .map(|offset| u32::try_from(offset).unwrap_or(u32::MAX))
        .collect()
}

/// Updates `document` in place and records the update's spans.
fn update_in_place(
    document: &mut OwnedDocument,
    spans: &mut Vec<(usize, usize)>,
    new_source: &str,
) -> Result<(), JsError> {
    match document.update_in_place(new_source) {
        Ok(changed) => {
            *spans = changed.iter().map(|span| (span.start, span.end)).collect();
            Ok(())
        }
        Err(error) => {
            // After a panic the document was parsed again in full, so,
            // as after a full-parse fallback, all of it changed. (The
            // WebAssembly build aborts instead; host builds get here.)
            if matches!(error, zmark_ffi::safe::ParseError::Panic(_)) {
                *spans = vec![(0, document.source().len())];
            }
            Err(JsError::new(&error.to_string()))
        }
    }
}

fn render_owned(
    document: &OwnedDocument,
    format: Format,
    pretty: Option<bool>,
) -> Result<String, JsError> {
    document
        .render(format, pretty.unwrap_or(false))
        .map_err(|error| JsError::new(&error.to_string()))
}

/// Parses and renders in one call as plain CommonMark, in the format
/// named `format`: `"html"`, `"json"`, `"mdast"` or `"commonmark"`, the
/// names the CLI's `--format` takes. `pretty` indents the JSON and mdast
/// output. The `renderWith` form takes an options object.
///
/// # Errors
/// An unknown format name; otherwise only an engine bug would throw
/// here.
#[wasm_bindgen]
pub fn render(source: &str, format: &str, pretty: Option<bool>) -> Result<String, JsError> {
    render_source(source, None, format, pretty)
}

/// Parses and renders in one call with the given options, in the format
/// named `format`, as `render` does.
///
/// # Errors
/// An unknown format name, a source over the options' input limit;
/// otherwise only an engine bug would throw here.
#[wasm_bindgen(js_name = renderWith)]
pub fn render_with(
    source: &str,
    format: &str,
    options: &Options,
    pretty: Option<bool>,
) -> Result<String, JsError> {
    render_source(source, Some(&options.inner), format, pretty)
}

fn render_source(
    source: &str,
    options: Option<&SafeOptions>,
    format: &str,
    pretty: Option<bool>,
) -> Result<String, JsError> {
    let format = Format::from_name(format).ok_or_else(|| {
        JsError::new(&format!(
            "unknown format \"{format}\"; use html, json, mdast or commonmark"
        ))
    })?;
    zmark_ffi::safe::render(source, options, format, pretty.unwrap_or(false))
        .map_err(|error| JsError::new(&error.to_string()))
}

// There are no host-side unit tests here: wasm-bindgen's generated
// shims for exported types cannot run off-WebAssembly ("cannot call
// wasm-bindgen imported functions on non-wasm targets"). The contract
// is pinned where it actually runs — `node-tests/run.mjs` asserts the
// byte-exact HTML, problems, and errors through the checked-in glue
// under Node, and `zmark-ffi`'s tests pin the safe module beneath it.

// ---------------------------------------------------------------------------
// Host extensions: JavaScript callbacks at the engine's hook points, the
// same vocabulary the tier-2 adapter exposes and the other bindings share.
// ---------------------------------------------------------------------------

use std::cell::RefCell;
use std::sync::Arc;

thread_local! {
    /// The JavaScript callbacks host extensions registered, indexed by
    /// table position. The hook closures capture only their indices,
    /// which keeps them `Send` and `Sync` the way the shared hooks
    /// shape requires; on WebAssembly the runtime is single-threaded,
    /// so the per-thread table is the one table.
    static JS_HOOKS: RefCell<Vec<Function>> = RefCell::new(Vec::new());
}

/// Registers one callback in the table and returns its index.
fn table_index(function: &Function) -> usize {
    JS_HOOKS.with(|table| {
        let mut table = table.borrow_mut();
        table.push(function.clone());
        table.len() - 1
    })
}

/// Fetches the callback registered at `index`.
fn table_call(index: usize) -> Function {
    JS_HOOKS.with(|table| table.borrow()[index].clone())
}

/// Whether a hook declined: `null` or `undefined`.
fn declined(answer: &JsValue) -> bool {
    answer.is_null() || answer.is_undefined()
}

/// Reads one field from a plain object; absent, `null`, or an
/// unreachable read (plain objects only) is `None`.
fn field(object: &Object, name: &str) -> Option<JsValue> {
    let value = Reflect::get(object, &JsValue::from(name)).ok()?;
    if declined(&value) { None } else { Some(value) }
}

/// Reads one required field from a plain object, naming the owner in
/// the error.
fn require_field(object: &Object, name: &str, owner: &str) -> Result<JsValue, String> {
    match field(object, name) {
        Some(value) => Ok(value),
        None => Err(format!("{owner} needs a `{name}`")),
    }
}

/// Reads an option value: a boolean, a number or a string.
fn option_from_js(value: &JsValue) -> Result<OptionValue, String> {
    if let Some(flag) = value.as_bool() {
        return Ok(OptionValue::Bool(flag));
    }
    if let Some(number) = value.as_f64() {
        return Ok(OptionValue::Number(number));
    }
    if let Some(text) = value.as_string() {
        return Ok(OptionValue::String(text));
    }
    Err("an option value must be a string, a boolean or a number".to_string())
}

/// The option values as `init` receives them: a plain object from
/// option name to value.
fn options_to_js(values: &[(String, OptionValue)]) -> JsValue {
    let object = Object::new();
    for (name, value) in values {
        let value = match value {
            OptionValue::String(text) => JsValue::from(text.as_str()),
            OptionValue::Bool(flag) => JsValue::from(*flag),
            OptionValue::Number(number) => JsValue::from(*number),
        };
        // Setting a property on a fresh plain object cannot fail.
        let _ = Reflect::set(&object, &JsValue::from(name.as_str()), &value);
    }
    object.into()
}

/// Reads the declared options: an object from option name to default.
fn option_decls_from_js(value: &JsValue) -> Result<Vec<OptionDecl>, String> {
    let object = Object::try_from(value)
        .ok_or_else(|| "the extension's `options` must be an object".to_string())?;
    let mut out = Vec::new();
    for entry in Object::entries(object).iter() {
        let pair = Array::from(&entry);
        let name = pair
            .get(0)
            .as_string()
            .ok_or_else(|| "every option name must be a string".to_string())?;
        let default = option_from_js(&pair.get(1))
            .map_err(|message| format!("option `{name}`: {message}"))?;
        out.push(OptionDecl { name, default });
    }
    Ok(out)
}

/// Reads one attribute value: a boolean, an integral number, or a
/// string.
fn attr_from_js(value: &JsValue) -> Result<AttrValue, String> {
    if let Some(flag) = value.as_bool() {
        return Ok(AttrValue::Bool(flag));
    }
    if let Some(number) = value.as_f64() {
        if number.is_finite() && number.fract() == 0.0 {
            // Checked above: integral and finite, so the cast only
            // loses precision past 2^53, where a JS number cannot be
            // exact anyway.
            #[allow(clippy::cast_possible_truncation)]
            return Ok(AttrValue::Int(number as i64));
        }
        return Err("must be an integer".to_string());
    }
    if let Some(text) = value.as_string() {
        return Ok(AttrValue::Str(text));
    }
    Err("must be a string, number or boolean".to_string())
}

/// Reads a mapping of attribute names to values, in the mapping's
/// order.
fn attrs_from_js(value: &JsValue) -> Result<Vec<(zmark_ffi::safe::Name, AttrValue)>, String> {
    let mapping = Object::try_from(value)
        .ok_or_else(|| "the attributes must be a mapping from names to values".to_string())?;
    let mut attrs = Vec::new();
    for entry in Object::entries(mapping).iter() {
        let pair = entry
            .dyn_into::<Array>()
            .map_err(|_| "the attributes must be a mapping from names to values".to_string())?;
        let name = pair
            .get(0)
            .as_string()
            .ok_or_else(|| "every attribute name must be a string".to_string())?;
        let value = attr_from_js(&pair.get(1))
            .map_err(|message| format!("attribute {name:?}: {message}"))?;
        attrs.push((name.into(), value));
    }
    Ok(attrs)
}

/// Reads one column count: non-integers, negatives, and values past
/// `u32::MAX` are errors, the other bindings' strictness.
fn column_count(value: &JsValue, what: &str) -> Result<u32, String> {
    let number = value
        .as_f64()
        .ok_or_else(|| format!("the {what} count must be a number"))?;
    if !number.is_finite() || number < 0.0 || number.fract() != 0.0 || number > f64::from(u32::MAX)
    {
        return Err(format!("the {what} count must be a non-negative integer"));
    }
    // Checked above: integral, non-negative, in range.
    #[allow(clippy::cast_possible_truncation)]
    Ok(number as u32)
}

/// Reads a start consume: `"whole_line"` or `"rest"` on its own, or a
/// `["columns", n]` / `["claim", n]` pair.
fn start_consume_from_js(value: &JsValue) -> Result<StartConsume, String> {
    if let Some(text) = value.as_string() {
        return match text.as_str() {
            "whole_line" => Ok(StartConsume::WholeLine),
            "rest" => Ok(StartConsume::Rest),
            _ => Err(format!("unknown start consume `{text}`")),
        };
    }
    let array = value
        .clone()
        .dyn_into::<Array>()
        .map_err(|_| "the start consume must be a string or a [name, n] pair".to_string())?;
    let name = array
        .get(0)
        .as_string()
        .ok_or_else(|| "the start consume's first item must be `columns` or `claim`".to_string())?;
    let count = column_count(&array.get(1), &name)?;
    match name.as_str() {
        "columns" => Ok(StartConsume::Columns(count)),
        "claim" => Ok(StartConsume::Claim(count)),
        _ => Err(format!("unknown start consume `{name}`")),
    }
}

/// Reads a start decision: `{ consume, kind, attrs? }`.
fn start_from_js(answer: &JsValue) -> Result<StartDecision, String> {
    let answer = Object::try_from(answer)
        .ok_or_else(|| "the start decision must be an object".to_string())?;
    let consume = require_field(answer, "consume", "the start decision")?;
    let kind = require_field(answer, "kind", "the start decision")?
        .as_string()
        .ok_or_else(|| "the start decision's `kind` must be a string".to_string())?;
    let attrs = match field(answer, "attrs") {
        Some(value) => attrs_from_js(&value)?,
        None => Vec::new(),
    };
    Ok(StartDecision {
        consume: start_consume_from_js(&consume)?,
        kind,
        attrs,
    })
}

/// Reads a continue consume: `"whole_line"`, `"rest"`, or a
/// `["columns", n]` pair.
fn continue_consume_from_js(value: &JsValue) -> Result<ContinueConsume, String> {
    if let Some(text) = value.as_string() {
        return match text.as_str() {
            "whole_line" => Ok(ContinueConsume::WholeLine),
            "rest" => Ok(ContinueConsume::Rest),
            _ => Err(format!("unknown continue consume `{text}`")),
        };
    }
    let array = value
        .clone()
        .dyn_into::<Array>()
        .map_err(|_| "the continue consume must be a string or a [name, n] pair".to_string())?;
    let name = array
        .get(0)
        .as_string()
        .ok_or_else(|| "the continue consume's first item must be `columns`".to_string())?;
    if name != "columns" {
        return Err(format!("unknown continue consume `{name}`"));
    }
    Ok(ContinueConsume::Columns(column_count(
        &array.get(1),
        &name,
    )?))
}

/// Reads a continue decision: `{ consume }`, where the consume may be
/// `"close_line"`.
fn continue_from_js(answer: &JsValue) -> Result<ContinueDecision, String> {
    let answer = Object::try_from(answer)
        .ok_or_else(|| "the continue decision must be an object".to_string())?;
    let consume = require_field(answer, "consume", "the continue decision")?;
    if consume.as_string().as_deref() == Some("close_line") {
        return Ok(ContinueDecision::CloseLine);
    }
    Ok(ContinueDecision::Keep(continue_consume_from_js(&consume)?))
}

/// The length of `text` in UTF-16 code units.
fn utf16_len(text: &str) -> u32 {
    u32::try_from(text.encode_utf16().count()).unwrap_or(u32::MAX)
}

/// The byte length of the first `units` UTF-16 code units of `text`:
/// a count that ends inside a surrogate pair takes the whole
/// character, and a count past the end takes the whole text (`u32::MAX`
/// stays the "everything" a claim may ask for).
fn utf16_to_bytes(text: &str, units: u32) -> u32 {
    let mut seen = 0u32;
    for (at, ch) in text.char_indices() {
        if seen >= units {
            return u32::try_from(at).unwrap_or(u32::MAX);
        }
        seen += u32::try_from(ch.len_utf16()).unwrap_or(2);
    }
    if units == u32::MAX {
        u32::MAX
    } else {
        u32::try_from(text.len()).unwrap_or(u32::MAX)
    }
}

/// Reads a bracket claim: `{ kind, end, attrs? }`.
fn bracket_from_js(answer: &JsValue) -> Result<BracketClaim, String> {
    let answer = Object::try_from(answer)
        .ok_or_else(|| "the bracket claim must be an object".to_string())?;
    let kind = require_field(answer, "kind", "the bracket claim")?
        .as_string()
        .ok_or_else(|| "the bracket claim's `kind` must be a string".to_string())?;
    let end = require_field(answer, "end", "the bracket claim")?;
    let end = column_count(&end, "end")?;
    let attrs = match field(answer, "attrs") {
        Some(value) => attrs_from_js(&value)?,
        None => Vec::new(),
    };
    Ok(BracketClaim { kind, end, attrs })
}

/// Reads an inline-trigger answer: a kind name tags the delimiter run
/// at the cursor; `{ kind, take, attrs? }` claims `take` UTF-16 code
/// units from the cursor as one node.
fn trigger_from_js(answer: &JsValue) -> Result<TriggerDecision, String> {
    if let Some(kind) = answer.as_string() {
        return Ok(TriggerDecision::Delimiter(kind));
    }
    let answer = Object::try_from(answer).ok_or_else(|| {
        "the inline-trigger answer must be a kind name, a claim object or null".to_string()
    })?;
    let kind = require_field(answer, "kind", "the trigger claim")?
        .as_string()
        .ok_or_else(|| "the trigger claim's `kind` must be a string".to_string())?;
    let take = require_field(answer, "take", "the trigger claim")?;
    let take = column_count(&take, "take")?;
    let attrs = match field(answer, "attrs") {
        Some(value) => attrs_from_js(&value)?,
        None => Vec::new(),
    };
    Ok(TriggerDecision::Node(NodeClaim { kind, attrs, take }))
}

/// Reads the kinds `renderKind` renders: a list of kind names.
fn render_kinds_from_js(value: &JsValue) -> Result<Vec<String>, String> {
    let list = value
        .clone()
        .dyn_into::<Array>()
        .map_err(|_| "`renderKinds` must be a list of kind names".to_string())?;
    let mut out = Vec::new();
    for item in list.iter() {
        out.push(
            item.as_string()
                .ok_or_else(|| "every render kind must be a string".to_string())?,
        );
    }
    Ok(out)
}

/// The message a thrown JS value becomes: an `Error`'s own `toString`
/// (`Error: host callback exploded`), a thrown string as-is, and
/// anything else as its debug shape.
fn js_message(error: JsValue) -> String {
    match error.dyn_into::<js_sys::Error>() {
        Ok(error) => error.to_string().into(),
        Err(value) => value.as_string().unwrap_or_else(|| format!("{value:?}")),
    }
}

/// Reads a hook's boolean answer: anything but `true` or `false` is an
/// error.
fn expect_bool(answer: JsValue, hook: &str) -> Result<bool, String> {
    answer
        .as_bool()
        .ok_or_else(|| format!("the {hook} hook must return true or false"))
}

/// Reads a hook's optional string answer: `null` or `undefined` is
/// `None`.
fn optional_string(answer: JsValue, hook: &str) -> Result<Option<String>, String> {
    if declined(&answer) {
        return Ok(None);
    }
    answer
        .as_string()
        .map(Some)
        .ok_or_else(|| format!("the {hook} hook must return a string or null"))
}

/// Builds a plain JS object from attribute name/value pairs, in order.
fn attrs_object<'a>(pairs: impl Iterator<Item = (&'a str, JsValue)>) -> JsValue {
    let mapping = Object::new();
    for (name, value) in pairs {
        // A plain object cannot fail to take a property.
        let _taken = Reflect::set(&mapping, &JsValue::from(name), &value);
    }
    mapping.into()
}

/// The value a declared attribute renders as: booleans as booleans,
/// integers as numbers, strings as strings.
fn value_to_js(value: &AttrValue) -> JsValue {
    match value {
        AttrValue::Bool(flag) => JsValue::from(*flag),
        AttrValue::Int(number) => {
            // JS numbers are f64; beyond 2^53 a JS number cannot be
            // exact anyway, so the cast loses nothing representable.
            #[allow(clippy::cast_precision_loss)]
            let number = *number as f64;
            JsValue::from(number)
        }
        AttrValue::Str(text) => JsValue::from(text.as_str()),
    }
}

/// Reads the attribute names a kind accepts: from a list shape, the
/// list itself; from a mapping shape, its `attrs` field.
fn kind_attrs(shape: &Object) -> Result<Vec<String>, String> {
    if shape.is_instance_of::<Array>() {
        return attr_names(&shape.clone().into());
    }
    match field(shape, "attrs") {
        Some(value) => attr_names(&value),
        None => Ok(Vec::new()),
    }
}

/// Reads a list of attribute names.
fn attr_names(value: &JsValue) -> Result<Vec<String>, String> {
    let list = value
        .clone()
        .dyn_into::<Array>()
        .map_err(|_| "the attribute names must be a list of strings".to_string())?;
    let mut names = Vec::new();
    for item in list.iter() {
        let name = item
            .as_string()
            .ok_or_else(|| "every attribute name must be a string".to_string())?;
        names.push(name);
    }
    Ok(names)
}

/// Reads one of a kind's optional boolean flags.
fn optional_flag(shape: &Object, name: &str) -> Result<bool, String> {
    match field(shape, name) {
        Some(value) => value
            .as_bool()
            .ok_or_else(|| format!("the kind's `{name}` flag must be a boolean")),
        None => Ok(false),
    }
}

/// One kind's declared shape: a mapping with optional `attrs`
/// (attribute names), `container` and `inline_text` flags, or just a
/// list of attribute names (an inline kind).
fn kind_decl(name: &str, shape: &Object) -> Result<KindDecl, String> {
    let (container, inline_text, attrs) = if shape.is_instance_of::<Array>() {
        (false, true, kind_attrs(shape)?)
    } else {
        (
            optional_flag(shape, "container")?,
            optional_flag(shape, "inline_text")?,
            kind_attrs(shape)?,
        )
    };
    Ok(KindDecl {
        kind: name.to_string(),
        container,
        inline_text,
        attrs,
    })
}

/// Reads the declared kinds: a mapping from kind names to shapes, or a
/// list of `[name, shape]` pairs.
fn kinds_from_js(value: &JsValue) -> Result<Vec<KindDecl>, String> {
    let mut out = Vec::new();
    if let Ok(list) = value.clone().dyn_into::<Array>() {
        for entry in list.iter() {
            let pair = entry
                .dyn_into::<Array>()
                .map_err(|_| "a kind entry must be a [name, shape] pair".to_string())?;
            let name = pair
                .get(0)
                .as_string()
                .ok_or_else(|| "every kind name must be a string".to_string())?;
            let shape_value = pair.get(1);
            let shape = Object::try_from(&shape_value)
                .ok_or_else(|| "a kind's shape must be an object".to_string())?;
            out.push(kind_decl(&name, shape)?);
        }
        return Ok(out);
    }
    let mapping = Object::try_from(value)
        .ok_or_else(|| "the kinds must be a mapping from names to shapes".to_string())?;
    for entry in Object::entries(mapping).iter() {
        let pair = entry
            .dyn_into::<Array>()
            .map_err(|_| "the kinds must be a mapping from names to shapes".to_string())?;
        let name = pair
            .get(0)
            .as_string()
            .ok_or_else(|| "every kind name must be a string".to_string())?;
        let shape_value = pair.get(1);
        let shape = Object::try_from(&shape_value)
            .ok_or_else(|| "a kind's shape must be an object".to_string())?;
        out.push(kind_decl(&name, shape)?);
    }
    Ok(out)
}

/// Reads the declared inline triggers: each one byte long.
fn triggers_from_js(value: &JsValue) -> Result<Vec<u8>, String> {
    let list = value
        .clone()
        .dyn_into::<Array>()
        .map_err(|_| "the triggers must be a list of one-character strings".to_string())?;
    let mut out = Vec::new();
    for trigger in list.iter() {
        let text = trigger
            .as_string()
            .ok_or_else(|| "every trigger must be a string".to_string())?;
        if text.len() != 1 {
            return Err(format!("an inline trigger must be one byte, got {text:?}"));
        }
        out.push(text.into_bytes()[0]);
    }
    Ok(out)
}

/// The optional JavaScript callbacks, by hook.
#[derive(Default)]
struct JsHooks {
    init: Option<Function>,
    block_start_look: Option<Function>,
    block_start: Option<Function>,
    block_continue: Option<Function>,
    block_close: Option<Function>,
    inline_trigger: Option<Function>,
    inline_bracket: Option<Function>,
    post_process: Option<Function>,
    render: Option<Function>,
    render_override: Option<Function>,
    render_kind: Option<Function>,
    begin_render: Option<Function>,
    document_suffix: Option<Function>,
    fill_slot: Option<Function>,
}

impl JsHooks {
    /// Reads the callbacks from the config's `hooks` object; an absent
    /// callback declines.
    fn from_config(hooks: &JsValue, extension: &str) -> Result<Self, String> {
        let hooks = Object::try_from(hooks)
            .ok_or_else(|| format!("{extension} hooks must be an object"))?;
        let read = |js_name: &str, rust_name: &str| -> Result<Option<Function>, String> {
            match field(hooks, js_name) {
                Some(value) => value
                    .dyn_into::<Function>()
                    .map(Some)
                    .map_err(|_| format!("the {rust_name} hook must be a function")),
                None => Ok(None),
            }
        };
        Ok(Self {
            init: read("init", "init")?,
            block_start_look: read("blockStartLook", "block-start-look")?,
            block_start: read("blockStart", "block-start")?,
            block_continue: read("blockContinue", "block-continue")?,
            block_close: read("blockClose", "block-close")?,
            inline_trigger: read("inlineTrigger", "inline-trigger")?,
            inline_bracket: read("inlineBracket", "inline-bracket")?,
            post_process: read("postProcess", "post-process")?,
            render: read("render", "render")?,
            render_override: read("renderOverride", "render-override")?,
            render_kind: read("renderKind", "render-kind")?,
            begin_render: read("beginRender", "begin-render")?,
            document_suffix: read("documentSuffix", "document-suffix")?,
            fill_slot: read("fillSlot", "fill-slot")?,
        })
    }

    /// Maps the callbacks onto the shared hooks shape, the same shape
    /// the Python binding fills. Every missing hook stays absent,
    /// which declines exactly like every other binding.
    ///
    /// The callbacks live in a per-thread table; the closures capture
    /// only their table indices, which keeps them `Send` and `Sync`
    /// the way the shared hooks shape requires. Each call clones its
    /// callback out of the table before calling it, so a hook may
    /// re-enter the engine: parse and render another document, or
    /// build another extension.
    fn to_hooks(&self) -> HostHooks {
        let init = self.init.as_ref().map(table_index);
        let block_start_look = self.block_start_look.as_ref().map(table_index);
        let block_start = self.block_start.as_ref().map(table_index);
        let block_continue = self.block_continue.as_ref().map(table_index);
        let block_close = self.block_close.as_ref().map(table_index);
        let inline_trigger = self.inline_trigger.as_ref().map(table_index);
        let inline_bracket = self.inline_bracket.as_ref().map(table_index);
        let post_process = self.post_process.as_ref().map(table_index);
        let render = self.render.as_ref().map(table_index);
        let render_override = self.render_override.as_ref().map(table_index);
        let render_kind = self.render_kind.as_ref().map(table_index);
        let begin_render = self.begin_render.as_ref().map(table_index);
        let document_suffix = self.document_suffix.as_ref().map(table_index);
        let fill_slot = self.fill_slot.as_ref().map(table_index);

        {
            let mut built = HostHooks::default();
            built.options = Vec::new();
            built.incremental = Incremental::FullParse;
            built.init = init.map(|index| -> InitHook {
                Box::new(move |values: &[(String, OptionValue)]| {
                    table_call(index)
                        .call1(&JsValue::UNDEFINED, &options_to_js(values))
                        .map(|_| ())
                        .map_err(js_message)
                })
            });
            built.block_start_look = block_start_look.map(|index| -> LookHook {
                Box::new(move |line: &str, indented: bool, column: u32| {
                    let hook = table_call(index);
                    expect_bool(
                        hook.call3(
                            &JsValue::UNDEFINED,
                            &JsValue::from(line),
                            &JsValue::from(indented),
                            &JsValue::from(column),
                        )
                        .map_err(js_message)?,
                        "block-start-look",
                    )
                })
            });
            built.block_start = block_start.map(|index| -> StartHook {
                Box::new(
                    move |line: &str, indented: bool, column: u32, container: Option<&str>| {
                        let hook = table_call(index);
                        let answer = hook
                            .call4(
                                &JsValue::UNDEFINED,
                                &JsValue::from(line),
                                &JsValue::from(indented),
                                &JsValue::from(column),
                                &container.map(JsValue::from).unwrap_or(JsValue::UNDEFINED),
                            )
                            .map_err(js_message)?;
                        if declined(&answer) {
                            return Ok(None);
                        }
                        start_from_js(&answer)
                            .map(Some)
                            .map_err(|message| format!("block-start: {message}"))
                    },
                )
            });
            built.block_continue = block_continue.map(|index| -> ContinueHook {
                Box::new(
                    move |line: &str, indented: bool, column: u32, blank: bool| {
                        let hook = table_call(index);
                        let answer = hook
                            .call4(
                                &JsValue::UNDEFINED,
                                &JsValue::from(line),
                                &JsValue::from(indented),
                                &JsValue::from(column),
                                &JsValue::from(blank),
                            )
                            .map_err(js_message)?;
                        if declined(&answer) {
                            return Ok(None);
                        }
                        continue_from_js(&answer)
                            .map(Some)
                            .map_err(|message| format!("block-continue: {message}"))
                    },
                )
            });
            built.block_close = block_close.map(|index| -> CloseHook {
                Box::new(move || {
                    let hook = table_call(index);
                    optional_string(
                        hook.call0(&JsValue::UNDEFINED).map_err(js_message)?,
                        "block-close",
                    )
                })
            });
            built.inline_trigger = inline_trigger.map(|index| -> TriggerHook {
                Box::new(move |text: &str, column: u32| {
                    let hook = table_call(index);
                    // The cursor and a claim's `take` cross in UTF-16
                    // code units, the units a JS string indexes by.
                    let at = (column as usize).min(text.len());
                    let answer = hook
                        .call2(
                            &JsValue::UNDEFINED,
                            &JsValue::from(text),
                            &JsValue::from(utf16_len(&text[..at])),
                        )
                        .map_err(js_message)?;
                    if declined(&answer) {
                        return Ok(None);
                    }
                    let decision = trigger_from_js(&answer)
                        .map_err(|message| format!("inline-trigger: {message}"))?;
                    Ok(Some(match decision {
                        TriggerDecision::Node(mut claim) => {
                            claim.take = utf16_to_bytes(&text[at..], claim.take);
                            TriggerDecision::Node(claim)
                        }
                        delimiter @ TriggerDecision::Delimiter(_) => delimiter,
                    }))
                })
            });
            built.inline_bracket = inline_bracket.map(|index| -> BracketHook {
                Box::new(move |text: &str| {
                    let hook = table_call(index);
                    let answer = hook
                        .call1(&JsValue::UNDEFINED, &JsValue::from(text))
                        .map_err(js_message)?;
                    if declined(&answer) {
                        return Ok(None);
                    }
                    let mut claim = bracket_from_js(&answer)
                        .map_err(|message| format!("inline-bracket: {message}"))?;
                    // `end` counts UTF-16 code units, as JS strings do.
                    claim.end = utf16_to_bytes(text, claim.end);
                    Ok(Some(claim))
                })
            });
            built.post_process = post_process.map(|index| -> PostHook {
                Box::new(move |text: &str| {
                    let hook = table_call(index);
                    optional_string(
                        hook.call1(&JsValue::UNDEFINED, &JsValue::from(text))
                            .map_err(js_message)?,
                        "post-process",
                    )
                })
            });
            built.render = render.map(|index| -> RenderNodeHook {
                Box::new(
                    move |kind: &str, attrs: &[(String, String)], children: &str| {
                        let hook = table_call(index);
                        let mapping = attrs
                            .iter()
                            .map(|(name, value)| (name.as_str(), JsValue::from(value.as_str())))
                            .collect::<Vec<_>>();
                        let answer = hook
                            .call3(
                                &JsValue::UNDEFINED,
                                &JsValue::from(kind),
                                &attrs_object(mapping.into_iter()),
                                &JsValue::from(children),
                            )
                            .map_err(js_message)?;
                        if declined(&answer) {
                            return Ok(None);
                        }
                        answer
                            .as_string()
                            .map(Some)
                            .ok_or_else(|| {
                                "the render hook must return a string or null".to_string()
                            })
                            .map_err(|message| format!("render: {message}"))
                    },
                )
            });
            built.render_override = render_override.map(|index| -> OverrideHook {
                Box::new(
                    move |node: &CoreNode<'_>, children: &[String], out: &mut String| {
                        let hook = table_call(index);
                        let attrs = node
                            .attrs
                            .iter()
                            .map(|(name, value)| (name.as_str(), value_to_js(value)))
                            .collect::<Vec<_>>();
                        let list = children
                            .iter()
                            .map(|text| JsValue::from(text.as_str()))
                            .collect::<Array>();
                        let answer = hook
                            .call3(
                                &JsValue::UNDEFINED,
                                &JsValue::from(node.kind),
                                &attrs_object(attrs.into_iter()),
                                &list.into(),
                            )
                            .map_err(js_message)?;
                        if declined(&answer) {
                            return Ok(false);
                        }
                        let text = answer.as_string().ok_or_else(|| {
                            "the render-override hook must return a string or null".to_string()
                        })?;
                        out.push_str(&text);
                        Ok(true)
                    },
                )
            });
            // The declared data is set by `HostExtension::to_extension`.
            built.front_matter_delimiter = None;
            built.render_kinds = Vec::new();
            built.span_units = SpanUnits::Utf16;
            built.render_kind = render_kind.map(|index| -> RenderKindHook {
                Box::new(
                    move |node: &CoreNode<'_>,
                          span: (usize, usize),
                          children: &[(String, String)]| {
                        let hook = table_call(index);
                        let attrs = node
                            .attrs
                            .iter()
                            .map(|(name, value)| (name.as_str(), value_to_js(value)))
                            .collect::<Vec<_>>();
                        let list = children
                            .iter()
                            .map(|(kind, html)| {
                                let pair = Array::new();
                                pair.push(&JsValue::from(kind.as_str()));
                                pair.push(&JsValue::from(html.as_str()));
                                JsValue::from(pair)
                            })
                            .collect::<Array>();
                        let range = Array::new();
                        range.push(&JsValue::from(span.0 as f64));
                        range.push(&JsValue::from(span.1 as f64));
                        optional_string(
                            hook.call4(
                                &JsValue::UNDEFINED,
                                &JsValue::from(node.kind),
                                &attrs_object(attrs.into_iter()),
                                &list.into(),
                                &range.into(),
                            )
                            .map_err(js_message)?,
                            "render-kind",
                        )
                    },
                )
            });
            built.begin_render = begin_render.map(|index| -> BeginRenderHook {
                Box::new(move || {
                    table_call(index)
                        .call0(&JsValue::UNDEFINED)
                        .map(|_| ())
                        .map_err(js_message)
                })
            });
            built.document_suffix = document_suffix.map(|index| -> SuffixHook {
                Box::new(move || {
                    optional_string(
                        table_call(index)
                            .call0(&JsValue::UNDEFINED)
                            .map_err(js_message)?,
                        "document-suffix",
                    )
                })
            });
            built.fill_slot = fill_slot.map(|index| -> FillSlotHook {
                Box::new(move |key: &str| {
                    optional_string(
                        table_call(index)
                            .call1(&JsValue::UNDEFINED, &JsValue::from(key))
                            .map_err(js_message)?,
                        "fill-slot",
                    )
                })
            });
            built
        }
    }
}

/// A host extension: JavaScript callbacks the engine calls at its
/// extension points, the tier-3 counterpart of a built-in. Register
/// it on `Options` with `enableHost`.
///
/// The config is a plain object: `{ name, kinds?, triggers?, options?,
/// incremental?, hooks? }`. `options` maps an option name to its
/// default (a string, boolean or number); `Options.setExtensionOption`
/// sets a value and `init` receives them all. `incremental` is
/// `"block_local"` or `"block_local_pass"` when the hooks keep no state
/// between top-level blocks, so editor updates stay incremental; the
/// default, `"full_parse"`, is always correct.
/// `kinds` maps a kind name to a shape — a mapping with optional
/// `attrs` (attribute names), `container` and `inline_text` flags, or
/// just a list of attribute names (an inline kind) — and `triggers`
/// is a list of one-character strings. Both are validated when the
/// extension is enabled, as a manifest would be.
///
/// `frontMatter` claims a front matter delimiter such as `"---"`, and
/// `renderKinds` lists the node kinds `renderKind` renders: core kinds
/// such as `"link"`, `"paragraph"` or `"inline_html"`, or another
/// extension's kinds.
///
/// `hooks` is an object of optional functions: `init(options)`,
/// `blockStartLook(line, indented, column)`, `blockStart(line,
/// indented, column, container)`, `blockContinue(line, indented,
/// column, blank)`, `blockClose()`, `inlineTrigger(text, column)`,
/// `inlineBracket(text)`, `postProcess(text)`, `render(kind, attrs,
/// children)`, `renderOverride(kind, attrs, children)`,
/// `renderKind(kind, attrs, children, span)`, `beginRender()`,
/// `documentSuffix()` and `fillSlot(key)`. `inlineTrigger` returns a kind name to tag the
/// delimiter run at the cursor, or `{ kind, take, attrs? }` to claim
/// `take` characters from the cursor as one node. Its `column`, a
/// claim's `take` and a bracket claim's `end` count UTF-16 code units,
/// the way JS strings index, so `text.slice(column)` is the rest of
/// the line. `renderKind` sees the
/// node's data as attributes, its children as `[kind, html]` pairs and
/// its `[start, end]` span in the source, in UTF-16 code units (so
/// `source.slice(start, end)` is the node as written), and returns the
/// node's HTML or `null` to let it render as usual. A render hook may
/// leave a slot, `"\0" + key + "\0"` (a key of 1 to 128 ASCII
/// letters, digits, `-`, `_`, `.`, `:` and `/`); once the render is
/// over, `fillSlot(key)` returns its HTML, or `null` to let the next
/// extension fill it. A hook may parse and render another document.
/// An absent hook declines; a hook that throws surfaces as a parse
/// problem.
#[wasm_bindgen]
pub struct HostExtension {
    name: String,
    kinds: Vec<KindDecl>,
    triggers: Vec<u8>,
    options: Vec<OptionDecl>,
    incremental: Incremental,
    front_matter: Option<String>,
    render_kinds: Vec<String>,
    hooks: JsHooks,
}

#[wasm_bindgen]
impl HostExtension {
    /// Builds the extension from its config object.
    #[wasm_bindgen(constructor)]
    pub fn new(config: &JsValue) -> Result<Self, JsValue> {
        let config = Object::try_from(config)
            .ok_or_else(|| JsValue::from_str("the extension config must be an object"))?;
        let name = require_field(config, "name", "the extension")
            .and_then(|value| {
                value
                    .as_string()
                    .ok_or_else(|| "the extension's `name` must be a string".to_string())
            })
            .map_err(|message| JsValue::from_str(&message))?;
        let kinds = match field(config, "kinds") {
            Some(value) => kinds_from_js(&value).map_err(|message| JsValue::from_str(&message))?,
            None => Vec::new(),
        };
        let triggers = match field(config, "triggers") {
            Some(value) => {
                triggers_from_js(&value).map_err(|message| JsValue::from_str(&message))?
            }
            None => Vec::new(),
        };
        let options = match field(config, "options") {
            Some(value) => {
                option_decls_from_js(&value).map_err(|message| JsValue::from_str(&message))?
            }
            None => Vec::new(),
        };
        let incremental = match field(config, "incremental") {
            Some(value) => value
                .as_string()
                .and_then(|name| incremental_from_name(&name))
                .ok_or_else(|| {
                    JsValue::from_str(
                        "the extension's `incremental` must be full_parse, block_local or block_local_pass",
                    )
                })?,
            None => Incremental::FullParse,
        };
        let front_matter = match field(config, "frontMatter") {
            Some(value) => Some(value.as_string().ok_or_else(|| {
                JsValue::from_str("the extension's `frontMatter` must be a string")
            })?),
            None => None,
        };
        let render_kinds = match field(config, "renderKinds") {
            Some(value) => {
                render_kinds_from_js(&value).map_err(|message| JsValue::from_str(&message))?
            }
            None => Vec::new(),
        };
        let hooks = match field(config, "hooks") {
            Some(value) => JsHooks::from_config(&value, &name)
                .map_err(|message| JsValue::from_str(&message))?,
            None => JsHooks::default(),
        };
        Ok(Self {
            name,
            kinds,
            triggers,
            options,
            incremental,
            front_matter,
            render_kinds,
            hooks,
        })
    }

    /// The extension's name.
    #[wasm_bindgen(getter)]
    pub fn name(&self) -> String {
        self.name.clone()
    }

    /// Builds the shared extension the engine loads.
    fn to_extension(&self) -> Result<Arc<SafeHostExtension>, String> {
        let mut hooks = self.hooks.to_hooks();
        hooks.options = self.options.clone();
        hooks.incremental = self.incremental;
        hooks.front_matter_delimiter.clone_from(&self.front_matter);
        hooks.render_kinds.clone_from(&self.render_kinds);
        SafeHostExtension::from_hooks(
            self.name.clone(),
            self.kinds.clone(),
            self.triggers.clone(),
            hooks,
        )
        .map(Arc::new)
        .map_err(|error| error.to_string())
    }
}
