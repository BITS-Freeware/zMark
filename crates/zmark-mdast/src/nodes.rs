//! The mdast node types, in the exact field order the reference
//! implementation serializes them, so the exported trees match its JSON
//! byte for byte.

use crate::json_writer::JsonWriter;
use crate::{Json, Point, Position};

/// One field of a node, as the export's own serializer and tree walks
/// see it: a shallow value, or the node's children, which they visit
/// from a work stack rather than by recursion.
pub(crate) enum Field<'a> {
    Value(&'a dyn FieldJson),
    Children(&'a [Mdast]),
}

/// A shallow field value, written as JSON: struct fields in their
/// declaration order, as `serde` would write them.
pub(crate) trait FieldJson {
    fn write_json(&self, out: &mut JsonWriter);
}

impl FieldJson for &'static str {
    fn write_json(&self, out: &mut JsonWriter) {
        out.string(self);
    }
}

impl FieldJson for String {
    fn write_json(&self, out: &mut JsonWriter) {
        out.string(self);
    }
}

impl FieldJson for bool {
    fn write_json(&self, out: &mut JsonWriter) {
        out.bool(*self);
    }
}

impl FieldJson for u8 {
    fn write_json(&self, out: &mut JsonWriter) {
        out.number(i64::from(*self));
    }
}

impl FieldJson for u64 {
    fn write_json(&self, out: &mut JsonWriter) {
        out.unsigned(*self);
    }
}

impl FieldJson for Json {
    fn write_json(&self, out: &mut JsonWriter) {
        out.value(self);
    }
}

impl<T: FieldJson> FieldJson for Option<T> {
    fn write_json(&self, out: &mut JsonWriter) {
        match self {
            Some(value) => value.write_json(out),
            None => out.null(),
        }
    }
}

impl<T: FieldJson> FieldJson for Vec<T> {
    fn write_json(&self, out: &mut JsonWriter) {
        out.begin_array();
        for item in self {
            out.element();
            item.write_json(out);
        }
        out.end_array();
    }
}

impl FieldJson for Point {
    fn write_json(&self, out: &mut JsonWriter) {
        out.begin_object();
        out.key("line");
        out.number(i64::from(self.line));
        out.key("column");
        out.number(i64::from(self.column));
        out.key("offset");
        out.number(i64::from(self.offset));
        out.end_object();
    }
}

impl FieldJson for Position {
    fn write_json(&self, out: &mut JsonWriter) {
        out.begin_object();
        out.key("start");
        self.start.write_json(out);
        out.key("end");
        self.end.write_json(out);
        out.end_object();
    }
}

impl FieldJson for MathData {
    fn write_json(&self, out: &mut JsonWriter) {
        out.begin_object();
        out.key("hName");
        out.string(self.h_name);
        out.key("hProperties");
        self.h_properties.write_json(out);
        out.key("hChildren");
        self.h_children.write_json(out);
        out.end_object();
    }
}

impl FieldJson for MathBlockData {
    fn write_json(&self, out: &mut JsonWriter) {
        out.begin_object();
        out.key("hName");
        out.string(self.h_name);
        out.key("hChildren");
        out.begin_array();
        for element in &self.h_children {
            out.element();
            out.begin_object();
            out.key("type");
            out.string(element.type_);
            out.key("tagName");
            out.string(element.tag_name);
            out.key("properties");
            element.properties.write_json(out);
            out.key("children");
            element.children.write_json(out);
            out.end_object();
        }
        out.end_array();
        out.end_object();
    }
}

impl FieldJson for MathProperties {
    fn write_json(&self, out: &mut JsonWriter) {
        out.begin_object();
        out.key("className");
        self.class_name.write_json(out);
        out.end_object();
    }
}

impl FieldJson for Vec<MathText> {
    fn write_json(&self, out: &mut JsonWriter) {
        out.begin_array();
        for text in self {
            out.element();
            out.begin_object();
            out.key("type");
            out.string(text.type_);
            out.key("value");
            out.string(&text.value);
            out.end_object();
        }
        out.end_array();
    }
}

/// How each field type of a node presents itself to [`Field`].
pub(crate) trait NodeField {
    /// The field for serialization, or `None` when it is left out.
    fn field(&self) -> Option<Field<'_>>;

    /// The node's children, when this field holds them.
    fn children_mut(&mut self) -> Option<&mut Vec<Mdast>> {
        None
    }
}

macro_rules! value_field {
    ($($ty:ty),* $(,)?) => {
        $(impl NodeField for $ty {
            fn field(&self) -> Option<Field<'_>> {
                Some(Field::Value(self))
            }
        })*
    };
}

value_field!(
    &'static str,
    String,
    bool,
    u8,
    Option<u64>,
    Option<bool>,
    Option<String>,
    Json,
    Position,
    MathData,
    MathBlockData,
    Vec<Option<&'static str>>,
);

/// `Option<Json>` is the heading's `data`, which is left out when unset.
impl NodeField for Option<Json> {
    fn field(&self) -> Option<Field<'_>> {
        self.as_ref()
            .map(|value| Field::Value(value as &dyn FieldJson))
    }
}

impl NodeField for Vec<Mdast> {
    fn field(&self) -> Option<Field<'_>> {
        Some(Field::Children(self))
    }

    fn children_mut(&mut self) -> Option<&mut Vec<Mdast>> {
        Some(self)
    }
}

/// The field list and children access of a node struct, in its
/// serialization order.
macro_rules! node_fields {
    ($name:ident { $([$serde:literal] $field:ident),* $(,)? }) => {
        impl $name {
            pub(crate) fn fields(&self) -> Vec<(&'static str, Field<'_>)> {
                let mut out = Vec::new();
                if let Some(field) = NodeField::field(&self.type_) {
                    out.push(("type", field));
                }
                $(if let Some(field) = NodeField::field(&self.$field) {
                    out.push(($serde, field));
                })*
                out
            }

            pub(crate) fn children_mut(&mut self) -> Option<&mut Vec<Mdast>> {
                $(if let Some(children) = NodeField::children_mut(&mut self.$field) {
                    return Some(children);
                })*
                None
            }
        }
    };
}

macro_rules! mdast_struct {
    (
        $(#[$doc:meta])*
        $name:ident {
            $($(#[$field_doc:meta])* [$serde:literal] $field:ident : $ty:ty),* $(,)?
        }
    ) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq)]
        #[cfg_attr(feature = "serde", derive(serde::Serialize))]
        #[non_exhaustive]
        pub struct $name {
            /// The mdast node type, serialized as `type`.
            #[cfg_attr(feature = "serde", serde(rename = "type"))]
            pub type_: &'static str,
            $(
                $(#[$field_doc])*
                #[doc = concat!("The mdast `", $serde, "` field.")]
                #[cfg_attr(feature = "serde", serde(rename = $serde))]
                pub $field: $ty,
            )*
        }

        node_fields!($name { $([$serde] $field),* });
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
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
pub struct Heading {
    /// The mdast node type, `heading`.
    #[cfg_attr(feature = "serde", serde(rename = "type"))]
    pub type_: &'static str,
    /// The heading level, 1 to 6.
    #[cfg_attr(feature = "serde", serde(rename = "depth"))]
    pub depth: u8,
    /// The heading's inline content.
    #[cfg_attr(feature = "serde", serde(rename = "children"))]
    pub children: Vec<Mdast>,
    /// The `hProperties` with the heading's `id`, when one was assigned.
    #[cfg_attr(
        feature = "serde",
        serde(rename = "data", skip_serializing_if = "Option::is_none")
    )]
    pub data: Option<Json>,
    /// Where the heading sits in the source.
    #[cfg_attr(feature = "serde", serde(rename = "position"))]
    pub position: Position,
}
node_fields!(Heading { ["depth"] depth, ["children"] children, ["data"] data, ["position"] position });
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

mdast_struct!(
    /// A display math block, without its fences; `data` says how it
    /// renders to HTML. zMark's fences take no text after them, so
    /// `meta` is always null.
    Math {
        ["meta"] meta: Option<String>,
        ["value"] value: String,
        ["data"] data: MathBlockData,
        ["position"] position: Position
    }
);

/// A math span's HTML, in the shape remark's math extension writes it:
/// a `code` element with the math classes, holding the value as text.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
pub struct MathData {
    /// The element's name, `code`.
    #[cfg_attr(feature = "serde", serde(rename = "hName"))]
    pub h_name: &'static str,
    /// The element's classes.
    #[cfg_attr(feature = "serde", serde(rename = "hProperties"))]
    pub h_properties: MathProperties,
    /// The element's text.
    #[cfg_attr(feature = "serde", serde(rename = "hChildren"))]
    pub h_children: Vec<MathText>,
}

/// A math block's HTML, in the shape remark's math extension writes it:
/// a `pre` element holding a `code` element with the math classes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
pub struct MathBlockData {
    /// The element's name, `pre`.
    #[cfg_attr(feature = "serde", serde(rename = "hName"))]
    pub h_name: &'static str,
    /// The `code` element inside it.
    #[cfg_attr(feature = "serde", serde(rename = "hChildren"))]
    pub h_children: Vec<MathElement>,
}

/// The `code` element inside a math block's `pre`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
pub struct MathElement {
    /// The hast node type, `element`.
    #[cfg_attr(feature = "serde", serde(rename = "type"))]
    pub type_: &'static str,
    /// The element's name, `code`.
    #[cfg_attr(feature = "serde", serde(rename = "tagName"))]
    pub tag_name: &'static str,
    /// The element's classes.
    #[cfg_attr(feature = "serde", serde(rename = "properties"))]
    pub properties: MathProperties,
    /// The element's text.
    #[cfg_attr(feature = "serde", serde(rename = "children"))]
    pub children: Vec<MathText>,
}

/// The classes of a math element.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
pub struct MathProperties {
    /// The class names, in order.
    #[cfg_attr(feature = "serde", serde(rename = "className"))]
    pub class_name: Vec<&'static str>,
}

/// The text inside a math element, without a position.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
pub struct MathText {
    /// The hast node type, `text`.
    #[cfg_attr(feature = "serde", serde(rename = "type"))]
    pub type_: &'static str,
    /// The math source.
    #[cfg_attr(feature = "serde", serde(rename = "value"))]
    pub value: String,
}
mdast_struct!(
    /// A node of a zMark extension that remark has no node for: the
    /// highlight mark, the wiki link and the description list parts.
    /// `data` names the HTML element (`hName`) and its attributes
    /// (`hProperties`), so mdast-to-HTML tools render what zMark does.
    Element {
        ["children"] children: Vec<Mdast>,
        ["data"] data: Json,
        ["position"] position: Position
    }
);
mdast_struct!(
    /// A `[[target|label]]` wiki link: the target as written, the label
    /// as a text child, and in `data` the link zMark renders.
    WikiLink {
        ["target"] target: String,
        ["children"] children: Vec<Mdast>,
        ["data"] data: Json,
        ["position"] position: Position
    }
);

/// A node of an extension the export has no mapping for, such as a host
/// or loadable extension's: its kind name as the `type`, its attributes
/// in declaration order, and its children.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
pub struct Unknown {
    /// The extension's kind name.
    #[cfg_attr(feature = "serde", serde(rename = "type"))]
    pub type_: String,
    /// The node's attributes, as an object from each attribute's name
    /// to its value.
    #[cfg_attr(feature = "serde", serde(rename = "attributes"))]
    pub attributes: Json,
    /// The node's children.
    #[cfg_attr(feature = "serde", serde(rename = "children"))]
    pub children: Vec<Mdast>,
    /// Where the node sits in the source.
    #[cfg_attr(feature = "serde", serde(rename = "position"))]
    pub position: Position,
}
node_fields!(Unknown { ["attributes"] attributes, ["children"] children, ["position"] position });

/// A placeholder the export puts where a subtree is still to be built;
/// none is left in a finished tree. It lets the export build one level
/// at a time from a work list instead of recursing.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Deferred(pub(crate) usize);

/// One mdast node: any of the types the export produces.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(untagged))]
#[non_exhaustive]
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
    /// A display math block.
    Math(Math),
    /// A zMark extension node with its HTML element in `data`.
    Element(Element),
    /// A wiki link.
    WikiLink(WikiLink),
    /// An extension node the export has no mapping for.
    Unknown(Unknown),
    /// A subtree still to be built; never in a finished tree.
    #[doc(hidden)]
    Deferred(Deferred),
}

impl Mdast {
    /// The node's fields in serialization order.
    pub(crate) fn fields(&self) -> Vec<(&'static str, Field<'_>)> {
        match self {
            Mdast::Root(node) => node.fields(),
            Mdast::BlockQuote(node) => node.fields(),
            Mdast::List(node) => node.fields(),
            Mdast::ListItem(node) => node.fields(),
            Mdast::Heading(node) => node.fields(),
            Mdast::ThematicBreak(node) => node.fields(),
            Mdast::Paragraph(node) => node.fields(),
            Mdast::Code(node) => node.fields(),
            Mdast::Html(node) => node.fields(),
            Mdast::Text(node) => node.fields(),
            Mdast::InlineCode(node) => node.fields(),
            Mdast::Emphasis(node) => node.fields(),
            Mdast::Strong(node) => node.fields(),
            Mdast::Link(node) => node.fields(),
            Mdast::Image(node) => node.fields(),
            Mdast::Break(node) => node.fields(),
            Mdast::LinkReference(node) => node.fields(),
            Mdast::ImageReference(node) => node.fields(),
            Mdast::Definition(node) => node.fields(),
            Mdast::Table(node) => node.fields(),
            Mdast::TableRow(node) => node.fields(),
            Mdast::TableCell(node) => node.fields(),
            Mdast::Delete(node) => node.fields(),
            Mdast::FootnoteReference(node) => node.fields(),
            Mdast::FootnoteDefinition(node) => node.fields(),
            Mdast::Yaml(node) => node.fields(),
            Mdast::InlineMath(node) => node.fields(),
            Mdast::Math(node) => node.fields(),
            Mdast::Element(node) => node.fields(),
            Mdast::WikiLink(node) => node.fields(),
            Mdast::Unknown(node) => node.fields(),
            Mdast::Deferred(_) => Vec::new(),
        }
    }

    /// The node's children, for the kinds that have them.
    pub(crate) fn children_mut(&mut self) -> Option<&mut Vec<Mdast>> {
        match self {
            Mdast::Root(node) => node.children_mut(),
            Mdast::BlockQuote(node) => node.children_mut(),
            Mdast::List(node) => node.children_mut(),
            Mdast::ListItem(node) => node.children_mut(),
            Mdast::Heading(node) => node.children_mut(),
            Mdast::ThematicBreak(node) => node.children_mut(),
            Mdast::Paragraph(node) => node.children_mut(),
            Mdast::Code(node) => node.children_mut(),
            Mdast::Html(node) => node.children_mut(),
            Mdast::Text(node) => node.children_mut(),
            Mdast::InlineCode(node) => node.children_mut(),
            Mdast::Emphasis(node) => node.children_mut(),
            Mdast::Strong(node) => node.children_mut(),
            Mdast::Link(node) => node.children_mut(),
            Mdast::Image(node) => node.children_mut(),
            Mdast::Break(node) => node.children_mut(),
            Mdast::LinkReference(node) => node.children_mut(),
            Mdast::ImageReference(node) => node.children_mut(),
            Mdast::Definition(node) => node.children_mut(),
            Mdast::Table(node) => node.children_mut(),
            Mdast::TableRow(node) => node.children_mut(),
            Mdast::TableCell(node) => node.children_mut(),
            Mdast::Delete(node) => node.children_mut(),
            Mdast::FootnoteReference(node) => node.children_mut(),
            Mdast::FootnoteDefinition(node) => node.children_mut(),
            Mdast::Yaml(node) => node.children_mut(),
            Mdast::InlineMath(node) => node.children_mut(),
            Mdast::Math(node) => node.children_mut(),
            Mdast::Element(node) => node.children_mut(),
            Mdast::WikiLink(node) => node.children_mut(),
            Mdast::Unknown(node) => node.children_mut(),
            Mdast::Deferred(_) => None,
        }
    }
}

/// Dropping a tree takes its descendants apart from a work list, so a
/// tree nested as deep as its input allows drops without recursing.
impl Drop for Mdast {
    fn drop(&mut self) {
        let Some(children) = self.children_mut() else {
            return;
        };
        let mut pending = std::mem::take(children);
        while let Some(mut node) = pending.pop() {
            if let Some(children) = node.children_mut() {
                pending.append(children);
            }
        }
    }
}

/// The `referenceType` value for a full reference: `[text][label]`.
pub(crate) const FULL: &str = "full";
/// The `referenceType` value for a collapsed reference: `[text][]`.
pub(crate) const COLLAPSED: &str = "collapsed";
/// The `referenceType` value for a shortcut reference: `[text]`.
pub(crate) const SHORTCUT: &str = "shortcut";
