//! The mdast node types, in the exact field order the reference
//! implementation serializes them, so the exported trees match its JSON
//! byte for byte.

use serde::Serialize;
use serde_json::Value;

use crate::Position;

macro_rules! mdast_struct {
    (
        $(#[$doc:meta])*
        $name:ident {
            $($(#[$field_doc:meta])* [$serde:literal] $field:ident : $ty:ty),* $(,)?
        }
    ) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, Serialize)]
        pub struct $name {
            #[serde(rename = "type")]
            pub type_: &'static str,
            $(#[serde(rename = $serde)] pub $field: $ty,)*
        }
    };
}

mdast_struct!(
    /// The document root.
    Root { ["children"] children: Vec<Mdast>, ["position"] position: Position }
);
mdast_struct!(
    /// A `>` block quote.
    BlockQuote { ["children"] children: Vec<Mdast>, ["position"] position: Position }
);
mdast_struct!(
    /// A list; `children` are list items.
    List {
        ["ordered"] ordered: bool,
        ["start"] start: Option<u64>,
        ["spread"] spread: bool,
        ["children"] children: Vec<Mdast>,
        ["position"] position: Position
    }
);
mdast_struct!(
    /// One list item.
    ListItem {
        ["spread"] spread: bool,
        ["checked"] checked: Option<bool>,
        ["children"] children: Vec<Mdast>,
        ["position"] position: Position
    }
);
/// An ATX or setext heading. `data` carries the `id` the heading
/// identifiers extension assigns, as `hProperties`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Heading {
    #[serde(rename = "type")]
    pub type_: &'static str,
    #[serde(rename = "depth")]
    pub depth: u8,
    #[serde(rename = "children")]
    pub children: Vec<Mdast>,
    #[serde(rename = "data", skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(rename = "position")]
    pub position: Position,
}
mdast_struct!(
    /// A `---`, `***` or `___` rule.
    ThematicBreak { ["position"] position: Position }
);
mdast_struct!(
    /// A paragraph.
    Paragraph { ["children"] children: Vec<Mdast>, ["position"] position: Position }
);
mdast_struct!(
    /// A fenced or indented code block.
    Code {
        ["lang"] lang: Option<String>,
        ["meta"] meta: Option<String>,
        ["value"] value: String,
        ["position"] position: Position
    }
);
mdast_struct!(
    /// A raw HTML block or inline HTML run.
    Html { ["value"] value: String, ["position"] position: Position }
);
mdast_struct!(
    /// Literal text.
    Text { ["value"] value: String, ["position"] position: Position }
);
mdast_struct!(
    /// A `` `code` `` span.
    InlineCode { ["value"] value: String, ["position"] position: Position }
);
mdast_struct!(
    /// `*emphasis*`.
    Emphasis { ["children"] children: Vec<Mdast>, ["position"] position: Position }
);
mdast_struct!(
    /// `**strong**`.
    Strong { ["children"] children: Vec<Mdast>, ["position"] position: Position }
);
mdast_struct!(
    /// An inline link.
    Link {
        ["title"] title: Option<String>,
        ["url"] url: String,
        ["children"] children: Vec<Mdast>,
        ["position"] position: Position
    }
);
mdast_struct!(
    /// An image.
    Image {
        ["title"] title: Option<String>,
        ["url"] url: String,
        ["alt"] alt: String,
        ["position"] position: Position
    }
);
mdast_struct!(
    /// A hard line break.
    Break { ["position"] position: Position }
);
mdast_struct!(
    /// A reference link, resolved or not.
    LinkReference {
        ["children"] children: Vec<Mdast>,
        ["position"] position: Position,
        ["label"] label: String,
        ["identifier"] identifier: String,
        ["referenceType"] reference_type: String
    }
);
mdast_struct!(
    /// A reference image.
    ImageReference {
        ["alt"] alt: String,
        ["position"] position: Position,
        ["label"] label: String,
        ["identifier"] identifier: String,
        ["referenceType"] reference_type: String
    }
);
mdast_struct!(
    /// A link reference definition.
    Definition {
        ["identifier"] identifier: String,
        ["label"] label: String,
        ["title"] title: Option<String>,
        ["url"] url: String,
        ["position"] position: Position
    }
);
mdast_struct!(
    /// A GFM table; `align` holds one entry per column: `"left"`,
    /// `"right"`, `"center"` or null.
    Table {
        ["align"] align: Vec<Option<&'static str>>,
        ["children"] children: Vec<Mdast>,
        ["position"] position: Position
    }
);
mdast_struct!(
    /// One table row; `children` are table cells.
    TableRow { ["children"] children: Vec<Mdast>, ["position"] position: Position }
);
mdast_struct!(
    /// One table cell.
    TableCell { ["children"] children: Vec<Mdast>, ["position"] position: Position }
);
mdast_struct!(
    /// `~~strikethrough~~`.
    Delete { ["children"] children: Vec<Mdast>, ["position"] position: Position }
);
mdast_struct!(
    /// A `[^label]` footnote reference.
    FootnoteReference {
        ["identifier"] identifier: String,
        ["label"] label: String,
        ["position"] position: Position
    }
);
mdast_struct!(
    /// A `[^label]:` footnote definition.
    FootnoteDefinition {
        ["identifier"] identifier: String,
        ["label"] label: String,
        ["children"] children: Vec<Mdast>,
        ["position"] position: Position
    }
);
mdast_struct!(
    /// A YAML front matter block, without its fences.
    Yaml { ["value"] value: String, ["position"] position: Position }
);
mdast_struct!(
    /// A math span; `data` says how it renders to HTML.
    InlineMath {
        ["value"] value: String,
        ["data"] data: MathData,
        ["position"] position: Position
    }
);

/// A math span's HTML, in the shape remark's math extension writes it:
/// a `code` element with the math classes, holding the value as text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MathData {
    #[serde(rename = "hName")]
    pub h_name: &'static str,
    #[serde(rename = "hProperties")]
    pub h_properties: MathProperties,
    #[serde(rename = "hChildren")]
    pub h_children: Vec<MathText>,
}

/// The classes of a math span's element.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MathProperties {
    #[serde(rename = "className")]
    pub class_name: Vec<&'static str>,
}

/// The text inside a math span's element, without a position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MathText {
    #[serde(rename = "type")]
    pub type_: &'static str,
    #[serde(rename = "value")]
    pub value: String,
}
mdast_struct!(
    /// A node of a zMark extension that remark has no node for: the
    /// highlight mark, the wiki link and the description list parts.
    /// `data` names the HTML element (`hName`) and its attributes
    /// (`hProperties`), so mdast-to-HTML tools render what zMark does.
    Element {
        ["children"] children: Vec<Mdast>,
        ["data"] data: Value,
        ["position"] position: Position
    }
);
mdast_struct!(
    /// A `[[target|label]]` wiki link: the target as written, the label
    /// as a text child, and in `data` the link zMark renders.
    WikiLink {
        ["target"] target: String,
        ["children"] children: Vec<Mdast>,
        ["data"] data: Value,
        ["position"] position: Position
    }
);

/// A node of an extension the export has no mapping for, such as a host
/// or loadable extension's: its kind name as the `type`, its attributes
/// in declaration order, and its children.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unknown {
    #[serde(rename = "type")]
    pub type_: String,
    #[serde(rename = "attributes")]
    pub attributes: Value,
    #[serde(rename = "children")]
    pub children: Vec<Mdast>,
    #[serde(rename = "position")]
    pub position: Position,
}

/// One mdast node: any of the types the export produces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Mdast {
    /// The document root.
    Root(Root),
    /// A `>` block quote.
    BlockQuote(BlockQuote),
    /// A list.
    List(List),
    /// One list item.
    ListItem(ListItem),
    /// An ATX or setext heading.
    Heading(Heading),
    /// A `---`, `***` or `___` rule.
    ThematicBreak(ThematicBreak),
    /// A paragraph.
    Paragraph(Paragraph),
    /// A fenced or indented code block.
    Code(Code),
    /// A raw HTML block or inline HTML run.
    Html(Html),
    /// Literal text.
    Text(Text),
    /// A `` `code` `` span.
    InlineCode(InlineCode),
    /// `*emphasis*`.
    Emphasis(Emphasis),
    /// `**strong**`.
    Strong(Strong),
    /// An inline link.
    Link(Link),
    /// An image.
    Image(Image),
    /// A hard line break.
    Break(Break),
    /// A reference link.
    LinkReference(LinkReference),
    /// A reference image.
    ImageReference(ImageReference),
    /// A link reference definition.
    Definition(Definition),
    /// A GFM table.
    Table(Table),
    /// One table row.
    TableRow(TableRow),
    /// One table cell.
    TableCell(TableCell),
    /// `~~strikethrough~~`.
    Delete(Delete),
    /// A footnote reference.
    FootnoteReference(FootnoteReference),
    /// A footnote definition.
    FootnoteDefinition(FootnoteDefinition),
    /// YAML front matter.
    Yaml(Yaml),
    /// A math span.
    InlineMath(InlineMath),
    /// A zMark extension node with its HTML element in `data`.
    Element(Element),
    /// A wiki link.
    WikiLink(WikiLink),
    /// An extension node the export has no mapping for.
    Unknown(Unknown),
}

/// The `referenceType` value for a full reference: `[text][label]`.
pub(crate) const FULL: &str = "full";
/// The `referenceType` value for a collapsed reference: `[text][]`.
pub(crate) const COLLAPSED: &str = "collapsed";
/// The `referenceType` value for a shortcut reference: `[text]`.
pub(crate) const SHORTCUT: &str = "shortcut";
