//! The kinds of nodes a parsed document can contain.

use std::borrow::Cow;

use crate::span::Span;

/// A link reference definition collected during block parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkDef<'a> {
    /// The raw label as written, between the brackets.
    pub label: Cow<'a, str>,
    /// The destination URL as written.
    pub destination: Cow<'a, str>,
    /// The optional title as written.
    pub title: Option<Cow<'a, str>>,
}

/// What kind of node this is.
///
/// Block nodes form the tree's structure; leaf blocks hold inline nodes as
/// children. Inline nodes carry the content inside paragraphs, headings and
/// list items.
///
/// A node takes 32 bytes: the payloads larger than a string (links, code
/// and HTML blocks, extension nodes) are boxed, so the common nodes (text,
/// paragraphs, emphasis) do not pay for them (decision 0072).
#[derive(Debug, Clone, PartialEq)]
pub enum Node<'a> {
    /// The document root.
    Document,
    /// A `>` block quote.
    BlockQuote,
    /// A list; its children are [`Node::Item`] nodes.
    List(ListData),
    /// One item of a list.
    Item(ItemData),
    /// An ATX or setext heading; children are its inline content.
    Heading(HeadingData),
    /// A `---`, `***` or `___` rule.
    ThematicBreak,
    /// A paragraph; children are its inline content.
    Paragraph,
    /// An indented or fenced code block.
    CodeBlock(Box<CodeBlockData<'a>>),
    /// A raw HTML block (one of the seven kinds).
    HtmlBlock(Box<HtmlBlockData<'a>>),
    /// Inline text, the default inline content.
    Text(Cow<'a, str>),
    /// An inline code span.
    CodeSpan(Cow<'a, str>),
    /// A raw HTML tag or other inline HTML construct, verbatim.
    InlineHtml(Cow<'a, str>),
    /// A line break within a paragraph, rendered as a newline.
    SoftBreak,
    /// A hard line break (two trailing spaces or a backslash).
    HardBreak,
    /// Emphasis (`*foo*`).
    Emphasis,
    /// Strong emphasis (`**foo**`).
    Strong,
    /// A link or image; children are the link text.
    Link(Box<LinkData<'a>>),
    /// An extension node: a kind an extension declared, with its
    /// attributes and children. Unrendered kinds produce no output and
    /// are reported by `check`.
    Extension(Box<crate::extension::ExtNode>),
}

/// The data of a [`Node::List`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListData {
    /// Whether the list is ordered (`1.`) rather than bullet (`-`).
    pub ordered: bool,
    /// The marker character: `-`, `+`, `*`, or the ordered delimiter `.`/`)`.
    pub marker: u8,
    /// The number the first item claims to be, for ordered lists.
    pub start: u64,
    /// Whether the list is tight (no blank lines inside).
    pub tight: bool,
}

/// The data of a [`Node::Item`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ItemData {
    /// How many columns the item's marker plus padding occupy.
    pub padding: u32,
}

/// The data of a [`Node::Heading`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadingData {
    /// The heading level, 1 to 6.
    pub level: u8,
    /// Whether the heading came from a setext underline rather than `#`s.
    pub setext: bool,
}

/// The data of a [`Node::CodeBlock`].
#[derive(Debug, Clone, PartialEq)]
pub struct CodeBlockData<'a> {
    /// Whether the block came from a ``` or ~~~ fence.
    pub fenced: bool,
    /// The fence character (backtick or tilde) when fenced.
    pub fence_char: u8,
    /// The info string after the opening fence, when present.
    pub info: Option<Cow<'a, str>>,
    /// The literal code text, lines separated by `\n`, ending with `\n`.
    pub literal: Cow<'a, str>,
}

/// The data of a [`Node::HtmlBlock`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HtmlBlockData<'a> {
    /// Which of the seven HTML block kinds this is (1 to 7).
    pub kind: u8,
    /// The raw HTML text, lines separated by `\n`.
    pub literal: Cow<'a, str>,
}

/// The data of a [`Node::Link`].
#[derive(Debug, Clone, PartialEq)]
pub struct LinkData<'a> {
    /// The destination URL, cleaned per the specification.
    pub url: Cow<'a, str>,
    /// The optional title, cleaned per the specification.
    pub title: Option<Cow<'a, str>>,
    /// Whether this is an image (`![text](url)`) rather than a link.
    pub image: bool,
    /// The link's reference provenance: `Some` when the link resolved
    /// through a link reference definition rather than an inline
    /// destination, carrying the label as written and the reference
    /// form. `None` for inline links, images and autolinks.
    pub reference: Option<LinkRef<'a>>,
}

/// Which reference form produced a [`Node::Link`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkRefKind {
    /// A full reference: the link text plus a separate label,
    /// `[text][label]`.
    Full,
    /// A collapsed reference: the link text as its own empty label,
    /// `[text][]`.
    Collapsed,
    /// A shortcut reference: the link text alone, `[text]`.
    Shortcut,
}

/// The reference provenance of a [`Node::Link`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRef<'a> {
    /// The label as written: the separate label for a full reference,
    /// the link text for collapsed and shortcut references.
    pub label: Cow<'a, str>,
    /// Which reference form the source used.
    pub kind: LinkRefKind,
}

/// A link reference definition with the source span of its construct,
/// in document order. Every definition scanned appears here, including
/// duplicates the first definition shadows in [`crate::Document::link_defs`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpannedDef<'a> {
    /// The definition's fields.
    pub def: LinkDef<'a>,
    /// The source span of the definition construct: from the opening
    /// bracket through the end of the line the definition ends on,
    /// excluding that line's ending.
    pub span: Span,
    /// `false` when what looked like a title followed the destination
    /// but had more text after it on its line. Such a title is not part
    /// of the definition: `def` has no title, and the title's line stays
    /// paragraph text. (Before M20, `def` kept that title for link
    /// resolution, as cmark 0.31.2 as released does; the specification,
    /// commonmark.js and later cmark do not.)
    pub titled: bool,
}

/// Every kind name [`Node::kind_name`] gives, in the order of
/// [`Node::kind_index`]; extension nodes have the last.
pub(crate) const KIND_NAMES: [&str; 18] = [
    "document",
    "blockquote",
    "list",
    "item",
    "heading",
    "thematic_break",
    "paragraph",
    "code_block",
    "html_block",
    "text",
    "code_span",
    "inline_html",
    "soft_break",
    "hard_break",
    "emphasis",
    "strong",
    "link",
    "extension",
];

impl<'a> Node<'a> {
    /// The node's kind name, stable across versions: `document`,
    /// `blockquote`, `list`, `item`, `heading`, `thematic_break`,
    /// `paragraph`, `code_block`, `html_block`, `text`, `code_span`,
    /// `inline_html`, `soft_break`, `hard_break`, `emphasis`,
    /// `strong`, `link`. Extension nodes use the extension's kind
    /// name instead, so this is only called on core nodes.
    #[must_use]
    pub fn kind_name(&self) -> &'static str {
        KIND_NAMES[self.kind_index()]
    }

    /// The node's place in [`KIND_NAMES`], which tables kept per kind
    /// are indexed by.
    pub(crate) fn kind_index(&self) -> usize {
        match self {
            Node::Document => 0,
            Node::BlockQuote => 1,
            Node::List(_) => 2,
            Node::Item(_) => 3,
            Node::Heading(_) => 4,
            Node::ThematicBreak => 5,
            Node::Paragraph => 6,
            Node::CodeBlock(_) => 7,
            Node::HtmlBlock(_) => 8,
            Node::Text(_) => 9,
            Node::CodeSpan(_) => 10,
            Node::InlineHtml(_) => 11,
            Node::SoftBreak => 12,
            Node::HardBreak => 13,
            Node::Emphasis => 14,
            Node::Strong => 15,
            Node::Link(_) => 16,
            Node::Extension(_) => 17,
        }
    }
}
