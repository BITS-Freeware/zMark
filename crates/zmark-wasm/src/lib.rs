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
//! `scripts/build-wasm.sh` builds three modules from this crate
//! (decisions 0075, 0104, and 0105): the full one (`pkg/`), with the `full`
//! feature (including persistent B-tree `IncrementalDoc` and
//! baseline-compatible `native-gfm`, zero `simd128`), the SIMD-free
//! page-load HTML module (`pkg/html/`), without it, and the opt-in
//! `simd128` + Stage-1 HTML module (`pkg/html-simd/`), with identical
//! JS/TS API to `pkg/html/`.
//!
//! Host extensions (full module only) register JavaScript callbacks at the engine's hook
//! points through `HostExtension` and `Options.enableHost`, the same
//! vocabulary the tier-2 adapter exposes and the other bindings share.

use js_sys::Function;
use wasm_bindgen::prelude::*;
#[cfg(feature = "full")]
use zmark_ffi::safe::Format;
use zmark_ffi::safe::{OptionValue, Options as SafeOptions, OwnedDocument};

#[cfg(feature = "full")]
mod host;
#[cfg(feature = "full")]
pub use host::HostExtension;
#[cfg(feature = "full")]
mod incremental;
#[cfg(feature = "full")]
pub use incremental::{IncrementalDoc, IncrementalSnapshot, apply_html_patches};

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

    #[cfg(feature = "full")]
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

    #[cfg(feature = "full")]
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

    /// Sets an option of a registered extension (a built-in, such as
    /// `footnotes` with its `id_prefix`, a loaded package, or a host
    /// extension): a string, boolean, or number of the declared type.
    /// Every parse hands it to the extension; a host extension's `init`
    /// receives it.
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
        let hook = JsHook::new(highlight);
        self.inner
            .set_highlighter(Box::new(move |code: &str, language: &str| {
                let answer = hook
                    .get()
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
    /// stays text. Safe integers above the platform maximum saturate.
    ///
    /// # Errors
    /// Throws without changing the existing limit if `depth` is not a
    /// non-negative JavaScript safe integer (`0 <= depth <= 2^53 - 1`).
    #[wasm_bindgen(js_name = setMaxNesting)]
    pub fn set_max_nesting(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] depth: &JsValue,
    ) -> Result<(), JsError> {
        let depth = checked_safe_limit(depth, "depth")?;
        self.inner.set_max_nesting(depth);
        Ok(())
    }

    /// Limits the input to `bytes` bytes of UTF-8: parsing, updating
    /// or rendering a longer source throws. Safe integers above the
    /// platform maximum saturate.
    ///
    /// # Errors
    /// Throws without changing the existing limit if `bytes` is not a
    /// non-negative JavaScript safe integer (`0 <= bytes <= 2^53 - 1`).
    #[wasm_bindgen(js_name = setMaxInputBytes)]
    pub fn set_max_input_bytes(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] bytes: &JsValue,
    ) -> Result<(), JsError> {
        let bytes = checked_safe_limit(bytes, "bytes")?;
        self.inner.set_max_input_bytes(bytes);
        Ok(())
    }

    /// Limits highlighting to fenced code of at most `bytes` bytes of
    /// UTF-8: a longer block renders as plain code, and the highlighter
    /// is never called for it, so its code is never copied into
    /// JavaScript. Safe integers above the platform maximum saturate.
    ///
    /// # Errors
    /// Throws without changing the existing limit if `bytes` is not a
    /// non-negative JavaScript safe integer (`0 <= bytes <= 2^53 - 1`).
    #[wasm_bindgen(js_name = setMaxHighlightBytes)]
    pub fn set_max_highlight_bytes(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] bytes: &JsValue,
    ) -> Result<(), JsError> {
        let bytes = checked_safe_limit(bytes, "bytes")?;
        self.inner.set_max_highlight_bytes(bytes);
        Ok(())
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
    #[cfg(feature = "full")]
    /// The changed byte ranges of the last `updateInPlace`; empty for
    /// a fresh parse.
    spans: Vec<(usize, usize)>,
}

#[cfg(feature = "full")]
/// The document an `update` returns: the same surface a parsed
/// `Document` has — `html`, `problems`, and another `update` — plus
/// the changed spans of the update that produced it, so an editor can
/// re-render only what moved.
#[wasm_bindgen]
pub struct UpdatedDocument {
    inner: OwnedDocument,
    spans: Vec<(usize, usize)>,
}

#[cfg(feature = "full")]
#[wasm_bindgen]
impl UpdatedDocument {
    /// The changed byte ranges of the update that produced this
    /// document, each as `[start, end]` bytes into the new source;
    /// the reparse window extends to block boundaries and covers the
    /// whole source on any full-parse fallback (including when the
    /// source is unchanged), so the pairs are a superset of the real
    /// edit, never a minimal diff. Otherwise, an update whose source
    /// is identical reports an empty list.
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
                #[cfg(feature = "full")]
                spans: Vec::new(),
            })
            .map_err(|error| JsError::new(&error.to_string()))
    }

    #[cfg(feature = "full")]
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

    #[cfg(feature = "full")]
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

    #[cfg(feature = "full")]
    /// The changed byte ranges of the last `updateInPlace`, each as
    /// `[start, end]` bytes into the current source, as
    /// `UpdatedDocument.changedSpans` gives them; empty for a fresh
    /// parse.
    #[wasm_bindgen(js_name = changedSpans)]
    pub fn changed_spans(&self) -> Vec<u32> {
        flat_spans(&self.spans)
    }

    #[cfg(feature = "full")]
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

    #[cfg(feature = "full")]
    /// The document as the JSON tree format, `zmark/tree@1`, byte for
    /// byte as `zmark render --format json` prints it (less the final
    /// line ending). `pretty` indents it.
    ///
    /// # Errors
    /// Only an engine bug would throw here.
    pub fn json(&self, pretty: Option<bool>) -> Result<String, JsError> {
        render_owned(&self.inner, Format::Json, pretty)
    }

    #[cfg(feature = "full")]
    /// The document as mdast (unist) JSON, byte for byte as `zmark
    /// render --format mdast` prints it (less the final line ending).
    /// `pretty` indents it.
    ///
    /// # Errors
    /// Only an engine bug would throw here.
    pub fn mdast(&self, pretty: Option<bool>) -> Result<String, JsError> {
        render_owned(&self.inner, Format::Mdast, pretty)
    }

    #[cfg(feature = "full")]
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

#[cfg(feature = "full")]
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

#[cfg(feature = "full")]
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

#[cfg(feature = "full")]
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

#[cfg(feature = "full")]
fn render_owned(
    document: &OwnedDocument,
    format: Format,
    pretty: Option<bool>,
) -> Result<String, JsError> {
    document
        .render(format, pretty.unwrap_or(false))
        .map_err(|error| JsError::new(&error.to_string()))
}

#[cfg(feature = "full")]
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

#[cfg(feature = "full")]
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

#[cfg(feature = "full")]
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
// The callback table: JavaScript functions the engine calls back, shared
// by the highlighter and, in the full module, the host extensions.
// Each registration owns a non-Copy `JsHook` handle whose `Drop` clears
// the slot (and any per-hook trigger-line cache) to `None` so future
// registrations can reuse the empty entry; replaced highlighters,
// failed `enableHost` calls, and freed `Options`/`Document` objects
// never leak JS callbacks.
// ---------------------------------------------------------------------------

use std::cell::RefCell;

#[cfg(feature = "full")]
/// Per-hook cached JS string for the last trigger line window: the
/// window's `line_id`, its decoded JS string, and the last byte offset
/// with its UTF-16 code-unit count. Keeping one cache per registered
/// hook prevents alternating trigger hooks on the same line from
/// evicting each other.
pub(crate) struct TriggerLineCache {
    pub(crate) line_id: u64,
    pub(crate) text: JsValue,
    pub(crate) byte: usize,
    pub(crate) units: u32,
}

struct HookSlot {
    func: Function,
    #[cfg(feature = "full")]
    line: Option<TriggerLineCache>,
}

thread_local! {
    /// The JavaScript callbacks registered by highlighters and host
    /// extensions, indexed by table position. The hook closures own a
    /// `JsHook` handle (wrapping only its `usize` index), keeping them
    /// `Send` and `Sync` as the shared hooks shape requires; on
    /// WebAssembly the runtime is single-threaded, so the per-thread
    /// table is the one table.
    static JS_HOOKS: RefCell<Vec<Option<HookSlot>>> = const { RefCell::new(Vec::new()) };
}

/// Owned handle to one registered JS callback slot. Non-`Copy` so the
/// closure that captures it releases the slot when dropped.
pub(crate) struct JsHook(usize);

impl JsHook {
    /// Registers `function` in a free or new slot and returns its
    /// owning handle.
    #[inline(never)]
    pub(crate) fn new(function: &Function) -> Self {
        let slot = HookSlot {
            func: function.clone(),
            #[cfg(feature = "full")]
            line: None,
        };
        JS_HOOKS.with(|table| {
            let mut slots = table.borrow_mut();
            let index = if let Some(index) = slots.iter().position(Option::is_none) {
                slots[index] = Some(slot);
                index
            } else {
                let index = slots.len();
                slots.push(Some(slot));
                index
            };
            JsHook(index)
        })
    }

    /// Clones the registered JS callback out of the table without
    /// holding a `RefCell` borrow across JS execution.
    #[inline(never)]
    pub(crate) fn get(&self) -> Function {
        JS_HOOKS.with(|table| {
            table.borrow()[self.0]
                .as_ref()
                .expect("live JsHook")
                .func
                .clone()
        })
    }

    #[cfg(feature = "full")]
    /// Fetches or updates this hook's cached JS string for `(line_id, text)`
    /// and returns `(js_string, utf16_offset_of_at)`. Drops the mutable
    /// table borrow before returning so re-entrant JS hooks stay safe.
    #[inline(never)]
    pub(crate) fn trigger_line(&self, line_id: u64, text: &str, at: usize) -> (JsValue, u32) {
        JS_HOOKS.with(|table| {
            let mut slots = table.borrow_mut();
            let slot = slots[self.0].as_mut().expect("live JsHook");
            let fresh = !matches!(&slot.line, Some(c) if c.line_id == line_id);
            if fresh {
                slot.line = Some(TriggerLineCache {
                    line_id,
                    text: JsValue::from(text),
                    byte: 0,
                    units: 0,
                });
            }
            let entry = slot.line.as_mut().expect("filled above");
            if at < entry.byte {
                entry.byte = 0;
                entry.units = 0;
            }
            let delta =
                u32::try_from(text[entry.byte..at].encode_utf16().count()).unwrap_or(u32::MAX);
            entry.units = entry.units.saturating_add(delta);
            entry.byte = at;
            (entry.text.clone(), entry.units)
        })
    }
}

/// Out-of-line slot release shared by every hook closure's `Drop` glue.
#[inline(never)]
fn release_hook_slot(index: usize) {
    #[cfg(target_family = "wasm")]
    JS_HOOKS.with(|table| {
        table.borrow_mut()[index] = None;
    });
    #[cfg(not(target_family = "wasm"))]
    let _ = JS_HOOKS.try_with(|table| {
        table.borrow_mut()[index] = None;
    });
}

impl Drop for JsHook {
    fn drop(&mut self) {
        release_hook_slot(self.0);
    }
}

/// Whether a hook declined: `null` or `undefined`.
fn declined(answer: &JsValue) -> bool {
    answer.is_null() || answer.is_undefined()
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

/// `Number.MAX_SAFE_INTEGER` (`2^53 - 1`).
#[cfg(feature = "full")]
pub(crate) const MAX_SAFE_INT_U64: u64 = (1u64 << 53) - 1;
/// `Number.MAX_SAFE_INTEGER` (`2^53 - 1`) as `f64`.
pub(crate) const MAX_SAFE_INT_F64: f64 = 9_007_199_254_740_991.0;

/// Validates that `value` is a JavaScript number representing a
/// non-negative safe integer (`0 <= x <= 2^53 - 1`), accepting `-0` as
/// `0` and rejecting non-numbers without JS coercion.
#[inline(never)]
pub(crate) fn checked_safe_u64(value: &JsValue, name: &str) -> Result<u64, JsError> {
    match value.as_f64() {
        Some(n) if n.is_finite() && (0.0..=MAX_SAFE_INT_F64).contains(&n) && n.trunc() == n =>
        {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            Ok(n as u64)
        }
        _ => Err(JsError::new(&format!(
            "{name} must be a non-negative safe integer"
        ))),
    }
}

/// Validates a non-negative safe integer limit, saturating values above
/// `usize::MAX` instead of wrapping modulo `2^32` on `wasm32`.
#[inline(never)]
fn checked_safe_limit(value: &JsValue, name: &str) -> Result<usize, JsError> {
    let u = checked_safe_u64(value, name)?;
    Ok(usize::try_from(u).unwrap_or(usize::MAX))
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
