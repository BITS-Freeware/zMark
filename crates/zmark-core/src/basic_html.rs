//! The HTML renderer, with the URL safety policy and the raw HTML policy.
//!
//! It renders the document tree with the reference implementation's exact
//! line-breaking conventions (`cr` writes a newline only when the output
//! does not already end with one, and the closing tags of lists, items,
//! headings and paragraphs carry their own newline), so every specification
//! example compares byte for byte. The renderer stays in the core rather
//! than in the `zmark-html` crate (decision 0039).
//!
//! The walk is explicit: both the block and the inline recursion are
//! flattened into a work stack, so arbitrarily deep nesting cannot
//! overflow the call stack.

use crate::arena::{Arena, NodeId};
use crate::node::{ListData, Node};

/// Renders a parsed document to HTML the way milestone M1 does.
///
/// The output ends with a newline after the last block, exactly as the
/// reference implementations emit it; an empty document renders as
/// nothing.
#[must_use]
pub fn render(document: &crate::parser::Document<'_>) -> String {
    render_with(document, &crate::extension::Options::new())
}

/// Renders the document's HTML with the given options: extensions
/// registered in `options` render the node kinds they declared.
/// Extension kinds with no registered renderer produce no output.
#[must_use]
pub fn render_with(
    document: &crate::parser::Document<'_>,
    options: &crate::extension::Options,
) -> String {
    let mut renderer = Renderer {
        arena: &document.arena,
        extensions: options.extensions(),
        filters: options
            .extensions()
            .iter()
            .filter(|extension| extension.filters_html())
            .cloned()
            .collect(),
        highlighter: options.code_highlighter().cloned(),
        highlight_limit: options.highlight_limit(),
        raw_html: options.raw_html_policy(),
        out: String::new(),
        saved: Vec::new(),
        captured: Vec::new(),
    };
    for extension in options.extensions() {
        extension.begin_render();
    }
    let mut stack: Vec<Step> = document
        .arena
        .children(document.root)
        .iter()
        .rev()
        .map(|child| Step::Block(*child, false))
        .collect();
    while let Some(step) = stack.pop() {
        renderer.run(step, &mut stack);
    }
    for extension in options.extensions() {
        extension.document_suffix(&mut renderer.out);
    }
    // Every block's HTML ends with a newline, as the reference
    // implementations emit it; a document's output therefore ends with
    // one unless the document is empty.
    renderer.out
}

/// One pending piece of rendering work.
#[derive(Debug)]
enum Step {
    /// Writes a newline unless the output already ends with one.
    Cr,
    /// Writes pre-rendered text.
    Text(String),
    /// Writes pre-rendered raw HTML text, running each `<` past the
    /// filtering extensions when any are registered.
    Filtered(String),
    /// Renders one block node; `tight` is true inside a tight list's item.
    Block(NodeId, bool),
    /// Renders one list item, whose children get `tight`.
    Item(NodeId, bool),
    /// Renders one node's inline children.
    Inline(NodeId),
    /// Renders an extension node with its children, per its kind's
    /// declaration: schedules a capture of each child, then the finish.
    Extension(crate::extension::ExtNode, NodeId),
    /// Renders one child of an extension node into a fresh buffer, as
    /// inline content or as a block: the current output is set aside
    /// until the matching `EndCapture`.
    Capture(NodeId, bool),
    /// Ends the innermost capture: its buffer joins the captured
    /// children and the set-aside output is restored.
    EndCapture,
    /// Hands an extension node its captured children's HTML. For a
    /// block node, `wrapper` holds the output lengths before and after
    /// its leading line break, so a node that renders nothing leaves no
    /// line break behind.
    FinishExtension(Box<FinishExtension>),
}

/// The state an extension node's finish step needs.
#[derive(Debug)]
struct FinishExtension {
    ext: crate::extension::ExtNode,
    id: NodeId,
    wrapper: Option<(usize, usize)>,
}

/// The renderer's internals, visible to the extension context types in
/// `extension` that drive them.
pub(crate) struct Renderer<'a> {
    pub(crate) arena: &'a Arena<'a>,
    pub(crate) extensions: &'a [std::sync::Arc<dyn crate::extension::Extension>],
    /// The registered extensions that filter raw HTML output; empty
    /// when none do, which keeps raw literals on their verbatim path.
    pub(crate) filters: Vec<std::sync::Arc<dyn crate::extension::Extension>>,
    /// The fenced-code highlighter, `None` by default: every fenced
    /// block then renders as plain escaped code.
    pub(crate) highlighter: Option<std::sync::Arc<dyn crate::extension::CodeHighlighter>>,
    /// The longest code offered to the highlighter, `None` when
    /// unlimited; longer blocks render as plain code.
    pub(crate) highlight_limit: Option<usize>,
    /// What raw HTML from the source becomes (decision 0054).
    pub(crate) raw_html: crate::extension::RawHtml,
    pub(crate) out: String,
    /// Outputs set aside while an extension node's child renders into
    /// a fresh buffer, innermost last.
    pub(crate) saved: Vec<String>,
    /// Children's HTML captured for extension nodes whose finish step
    /// has not run yet, in document order, innermost node's last.
    pub(crate) captured: Vec<String>,
}

/// What [`RawHtml::Omit`](crate::extension::RawHtml::Omit) writes in
/// place of each piece of raw HTML: the reference implementation's
/// safe-mode marker, byte for byte.
pub const RAW_HTML_OMITTED: &str = "<!-- raw HTML omitted -->";

impl Renderer<'_> {
    /// Emits a raw HTML literal under the raw HTML policy: escaped
    /// under `Escape`, replaced by [`RAW_HTML_OMITTED`] under `Omit`,
    /// and under `Allow` run each `<` past the filtering extensions
    /// when any are registered. A literal that starts at
    /// (or holds) a disallowed tag start — tag name matched
    /// case-insensitively, followed by whitespace, `>` or `/>` — has
    /// that `<` replaced with `&lt;`; everything else passes through
    /// byte for byte.
    fn push_filtered(&mut self, literal: &str) {
        match self.raw_html {
            crate::extension::RawHtml::Allow => {}
            crate::extension::RawHtml::Escape => {
                self.out.push_str(&escape_html(literal));
                return;
            }
            crate::extension::RawHtml::Omit => {
                self.out.push_str(RAW_HTML_OMITTED);
                return;
            }
        }
        if self.filters.is_empty() {
            self.out.push_str(literal);
            return;
        }
        let bytes = literal.as_bytes();
        let mut start = 0;
        while start < bytes.len() {
            let Some(at) = literal[start..].find('<') else {
                self.out.push_str(&literal[start..]);
                break;
            };
            let at = start + at;
            self.out.push_str(&literal[start..at]);
            let allowed = self
                .filters
                .iter()
                .all(|extension| extension.html_filter(&bytes[at..]));
            self.out.push_str(if allowed { "<" } else { "&lt;" });
            start = at + 1;
        }
    }

    /// Whether nodes of this kind declared their content as inline
    /// text, which decides how the node's children render and whether
    /// the inline phase parses its text child.
    fn kind_is_inline_text(&self, kind: &str) -> bool {
        self.extensions.iter().any(|extension| {
            extension
                .kinds()
                .iter()
                .any(|decl| decl.inline_text && decl.kind == kind)
        })
    }

    /// Schedules an extension node: each child renders into its own
    /// buffer, then the finish step hands the registered extensions the
    /// rendered children along with their nodes. The children go
    /// through the work stack rather than a nested render, so extension
    /// nodes nest as deep as the input does without growing the call
    /// stack.
    fn schedule_extension(
        &self,
        ext: crate::extension::ExtNode,
        id: NodeId,
        wrapper: Option<(usize, usize)>,
        stack: &mut Vec<Step>,
    ) {
        let inline = self.kind_is_inline_text(&ext.kind);
        stack.push(Step::FinishExtension(Box::new(FinishExtension {
            ext,
            id,
            wrapper,
        })));
        for child in self.arena.children(id).iter().rev() {
            stack.push(Step::Capture(*child, inline));
        }
    }

    /// Starts a child's capture (see [`Step::Capture`]).
    fn capture(&mut self, child: NodeId, inline: bool, stack: &mut Vec<Step>) {
        self.saved.push(std::mem::take(&mut self.out));
        stack.push(Step::EndCapture);
        if inline {
            self.inline_child(child, stack);
        } else {
            stack.push(Step::Block(child, false));
        }
    }

    /// Ends the innermost capture (see [`Step::EndCapture`]).
    fn end_capture(&mut self) {
        let restored = self.saved.pop().expect("a capture is open");
        let html = std::mem::replace(&mut self.out, restored);
        self.captured.push(html);
    }

    /// Hands an extension node to the registered extensions with its
    /// captured children. Extensions render in registration order; a
    /// kind no extension claims produces nothing.
    fn finish_extension(&mut self, finish: &FinishExtension) {
        let arena = self.arena;
        let ids = arena.children(finish.id);
        let htmls = self.captured.split_off(self.captured.len() - ids.len());
        let children: Vec<crate::extension::RenderedChild<'_>> = ids
            .iter()
            .zip(htmls)
            .map(|(child, html)| {
                let node = match arena.kind(*child) {
                    crate::node::Node::Extension(ext) => Some(ext),
                    _ => None,
                };
                let core_kind = match arena.kind(*child) {
                    crate::node::Node::Extension(_) => None,
                    core => Some(core.kind_name()),
                };
                crate::extension::RenderedChild {
                    node,
                    core_kind,
                    html,
                }
            })
            // An extension child that renders nothing here (a footnote
            // definition, whose place is the end of the document) is
            // not there for its parent's hook either.
            .filter(|child| child.node.is_none() || !child.html.is_empty())
            .collect();
        for extension in self.extensions {
            extension.render(&finish.ext, &children, &mut self.out);
        }
        if let Some((before, opened)) = finish.wrapper {
            if self.out.len() == opened {
                self.out.truncate(before);
            }
        }
    }

    fn run(&mut self, step: Step, stack: &mut Vec<Step>) {
        match step {
            Step::Cr => self.cr(),
            Step::Text(text) => self.out.push_str(&text),
            Step::Filtered(text) => self.push_filtered(&text),
            Step::Block(id, tight) => self.block(id, tight, stack),
            Step::Item(id, tight) => self.item(id, tight, stack),
            Step::Inline(id) => self.inline(id, stack),
            Step::Extension(ext, id) => self.schedule_extension(ext, id, None, stack),
            Step::Capture(child, inline) => self.capture(child, inline, stack),
            Step::EndCapture => self.end_capture(),
            Step::FinishExtension(finish) => self.finish_extension(&finish),
        }
    }

    /// Writes a newline unless the output is empty or already ends with one.
    fn cr(&mut self) {
        if !self.out.is_empty() && !self.out.ends_with('\n') {
            self.out.push('\n');
        }
    }

    /// Pushes `id`'s children as block steps, in document order.
    fn push_children(&self, id: NodeId, tight: bool, stack: &mut Vec<Step>) {
        for child in self.arena.children(id).iter().rev() {
            stack.push(Step::Block(*child, tight));
        }
    }

    /// Expands one block node into work-stack steps.
    fn block(&mut self, id: NodeId, tight: bool, stack: &mut Vec<Step>) {
        match self.arena.kind(id) {
            Node::Document => {
                // A document inside the tree (an extension can build
                // one) renders its blocks in place.
                self.push_children(id, tight, stack);
            }
            Node::BlockQuote => {
                self.cr();
                self.out.push_str("<blockquote>\n");
                stack.push(Step::Text("</blockquote>\n".to_owned()));
                stack.push(Step::Cr);
                self.push_children(id, false, stack);
            }
            Node::List(data) => {
                let item_tight = data.tight;
                let open = self.list_open_tag(data);
                self.cr();
                self.out.push_str(&open);
                stack.push(Step::Text(if data.ordered {
                    "</ol>\n".to_owned()
                } else {
                    "</ul>\n".to_owned()
                }));
                for item in self.arena.children(id).iter().rev() {
                    stack.push(Step::Item(*item, item_tight));
                }
            }
            Node::Item(_) => {
                // An item renders through its list; one an extension
                // moved out of its list renders as a loose item.
                stack.push(Step::Item(id, false));
            }
            Node::Heading(data) => {
                let level = data.level;
                let level_char = char::from(b'0' + level);
                if let Some(ext_index) = self.arena.extension_of(id) {
                    if let Some(ext) = self.extensions.get(ext_index) {
                        self.render_marked_heading(ext, id);
                        return;
                    }
                    // The claiming extension is not registered for
                    // this render; the heading falls back to its
                    // built-in rendering.
                }
                self.cr();
                self.out.push_str("<h");
                self.out.push(level_char);
                self.out.push('>');
                stack.push(Step::Text(format!("</h{level_char}>\n")));
                stack.push(Step::Inline(id));
            }
            Node::ThematicBreak => {
                self.cr();
                self.out.push_str("<hr />\n");
            }
            Node::Paragraph => {
                if tight {
                    stack.push(Step::Inline(id));
                } else {
                    self.cr();
                    self.out.push_str("<p>");
                    stack.push(Step::Text("</p>\n".to_owned()));
                    stack.push(Step::Inline(id));
                }
            }
            Node::Extension(ext) => {
                // The hook emits its own line breaks; a table's rows
                // and cells are placed by its hooks. A block that
                // renders nothing here (a footnote definition, whose
                // place is the end of the document) leaves no line
                // break behind either.
                let before = self.out.len();
                self.cr();
                let opened = self.out.len();
                self.schedule_extension(ext.clone(), id, Some((before, opened)), stack);
            }
            Node::CodeBlock(data) => {
                self.cr();
                self.out.push_str("<pre><code");
                if let Some(info) = &data.info {
                    if !info.is_empty() {
                        self.out.push_str(" class=\"");
                        if !info.starts_with("language-") {
                            self.out.push_str("language-");
                        }
                        let word_end = info.find([' ', '\t']).unwrap_or(info.len());
                        self.out.push_str(&escape_html(&info[..word_end]));
                        self.out.push('"');
                    }
                }
                self.out.push('>');
                // Highlighting is a render-level option: the highlighter
                // hook answers for the language token of the info
                // string, and a decline (unknown language) or a fenced
                // flag of false falls through to plain escaped code —
                // byte-identical to the non-highlighting output. A
                // block over the highlighting budget is never offered.
                let within_budget = self
                    .highlight_limit
                    .is_none_or(|limit| data.literal.len() <= limit);
                let highlighted = if data.fenced && within_budget {
                    let language = data.info.as_ref().map(|info| {
                        let word_end = info.find([' ', '\t']).unwrap_or(info.len());
                        &info[..word_end]
                    });
                    match (&self.highlighter, language) {
                        (Some(hook), Some(language)) if !language.is_empty() => {
                            hook.highlight(&data.literal, language)
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                match highlighted {
                    Some(tokens) => self.out.push_str(&tokens),
                    None => self.out.push_str(&escape_html(&data.literal)),
                }
                self.out.push_str("</code></pre>\n");
            }
            Node::HtmlBlock(data) => {
                // The literal's lines are already newline-terminated; emit
                // it as-is between conditional newlines, as the reference
                // renderer does, so trailing blank lines inside the block
                // are preserved. Each `<` runs past the filtering
                // extensions when any are registered.
                self.cr();
                self.push_filtered(&data.literal);
                self.cr();
            }
            _ => {
                // Inline nodes only appear inside leaf blocks.
            }
        }
    }

    /// Expands one list item: `<li>`, its children, then `</li>`.
    ///
    /// An item the parse phase claimed for an extension renders through
    /// that extension's render override instead.
    fn item(&mut self, id: NodeId, tight: bool, stack: &mut Vec<Step>) {
        if let Some(ext_index) = self.arena.extension_of(id) {
            if let Some(ext) = self.extensions.get(ext_index) {
                self.render_marked_item(ext, id, tight);
                return;
            }
            // The claiming extension is not registered for this render;
            // the item falls back to its built-in rendering.
        }
        self.cr();
        self.out.push_str("<li>");
        stack.push(Step::Text("</li>\n".to_owned()));
        self.push_children(id, tight, stack);
    }

    /// Renders a claimed item through its extension's render override:
    /// the hook writes the whole item's output, pulling the children in
    /// through the override children so each child renders with the
    /// built-in renderer's exact conventions.
    fn render_marked_item(
        &mut self,
        ext: &std::sync::Arc<dyn crate::extension::Extension>,
        id: NodeId,
        tight: bool,
    ) {
        self.cr();
        let kind = match self.arena.kind(id) {
            Node::Item(_) => "item",
            _ => return,
        };
        let attrs = self.arena.attrs(id).to_vec();
        let children_ids = self.arena.children(id).to_vec();
        let mut saved = std::mem::take(&mut self.out);
        let mut children = crate::extension::OverrideChildren {
            renderer: self,
            children: &children_ids,
            tight,
            inline: false,
            next: 0,
        };
        let core = crate::extension::CoreNode {
            kind,
            attrs: &attrs,
        };
        ext.render_override(&core, &mut children, &mut saved);
        self.out = saved;
    }

    /// Renders a claimed heading through its extension's render
    /// override: like a claimed item, except the children pull through
    /// as inline content, the way a heading's own rendering does.
    fn render_marked_heading(
        &mut self,
        ext: &std::sync::Arc<dyn crate::extension::Extension>,
        id: NodeId,
    ) {
        self.cr();
        let kind = match self.arena.kind(id) {
            Node::Heading(_) => "heading",
            _ => return,
        };
        let attrs = self.arena.attrs(id).to_vec();
        let children_ids = self.arena.children(id).to_vec();
        let mut saved = std::mem::take(&mut self.out);
        let mut children = crate::extension::OverrideChildren {
            renderer: self,
            children: &children_ids,
            tight: false,
            inline: true,
            next: 0,
        };
        let core = crate::extension::CoreNode {
            kind,
            attrs: &attrs,
        };
        ext.render_override(&core, &mut children, &mut saved);
        self.out = saved;
    }

    /// Renders one block node into a given output string with the same
    /// walk and conventions as the main rendering pass. The override
    /// children use it, with `self.out` swapped out for the caller's
    /// buffer so every conditional newline sees the output as it stands.
    pub(crate) fn render_block_into(&mut self, id: NodeId, tight: bool, out: &mut String) {
        std::mem::swap(self.out_mut(), out);
        let mut stack = Vec::new();
        stack.push(Step::Block(id, tight));
        while let Some(step) = stack.pop() {
            self.run(step, &mut stack);
        }
        std::mem::swap(self.out_mut(), out);
    }

    /// Renders one inline node into a given output string with the same
    /// walk and conventions as the main rendering pass, for override
    /// children that render inline.
    pub(crate) fn render_inline_into(&mut self, id: NodeId, out: &mut String) {
        std::mem::swap(self.out_mut(), out);
        let mut stack = Vec::new();
        self.inline_child(id, &mut stack);
        while let Some(step) = stack.pop() {
            self.run(step, &mut stack);
        }
        std::mem::swap(self.out_mut(), out);
    }

    /// The renderer's output buffer, borrowed mutably through the field.
    fn out_mut(&mut self) -> &mut String {
        &mut self.out
    }

    /// Writes the opening tag of a list: `<ol>` with a `start` attribute
    /// when the first item is not numbered one.
    fn list_open_tag(&self, data: &ListData) -> String {
        if data.ordered {
            let mut tag = String::from("<ol");
            if data.start != 1 {
                tag.push_str(" start=\"");
                tag.push_str(&data.start.to_string());
                tag.push('"');
            }
            tag.push_str(">\n");
            tag
        } else {
            String::from("<ul>\n")
        }
    }

    /// Expands a leaf block's inline content into work-stack steps.
    fn inline(&mut self, id: NodeId, stack: &mut Vec<Step>) {
        for child in self.arena.children(id).iter().rev() {
            self.inline_child(*child, stack);
        }
    }

    /// Expands one inline node into work-stack steps.
    fn inline_child(&mut self, child: NodeId, stack: &mut Vec<Step>) {
        {
            match self.arena.kind(child) {
                Node::Text(text) => stack.push(Step::Text(escape_html(text))),
                Node::CodeSpan(text) => stack.push(Step::Text(format!(
                    "<code>{}</code>",
                    escape_html(&crate::inline::normalize_code(text))
                ))),
                Node::InlineHtml(raw) => stack.push(Step::Filtered(raw.to_string())),
                Node::SoftBreak => stack.push(Step::Text("\n".to_owned())),
                Node::HardBreak => stack.push(Step::Text("<br />\n".to_owned())),
                Node::Emphasis => {
                    stack.push(Step::Text("</em>".to_owned()));
                    stack.push(Step::Inline(child));
                    stack.push(Step::Text("<em>".to_owned()));
                }
                Node::Strong => {
                    stack.push(Step::Text("</strong>".to_owned()));
                    stack.push(Step::Inline(child));
                    stack.push(Step::Text("<strong>".to_owned()));
                }
                Node::Link(data) if data.image => {
                    let mut tag = String::from("<img src=\"");
                    if !data.url.is_empty() && !is_dangerous_url(&data.url) {
                        tag.push_str(&escape_href(&data.url));
                    }
                    tag.push_str("\" alt=\"");
                    tag.push_str(&escape_html(&self.plain_text(child)));
                    if let Some(title) = &data.title {
                        tag.push_str("\" title=\"");
                        tag.push_str(&escape_html(title));
                    }
                    tag.push_str("\" />");
                    stack.push(Step::Text(tag));
                }
                Node::Link(data) => {
                    let mut tag = String::from("<a href=\"");
                    if !data.url.is_empty() && !is_dangerous_url(&data.url) {
                        tag.push_str(&escape_href(&data.url));
                    }
                    if let Some(title) = &data.title {
                        tag.push_str("\" title=\"");
                        tag.push_str(&escape_html(title));
                    }
                    tag.push_str("\">");
                    stack.push(Step::Text("</a>".to_owned()));
                    stack.push(Step::Inline(child));
                    stack.push(Step::Text(tag));
                }
                Node::Extension(ext) => {
                    stack.push(Step::Extension(ext.clone(), child));
                }
                Node::Document
                | Node::BlockQuote
                | Node::List(_)
                | Node::Item(_)
                | Node::Heading(_)
                | Node::ThematicBreak
                | Node::Paragraph
                | Node::CodeBlock(_)
                | Node::HtmlBlock(_) => {}
            }
        }
    }

    /// The plain text of an inline subtree, as image alt text. The walk is
    /// iterative so deeply nested images cannot overflow the stack.
    fn plain_text(&self, id: NodeId) -> String {
        let mut out = String::new();
        let mut stack: Vec<NodeId> = self.arena.children(id).iter().rev().copied().collect();
        while let Some(node) = stack.pop() {
            match self.arena.kind(node) {
                Node::Text(text) | Node::InlineHtml(text) => out.push_str(text),
                Node::CodeSpan(text) => out.push_str(&crate::inline::normalize_code(text)),
                Node::SoftBreak | Node::HardBreak => out.push(' '),
                _ => stack.extend(self.arena.children(node).iter().rev().copied()),
            }
        }
        out
    }
}

/// Whether a URL is one the default (safe) rendering suppresses: the
/// `javascript:`, `vbscript:`, `file:` and `data:` schemes, except the
/// image data schemes (`data:image/png`, `gif`, `jpeg` and `webp`).
///
/// Schemes are case-insensitive (RFC 3986, section 3.1), so the match
/// ignores ASCII case exactly as the reference implementation does:
/// `JavaScript:` is as dangerous as `javascript:`. Matching is by bytes
/// so multi-byte characters in the URL cannot split a comparison.
///
/// The HTML renderer applies this to every link and image destination,
/// rendering an empty `href` or `src` in place of a dangerous URL.
/// Extensions that render URLs of their own call it the same way, so a
/// link an extension creates is held to the same policy as a core one.
#[must_use]
pub fn is_dangerous_url(url: &str) -> bool {
    let bytes = url.as_bytes();
    let has_prefix = |prefix: &[u8]| {
        bytes.len() >= prefix.len() && bytes[..prefix.len()].eq_ignore_ascii_case(prefix)
    };
    if has_prefix(b"data:image/") {
        let rest = &bytes[11..];
        for ext in [&b"png"[..], &b"gif"[..], &b"jpeg"[..], &b"webp"[..]] {
            if rest.len() >= ext.len() && rest[..ext.len()].eq_ignore_ascii_case(ext) {
                return false;
            }
        }
        return true;
    }
    has_prefix(b"javascript:")
        || has_prefix(b"vbscript:")
        || has_prefix(b"file:")
        || has_prefix(b"data:")
}

/// Escapes a URL for use in an `href` or `src` attribute: bytes outside
/// the safe set percent-encode, and `&` and `'` become entities.
/// Extensions rendering URLs of their own use the same escaping, so
/// attributes stay consistent across the built-in and extension output.
pub fn escape_href(url: &str) -> String {
    const HREF_SAFE: [bool; 256] = {
        let mut table = [false; 256];
        let mut i = 0usize;
        while i < 256 {
            let c = i as u8;
            table[i] = c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    b'-' | b'_'
                        | b'.'
                        | b'+'
                        | b'!'
                        | b'*'
                        | b'('
                        | b')'
                        | b','
                        | b'%'
                        | b'#'
                        | b'@'
                        | b'?'
                        | b'='
                        | b';'
                        | b':'
                        | b'/'
                        | b'$'
                        | b'~'
                );
            i += 1;
        }
        table
    };
    let mut out = String::with_capacity(url.len());
    for &byte in url.as_bytes() {
        if HREF_SAFE[byte as usize] {
            out.push(byte as char);
        } else if byte == b'&' {
            out.push_str("&amp;");
        } else if byte == b'\'' {
            out.push_str("&#x27;");
        } else {
            out.push('%');
            out.push(
                char::from_digit(u32::from(byte >> 4), 16)
                    .unwrap_or('0')
                    .to_ascii_uppercase(),
            );
            out.push(
                char::from_digit(u32::from(byte & 0xF), 16)
                    .unwrap_or('0')
                    .to_ascii_uppercase(),
            );
        }
    }
    out
}

/// Escapes text the way the reference implementation does: `&`, `<`, `>` and
/// `"` become entities; `'` and `/` stay raw.
///
/// Public so sibling crates (the highlighting module) escape byte-for-byte
/// identically; the HTML renderer and the highlighter must agree exactly
/// on what is escaped, or a highlighted block and a plain block would
/// differ outside the spans.
pub fn escape_html(text: &str) -> String {
    // Byte-level scan with bulk runs between escapes: the escapable bytes
    // are all ASCII, so a non-ASCII byte can never start an escape and
    // runs may be copied verbatim, including multi-byte characters.
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len() + 16);
    let mut run = 0usize;
    for (i, &byte) in bytes.iter().enumerate() {
        match byte {
            b'&' => {
                out.push_str(&text[run..i]);
                out.push_str("&amp;");
                run = i + 1;
            }
            b'<' => {
                out.push_str(&text[run..i]);
                out.push_str("&lt;");
                run = i + 1;
            }
            b'>' => {
                out.push_str(&text[run..i]);
                out.push_str("&gt;");
                run = i + 1;
            }
            b'"' => {
                out.push_str(&text[run..i]);
                out.push_str("&quot;");
                run = i + 1;
            }
            _ => {}
        }
    }
    out.push_str(&text[run..]);
    out
}
