//! A reusable session for parsing and rendering many documents.
//!
//! A one-off parse allocates its working vectors, the tree's storage, and
//! the output buffer, and frees them all when it is done. For a large
//! document that cost is lost in the work; for a short comment or chat
//! message it is a large part of the call. A [`Session`] keeps those
//! buffers, emptied, between documents, so a stream of small documents
//! allocates almost nothing after the first (decision 0074).

use crate::extension::Options;
use crate::parser::{Document, InputTooLarge};

/// Working storage that parses and renders one document after another,
/// each in the capacity the ones before it grew.
///
/// A session holds no document state: what one document defines (its
/// link reference definitions, its problems, an extension's per-parse
/// state) never reaches the next, and every document parses and renders
/// exactly as [`parse_with`](crate::parser::parse_with) and
/// [`render_with`](crate::basic_html::render_with) would. Only capacity
/// carries over, so a session that once handled a large document keeps
/// that document's worth of memory until it is dropped.
///
/// ```
/// use zmark_core::Session;
/// use zmark_core::extension::Options;
///
/// let options = Options::new();
/// let mut session = Session::new();
/// for comment in ["*first*", "second, with a [link](https://example.com)"] {
///     let html = session.to_html(comment, &options).expect("short input");
///     assert!(html.starts_with("<p>"));
/// }
/// ```
pub struct Session {
    parse: crate::parser::Scratch,
    render: crate::basic_html::Scratch,
    out: String,
    /// Whether the session converts one document and ends, as the
    /// one-off [`to_html`] uses it: what that document leaves is
    /// dropped, where a session keeps it for the next one.
    one_off: bool,
    #[cfg(feature = "stage1")]
    tape: crate::stage1::TapeScratch,
    #[cfg(feature = "stage1")]
    tile_size: crate::stage1::TileSize,
    #[cfg(feature = "stage1")]
    stage1_calls: usize,
    #[cfg(feature = "native-gfm")]
    native_gfm_calls: usize,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session").finish_non_exhaustive()
    }
}

impl Default for Session {
    fn default() -> Self {
        Session::new()
    }
}

impl Session {
    /// A session with no storage yet; the first document allocates it.
    #[must_use]
    pub fn new() -> Self {
        Session {
            parse: crate::parser::Scratch::default(),
            render: crate::basic_html::Scratch::default(),
            out: String::new(),
            one_off: false,
            #[cfg(feature = "stage1")]
            tape: crate::stage1::TapeScratch::default(),
            #[cfg(feature = "stage1")]
            tile_size: crate::stage1::TileSize::default_for_target(),
            #[cfg(feature = "stage1")]
            stage1_calls: 0,
            #[cfg(feature = "native-gfm")]
            native_gfm_calls: 0,
        }
    }

    /// Sets the Stage-1 L1d tile size for this session (tests and benchmarks).
    #[cfg(feature = "stage1")]
    #[doc(hidden)]
    pub fn set_tile_size(&mut self, size: crate::stage1::TileSize) {
        self.tile_size = size;
    }

    /// Returns the Stage-1 L1d tile size configured on this session.
    #[cfg(feature = "stage1")]
    #[doc(hidden)]
    #[must_use]
    pub fn tile_size(&self) -> crate::stage1::TileSize {
        self.tile_size
    }

    /// Number of `to_html` calls on this session executed via the `stage1`
    /// block-tape fast path (for parity tests proving activation).
    #[cfg(feature = "stage1")]
    #[doc(hidden)]
    #[must_use]
    pub fn stage1_call_count(&self) -> usize {
        self.stage1_calls
    }

    /// Number of `to_html` calls on this session executed via the native GFM
    /// fast path (decision 0099, for parity tests proving promotion).
    #[cfg(feature = "native-gfm")]
    #[doc(hidden)]
    #[must_use]
    pub fn native_gfm_call_count(&self) -> usize {
        self.native_gfm_calls
    }

    /// Parses `src` like [`parse_with`](crate::parser::parse_with), in
    /// the session's storage. Give the document back with
    /// [`recycle`](Self::recycle) when done with it, so the next parse
    /// reuses its storage too; a document that is never given back
    /// simply keeps its own.
    ///
    /// # Panics
    /// When `src` is longer than
    /// [`MAX_INPUT_BYTES`](crate::parser::MAX_INPUT_BYTES);
    /// [`try_parse`](Self::try_parse) reports that as an error instead.
    pub fn parse<'a>(&mut self, src: &'a str, options: &Options) -> Document<'a> {
        crate::parser::parse_reusing(src, options, &mut self.parse)
    }

    /// Parses `src` like [`parse`](Self::parse) after checking it against
    /// the options' input limit, as
    /// [`try_parse_with`](crate::parser::try_parse_with) does.
    ///
    /// # Errors
    /// [`InputTooLarge`] when the source is longer than the limit.
    pub fn try_parse<'a>(
        &mut self,
        src: &'a str,
        options: &Options,
    ) -> Result<Document<'a>, InputTooLarge> {
        crate::parser::check_input(src, options)?;
        Ok(self.parse(src, options))
    }

    /// Takes back a document's storage for the next parse. The document
    /// may come from this session, from another, or from a one-off parse.
    pub fn recycle(&mut self, document: Document<'_>) {
        self.parse.keep(document);
    }

    /// Renders a document's HTML like
    /// [`render_with`](crate::basic_html::render_with), into the
    /// session's output buffer. The HTML stays valid until the session's
    /// next render.
    pub fn render_html(&mut self, document: &Document<'_>, options: &Options) -> &str {
        self.out.clear();
        crate::basic_html::render_reusing(document, options, &mut self.render, &mut self.out);
        &self.out
    }

    /// Converts Markdown to HTML in one call: checks `src` against the
    /// options' input limit, parses, renders, and recycles the document.
    /// The HTML stays valid until the session's next render. It is the
    /// HTML [`parse`](Self::parse) and [`render_html`](Self::render_html)
    /// give; where nothing needs a leaf block's inline nodes, they are
    /// never made, and the leaf's inline content renders straight from
    /// the scan (decisions 0088 and 0089).
    ///
    /// # Errors
    /// [`InputTooLarge`] when the source is longer than the limit; nothing
    /// is parsed then.
    pub fn to_html(&mut self, src: &str, options: &Options) -> Result<&str, InputTooLarge> {
        #[cfg(feature = "stage1")]
        if let Some(gfm_mask) = options.prepared().gfm_mask {
            if !options.uses_reference_code_span_memo() {
                crate::parser::check_input(src, options)?;
                self.out.clear();
                let (inline, join, _) = self.parse.inline_parts();
                if crate::stage1::to_html_tape(
                    src,
                    options,
                    gfm_mask,
                    self.tile_size,
                    &mut self.tape,
                    inline,
                    join,
                    &mut self.out,
                )
                .is_some()
                {
                    self.stage1_calls += 1;
                    #[cfg(feature = "native-gfm")]
                    if !gfm_mask.is_empty() {
                        self.native_gfm_calls += 1;
                    }
                    return Ok(&self.out);
                }
                self.out.clear();
            }
        }
        self.to_html_fallback(src, options)
    }

    #[allow(clippy::wrong_self_convention)]
    #[cfg_attr(feature = "stage1", cold, inline(never))]
    fn to_html_fallback(&mut self, src: &str, options: &Options) -> Result<&str, InputTooLarge> {
        #[cfg(all(
            feature = "native-gfm",
            not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm"))
        ))]
        if options.prepared().gfm_mask == Some(crate::native_gfm::GfmMask::ALL)
            && !options.uses_reference_code_span_memo()
        {
            // Core-owned canonical GFM one-call fast path (decision 0099):
            // gated strictly on `GfmMask::ALL` because `parse_native_gfm_blocks_reusing`
            // and `render_native_gfm` assume all five GFM extensions are active.
            // Overflow is checked before rendering starts so a registered
            // `CodeHighlighter` is never invoked twice on fallback.
            crate::parser::check_input(src, options)?;
            let document =
                crate::parser::parse_native_gfm_blocks_reusing(src, options, &mut self.parse);
            self.out.clear();
            let (inline, join, tables) = self.parse.native_gfm_parts();
            if !tables.overflow {
                self.native_gfm_calls += 1;
                crate::basic_html::render_native_gfm(
                    &document,
                    options,
                    &mut self.render,
                    &mut self.out,
                    inline,
                    join,
                    tables,
                );
                self.finish(document);
                return Ok(&self.out);
            }
            self.finish(document);
        }
        #[cfg(not(all(feature = "_no-fused", feature = "stage1", target_family = "wasm")))]
        if options.prepared().scan.is_some() && options.prepared().kind_hooks.is_empty() {
            // Where nothing reads a leaf's inline nodes, its inline
            // content renders straight from the scan (decision 0088);
            // with extensions, the leaves they need in the tree parse
            // into it first (decision 0089). When link definitions exist
            // and any leaf must parse into the tree, `parse_all_inlines`
            // parses every leaf into the tree before `post_process` runs
            // (`deferred == Some(&[])`), so `render_fused` renders every
            // leaf from the tree in strict document order without ever
            // recycling or replaying `begin_parse`/`post_process`.
            crate::parser::check_input(src, options)?;
            let parsing = options.begin_parse();
            let document = crate::parser::parse_blocks_reusing(src, &parsing, &mut self.parse);
            self.out.clear();
            let some_in_tree = !options.is_empty();
            let (inline, join, deferred) = self.parse.inline_parts();
            crate::basic_html::render_fused(
                &document,
                options,
                &mut self.render,
                &mut self.out,
                crate::basic_html::LeafScan {
                    parsing: &parsing,
                    inline: &mut *inline,
                    join,
                    deferred: deferred.filter(|_| some_in_tree),
                },
            );
            self.finish(document);
            return Ok(&self.out);
        }
        let document = self.try_parse(src, options)?;
        self.out.clear();
        crate::basic_html::render_reusing(&document, options, &mut self.render, &mut self.out);
        self.finish(document);
        Ok(&self.out)
    }

    /// Ends with a converted document: recycles it, or in a one-off
    /// session, which keeps nothing for a next document, drops it.
    fn finish(&mut self, document: Document<'_>) {
        if self.one_off {
            drop(document);
        } else {
            self.recycle(document);
        }
    }
}

/// Converts Markdown to HTML in one call, as a fresh session's
/// [`to_html`](Session::to_html) does, and returns the HTML: the same
/// HTML [`parse_with`](crate::parser::parse_with) and
/// [`render_with`](crate::basic_html::render_with) give. Where no
/// registered extension needs a leaf block's inline nodes (see
/// [`Extension::inline_from_scan`](crate::extension::Extension::inline_from_scan)),
/// the leaf's inline content renders straight from the scan without
/// becoming tree nodes (decisions 0088 and 0089).
/// To convert many documents, keep a [`Session`] instead.
///
/// ```
/// use zmark_core::extension::Options;
///
/// let html = zmark_core::to_html("Hello, *world*!", &Options::new()).expect("short input");
/// assert_eq!(html, "<p>Hello, <em>world</em>!</p>\n");
/// ```
///
/// # Errors
/// [`InputTooLarge`] when the source is longer than the options' input
/// limit; nothing is parsed then.
pub fn to_html(src: &str, options: &Options) -> Result<String, InputTooLarge> {
    let mut session = Session {
        one_off: true,
        ..Session::new()
    };
    session.to_html(src, options)?;
    Ok(session.out)
}

/// Moves an emptied vector's storage to a vector of another element
/// type with the same layout, most often the same type borrowing for
/// another lifetime: the elements are dropped and the allocation is
/// kept. Collecting an emptied vector's iterator into one whose elements
/// have the same size and alignment reuses the allocation in place; with
/// any other layout it allocates nothing, since there is nothing to
/// collect.
pub(crate) fn reuse<T, U>(mut vec: Vec<T>) -> Vec<U> {
    vec.clear();
    vec.into_iter()
        .map(|_| unreachable!("the vector was emptied"))
        .collect()
}

#[cfg(not(target_arch = "wasm32"))]
impl Session {
    /// Total heap backing capacity retained by this session across its parser
    /// scratch, arena storage, inline session, HTML renderer scratch, output
    /// buffer, and (when `stage1` is enabled) block-tape scratch, in bytes.
    #[must_use]
    pub fn retained_bytes(&self) -> usize {
        let total = self
            .parse
            .retained_bytes()
            .saturating_add(self.render.retained_bytes())
            .saturating_add(self.out.capacity());
        #[cfg(feature = "stage1")]
        let total = total.saturating_add(self.tape.retained_bytes());
        total
    }
}

#[cfg(test)]
mod tests {
    use super::reuse;
    use crate::node::Node;

    #[test]
    fn reuse_keeps_the_allocation() {
        let mut nodes: Vec<Node<'_>> = Vec::with_capacity(100);
        nodes.push(Node::Paragraph);
        let pointer = nodes.as_ptr().cast::<u8>();
        let moved: Vec<Node<'static>> = reuse(nodes);
        assert!(moved.is_empty());
        assert_eq!(moved.capacity(), 100);
        assert_eq!(moved.as_ptr().cast::<u8>(), pointer);
    }

    #[cfg(all(feature = "native-gfm", not(feature = "stage1")))]
    #[test]
    fn non_stage1_native_gfm_strictly_requires_gfm_mask_all() {
        use crate::basic_html::render_with;
        use crate::extension::Options;
        use crate::parser::parse_with;

        let src = "| a |\n| - |\n| ~~b~~ alice@example.com <script>x</script> |\n\n- [x] done\n";
        let mut partial = Options::new();
        partial.extension(crate::native_gfm::tables());

        let mut full_gfm = Options::new();
        full_gfm
            .extension(crate::native_gfm::tables())
            .extension(crate::native_gfm::strikethrough())
            .extension(crate::native_gfm::autolink())
            .extension(crate::native_gfm::tasklist())
            .extension(crate::native_gfm::tagfilter());

        let mut session = super::Session::new();
        let got_partial = session.to_html(src, &partial).expect("partial").to_owned();
        assert_eq!(session.native_gfm_call_count(), 0);
        assert_eq!(
            got_partial,
            render_with(&parse_with(src, &partial), &partial)
        );

        let got_full = session.to_html(src, &full_gfm).expect("full").to_owned();
        assert_eq!(session.native_gfm_call_count(), 1);
        assert_eq!(
            got_full,
            render_with(&parse_with(src, &full_gfm), &full_gfm)
        );
    }
}
