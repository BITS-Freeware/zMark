//! The extension API.
//!
//! An extension adds parsing or rendering behavior through hooks that
//! the parser and renderer call at fixed points. The built-in
//! extensions in the `zmark-ext` crate use exactly this public API,
//! and the loadable extension format (see `docs/extensions/format.md`)
//! compiles down to it, so the surface stays honest and small.
//!
//! With no extensions registered, every hook site sees an empty
//! registry and behaves exactly like plain CommonMark; nothing here
//! can change how the specification's examples parse.
//!
//! Hooks are pure: no I/O, no clock, no randomness, no global state.
//! The same source and options always produce the same tree, which is
//! what makes a declarative definition and a sandboxed WebAssembly
//! extension interchangeable.

use std::borrow::Cow;
use std::sync::Arc;

use crate::arena::{Arena, NodeId};

/// A node kind's or an attribute's name.
///
/// Names come from a small vocabulary that every node of a kind
/// repeats, so a name is shared rather than owned: copying a node, as
/// an incremental update does for every unchanged block, copies a
/// reference to its names instead of the text (decision 0068). A name
/// an extension knows at compile time is made with
/// [`Name::from_static`] and costs no allocation at all; any other
/// string converts with `into()`. A name reads as a `&str` and
/// compares, orders and hashes as its text, whichever way it was made.
#[derive(Clone)]
pub struct Name(Repr);

#[derive(Clone)]
enum Repr {
    Static(&'static str),
    Shared(Arc<str>),
}

impl Name {
    /// A name for a string that lives for the whole program, such as
    /// a kind constant: nothing is allocated, now or when the name is
    /// copied.
    #[must_use]
    pub const fn from_static(name: &'static str) -> Self {
        Name(Repr::Static(name))
    }

    /// The name as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match &self.0 {
            Repr::Static(name) => name,
            Repr::Shared(name) => name,
        }
    }
}

impl std::ops::Deref for Name {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for Name {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl std::borrow::Borrow<str> for Name {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self.as_str(), f)
    }
}

impl std::fmt::Display for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl PartialEq for Name {
    fn eq(&self, other: &Name) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for Name {}

impl std::hash::Hash for Name {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl PartialOrd for Name {
    fn partial_cmp(&self, other: &Name) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Name {
    fn cmp(&self, other: &Name) -> std::cmp::Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl From<&str> for Name {
    fn from(name: &str) -> Self {
        Name(Repr::Shared(Arc::from(name)))
    }
}

impl From<String> for Name {
    fn from(name: String) -> Self {
        Name(Repr::Shared(Arc::from(name)))
    }
}

impl From<&String> for Name {
    fn from(name: &String) -> Self {
        Name::from(name.as_str())
    }
}

impl From<&Name> for Name {
    fn from(name: &Name) -> Self {
        name.clone()
    }
}

impl From<Name> for String {
    fn from(name: Name) -> Self {
        name.as_str().to_owned()
    }
}

impl PartialEq<str> for Name {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for Name {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<String> for Name {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other.as_str()
    }
}

impl PartialEq<Name> for str {
    fn eq(&self, other: &Name) -> bool {
        self == other.as_str()
    }
}

impl PartialEq<Name> for &str {
    fn eq(&self, other: &Name) -> bool {
        *self == other.as_str()
    }
}

impl PartialEq<Name> for String {
    fn eq(&self, other: &Name) -> bool {
        self.as_str() == other.as_str()
    }
}

/// A value of an extension node's attribute.
#[derive(Debug, Clone, PartialEq)]
pub enum AttrValue {
    /// A string value (URLs, identifiers, raw text).
    Str(String),
    /// An integer value (levels, counts, flags as numbers).
    Int(i64),
    /// A boolean value.
    Bool(bool),
}

/// An extension node: the kind name, its attributes, and children.
///
/// Kinds are data rather than Rust variants so that any binding — and
/// the declarative tier of the loadable format — can construct and
/// inspect them uniformly. An extension declares the kinds it adds
/// when it is registered.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtNode {
    /// The kind name, as the extension declared it.
    pub kind: Name,
    /// The attributes in declaration order.
    pub attrs: Vec<(Name, AttrValue)>,
}

/// The declaration of one node kind an extension adds.
#[derive(Debug, Clone, PartialEq)]
pub struct KindDecl {
    /// The kind name, unique among the registered extensions.
    pub kind: String,
    /// Whether nodes of this kind have children.
    pub container: bool,
    /// Whether nodes of this kind hold inline text: a text child is
    /// parsed as inline content like a paragraph's, and the kind's
    /// children render as inline content.
    pub inline_text: bool,
    /// The attribute names the kind accepts, in order.
    pub attrs: Vec<String>,
}

/// What a line does to an open extension block, as
/// [`Extension::try_continue`] reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ContinueOutcome {
    /// The block continues; the hook consumed its prefix through the
    /// context's cursor.
    Continue,
    /// The block closes and the line is consumed whole — a closing
    /// fence. Nothing on the line becomes content, and the line does
    /// not start other blocks.
    CloseAndConsume,
    /// The block closes and the line is left free to start other
    /// blocks.
    Close,
}

/// The rendered HTML of one of an extension node's children, together
/// with the child's own node when that child is itself an extension
/// node, so a hook that arranges its children (as a table groups its
/// rows into `thead` and `tbody`) can read the structure it is
/// arranging. Children that are plain inline nodes carry no node.
#[non_exhaustive]
pub struct RenderedChild<'a> {
    /// The child's node, when the child is an extension node.
    pub node: Option<&'a ExtNode>,
    /// The child's core kind name, when the child is a core node
    /// (see [`crate::node::Node::kind_name`]). Extension children
    /// carry `None` here and their kind in `node` instead, so a hook
    /// can tell what kind of block each child is without matching on
    /// rendered HTML.
    pub core_kind: Option<&'static str>,
    /// The child's rendered HTML.
    pub html: String,
}

/// One of an extension's nodes, handed to its streaming hooks
/// [`Extension::render_open`] and [`Extension::render_close`] (decision
/// 0076). The arena gives the hooks what they need to place the node:
/// its parent, its siblings and its children, through
/// [`Arena::parent`] and [`Arena::children`].
///
/// An inline node that one-call HTML renders straight from the inline
/// scan (see [`Extension::inline_from_scan`]) has no place in a tree:
/// its [`arena`](Self::arena) holds a stand-in for it alone, with no
/// parent and no children, so [`index`](Self::index),
/// [`previous`](Self::previous) and [`last_child`](Self::last_child)
/// are `None` (decision 0092).
#[derive(Debug, Clone, Copy)]
pub struct StreamNode<'a> {
    arena: &'a Arena<'a>,
    id: NodeId,
    node: &'a ExtNode,
    /// The node's position among its siblings, when the renderer knows
    /// it: for a child of a streamed node.
    index: Option<usize>,
}

impl<'a> StreamNode<'a> {
    pub(crate) fn new(
        arena: &'a Arena<'a>,
        id: NodeId,
        node: &'a ExtNode,
        index: Option<usize>,
    ) -> Self {
        StreamNode {
            arena,
            id,
            node,
            index,
        }
    }

    /// The node itself.
    #[must_use]
    pub fn node(&self) -> &'a ExtNode {
        self.node
    }

    /// The node's id in the arena.
    #[must_use]
    pub fn id(&self) -> NodeId {
        self.id
    }

    /// The document's arena, to read the node's surroundings.
    #[must_use]
    pub fn arena(&self) -> &'a Arena<'a> {
        self.arena
    }

    /// The node's position among its parent's children. Constant time
    /// for a child of a streamed node, as a table's rows and cells are;
    /// elsewhere a search of the parent's children.
    #[must_use]
    pub fn index(&self) -> Option<usize> {
        self.index.or_else(|| {
            let siblings = self.arena.children(self.arena.parent(self.id)?);
            siblings.iter().position(|&id| id == self.id)
        })
    }

    /// The sibling just before the node in its parent, if any, found
    /// as [`index`](Self::index) finds the node's position.
    #[must_use]
    pub fn previous(&self) -> Option<NodeId> {
        let before = self.index()?.checked_sub(1)?;
        let parent = self.arena.parent(self.id)?;
        self.arena.children(parent).get(before).copied()
    }

    /// The node's last child, if any.
    #[must_use]
    pub fn last_child(&self) -> Option<NodeId> {
        self.arena.children(self.id).last().copied()
    }
}

/// One link [`Extension::text_links`] finds in a run of text: the
/// bytes of the run it covers, which become the link's text, and where
/// it points.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TextLink {
    /// The run's bytes the link covers, on character boundaries.
    pub range: std::ops::Range<usize>,
    /// The link's destination, as the tree's link node would hold it.
    pub url: String,
}

impl TextLink {
    /// A link over `range` of the run, to `url`.
    #[must_use]
    pub fn new(range: std::ops::Range<usize>, url: String) -> Self {
        TextLink { range, url }
    }
}

/// A core node an extension claimed during parsing, handed to
/// [`Extension::render_override`](crate::extension::Extension::render_override()).
///
/// Claiming happens through [`crate::arena::Arena::set_extension`] (with attributes
/// set alongside through [`crate::arena::Arena::set_attr`]); the node then renders
/// through the claiming extension instead of its built-in renderer,
/// which is how task list items turn a list item into a checkbox.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct CoreNode<'a> {
    /// The node kind's name: `"item"`, `"heading"`, `"paragraph"` and
    /// so on, matching the crate's node names.
    pub kind: &'a str,
    /// The attributes the parse phase set on the node, in set order.
    pub attrs: &'a [(Name, AttrValue)],
    /// The node's span in [`source`](Self::source): the bytes it was
    /// parsed from, markers included (a heading's `#` run, a quote's
    /// `>`). An extension may give its nodes any span, so read the
    /// text with [`source_text`](Self::source_text), which checks it.
    pub span: crate::span::Span,
    /// The whole source the document was parsed from (decision 0081).
    pub source: &'a str,
}

impl<'a> CoreNode<'a> {
    /// The source text the node was parsed from, or `None` when its
    /// span does not fall on character boundaries inside the source,
    /// which only a span an extension set can do.
    #[must_use]
    pub fn source_text(&self) -> Option<&'a str> {
        self.source.get(self.span.start..self.span.end)
    }
}

/// The children of a claimed core node, handed to
/// [`Extension::render_override`](crate::extension::Extension::render_override()).
///
/// The hook writes to the output it is given and pulls the node's
/// children in, in order, with [`render_next`](Self::render_next),
/// which renders each child the way the built-in renderer would,
/// including its conditional newlines, against the output as it
/// stands. Children the hook never pulls produce no output.
///
/// Whether the children pull through as blocks or as inline content
/// is decided by the renderer when it dispatches the claimed node: a
/// kind whose built-in rendering holds inline content — a heading —
/// pulls its claimed children through inline.
pub struct OverrideChildren<'c, 'doc> {
    pub(crate) renderer: &'c mut crate::basic_html::Renderer<'doc>,
    pub(crate) children: &'c [crate::arena::NodeId],
    pub(crate) next: usize,
}

impl OverrideChildren<'_, '_> {
    /// How many children have not been rendered yet.
    #[must_use]
    pub fn remaining(&self) -> usize {
        self.children.len() - self.next
    }

    /// The kind of every child, rendered or not, in order: a core kind
    /// name as [`crate::node::Node::kind_name`] spells it, or an
    /// extension node's kind. A hook reads it to decide on the shape of
    /// its content (a paragraph that is a single text, say) before it
    /// writes anything.
    #[must_use]
    pub fn kinds(&self) -> Vec<&str> {
        let arena = self.renderer.arena;
        self.children
            .iter()
            .map(|&child| match arena.kind(child) {
                crate::node::Node::Extension(ext) => ext.kind.as_str(),
                core => core.kind_name(),
            })
            .collect()
    }

    /// Renders the next child into `out` with the built-in renderer's
    /// conventions. Returns false when no child remains.
    pub fn render_next(&mut self, out: &mut String) -> bool {
        let Some(&child) = self.children.get(self.next) else {
            return false;
        };
        self.next += 1;
        self.renderer.write_kept_child(child, out);
        true
    }
}

/// The context a block-start look hook sees: the line from the
/// current content position, whether it is indented past four
/// columns, and the deepest container that still matches the line,
/// with the arena so the hook can inspect that container's children
/// the way its `try_start` would.
#[non_exhaustive]
pub struct LookCtx<'a, 'doc> {
    /// The line's bytes from the content position — after the
    /// container prefixes that matched.
    pub line: &'a [u8],
    /// Whether the line is indented four or more columns past the
    /// matched prefixes.
    pub indented: bool,
    /// The column `line` starts at: the position the matched container
    /// prefixes left, where the line's leading spaces were skipped.
    pub column: usize,
    /// The parse arena, for inspecting `container` and its children.
    pub arena: &'a Arena<'doc>,
    /// The deepest container that still matches the line: the parent
    /// of the first block that failed to continue.
    pub container: NodeId,
}

/// How an incremental update (the `zmark-incremental` crate) may treat
/// a document parsed with this extension, as
/// [`Extension::incremental`] declares it.
///
/// An update reuses the unchanged top-level blocks of the previous
/// document and reparses only an edit window between them, so it is
/// exact only for extensions whose effect on a block depends on that
/// block alone. The declaration is a promise the update relies on; a
/// wrong one makes updates disagree with a full parse. When in doubt,
/// keep the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Incremental {
    /// Every update takes a full parse. The default, and the only safe
    /// answer for an extension whose hooks keep state from one block to
    /// the next or whose post-processing moves or removes nodes.
    #[default]
    FullParse,
    /// The parse hooks keep no state from one top-level block to the
    /// next, and [`Extension::post_process`] does nothing.
    BlockLocal,
    /// As [`BlockLocal`](Incremental::BlockLocal), and
    /// [`Extension::post_process`] rewrites each top-level block from
    /// that block alone, so the update runs it over the reparsed window
    /// only.
    BlockLocalPass,
    /// As [`BlockLocal`](Incremental::BlockLocal), and
    /// [`Extension::post_process`] reads the whole tree, overwrites
    /// every attribute and claim it writes, and records no problems, so
    /// running it again over the assembled document gives the result
    /// of a full parse (heading identifiers, say, whose slugs depend on
    /// the headings before them). An update with a
    /// [`BlockLocalPass`](Incremental::BlockLocalPass) extension
    /// registered after such an extension takes a full parse, because
    /// that pass would see a different tree than in a full parse.
    WholeTreePass,
    /// As [`WholeTreePass`](Incremental::WholeTreePass), and the pass
    /// may also replace the children of its own nodes and record
    /// problems, provided every run first resets everything an earlier
    /// run wrote and [`Extension::owns_problem`] claims exactly the
    /// problems it records (footnotes, say, whose numbering is
    /// document-wide and whose broken references get their text back).
    /// The update drops the previous document's claimed problems and
    /// runs the pass again over the assembled document. An update with
    /// a [`WholeTreePass`](Incremental::WholeTreePass) extension
    /// registered before such an extension takes a full parse, because
    /// that pass would read what the previous run wrote.
    DocumentPass,
}

/// A typed extension option value: the type of an option is the
/// variant of its default.
#[derive(Debug, Clone, PartialEq)]
pub enum OptionValue {
    /// A string value.
    String(String),
    /// A boolean value.
    Bool(bool),
    /// A number value.
    Number(f64),
}

impl OptionValue {
    /// The type's name as the extension format spells it: `string`,
    /// `bool` or `number`.
    #[must_use]
    pub fn type_name(&self) -> &'static str {
        match self {
            OptionValue::String(_) => "string",
            OptionValue::Bool(_) => "bool",
            OptionValue::Number(_) => "number",
        }
    }

    /// Whether `other` has the same type as this value.
    #[must_use]
    pub fn same_type(&self, other: &OptionValue) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

/// One option an extension declares: its name and default value. A
/// value set on [`Options`] must have the default's type.
#[derive(Debug, Clone, PartialEq)]
pub struct OptionDecl {
    /// The option's name.
    pub name: String,
    /// The default, used when the host sets no value.
    pub default: OptionValue,
}

/// Why [`Options::set_extension_option`] refused a value.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum OptionError {
    /// No registered extension has this name.
    UnknownExtension {
        /// The extension name given.
        extension: String,
    },
    /// The extension declares no option with this name.
    UnknownOption {
        /// The extension.
        extension: String,
        /// The option name given.
        name: String,
        /// The options the extension declares, in declaration order.
        valid: Vec<String>,
    },
    /// The value's type is not the declared type.
    WrongType {
        /// The extension.
        extension: String,
        /// The option.
        name: String,
        /// The declared type.
        expected: &'static str,
        /// The type given.
        found: &'static str,
    },
}

impl std::fmt::Display for OptionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OptionError::UnknownExtension { extension } => write!(
                f,
                "no extension named `{extension}` is registered; register it before setting its options"
            ),
            OptionError::UnknownOption {
                extension,
                name,
                valid,
            } => {
                if valid.is_empty() {
                    write!(
                        f,
                        "extension `{extension}` declares no options; `{name}` is not one"
                    )
                } else {
                    write!(
                        f,
                        "extension `{extension}` has no option `{name}`; valid options: {}",
                        valid.join(", ")
                    )
                }
            }
            OptionError::WrongType {
                extension,
                name,
                expected,
                found,
            } => write!(
                f,
                "option `{name}` of extension `{extension}` is a {expected}, not a {found}"
            ),
        }
    }
}

impl std::error::Error for OptionError {}

/// The character that opens and closes a slot in a render hook's
/// output (decision 0081). The parser turns every U+0000 in a source
/// into U+FFFD, so no document can write one: only a hook can.
pub const SLOT_MARK: char = '\0';

/// The longest slot key, in bytes.
pub const MAX_SLOT_KEY: usize = 128;

/// Whether `key` can name a slot: 1 to [`MAX_SLOT_KEY`] bytes of ASCII
/// letters, digits, `-`, `_`, `.`, `:` and `/`.
#[must_use]
pub fn is_slot_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_SLOT_KEY
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.:/".contains(&byte))
}

/// The slot a render hook writes where HTML it can only know after
/// the render belongs: [`SLOT_MARK`], the key, [`SLOT_MARK`]. Once
/// the last node and every document suffix have rendered, the
/// renderer offers each slot left in the output to the extensions
/// that [fill slots](Extension::fills_slots) and puts their HTML in
/// its place. `None` when `key` is not a valid slot key
/// ([`is_slot_key`]).
#[must_use]
pub fn slot(key: &str) -> Option<String> {
    is_slot_key(key).then(|| format!("{SLOT_MARK}{key}{SLOT_MARK}"))
}

/// An extension: hooks for block starts and continuation, inline
/// triggers, post-processing passes, and renderers for its node kinds.
///
/// Every hook has a default implementation, so an extension enables
/// only what it needs. Extensions run in registration order.
///
/// The hooks that declare rather than act ([`kinds`](Self::kinds),
/// [`inline_triggers`](Self::inline_triggers),
/// [`inline_trigger_follow`](Self::inline_trigger_follow),
/// [`inline_skip_bytes`](Self::inline_skip_bytes),
/// [`block_start_bytes`](Self::block_start_bytes),
/// [`text_marks`](Self::text_marks),
/// [`stream_kinds`](Self::stream_kinds),
/// [`render_kinds`](Self::render_kinds),
/// [`filters_html`](Self::filters_html) and
/// [`option_decls`](Self::option_decls)) are read the first time a
/// set of [`Options`] parses or renders and kept with them; later
/// parses and renders with those options, or a clone of them, do not
/// ask again (decision 0084). Registering an extension or setting an
/// option value reads them afresh.
pub trait Extension: Send + Sync {
    /// The extension's name, unique among the registered extensions.
    fn name(&self) -> &str;

    /// Internal identity hook for built-in extensions. Not part of the
    /// stable API.
    #[cfg(feature = "_incremental-seam")]
    #[doc(hidden)]
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        None
    }

    /// The front matter delimiter this extension claims, if any. When
    /// an extension declares one, the core checks the document's very
    /// beginning before any line is processed: a matching prologue
    /// becomes a `front_matter` node holding the raw text, and the
    /// rest of the document parses as if the prologue were not there.
    /// The first registered extension whose delimiter matches wins.
    fn front_matter_delimiter(&self) -> Option<&str> {
        None
    }

    /// The node kinds this extension adds, declared up front.
    fn kinds(&self) -> Vec<KindDecl> {
        Vec::new()
    }

    /// The bytes at which the inline parser hands control to this
    /// extension's [`inline_trigger`](Extension::inline_trigger) hook.
    /// Built-in trigger bytes (`\`, `` ` ``, `&`, `<`, `*`, `_`, `[`,
    /// `!`, `]`, line breaks) never reach the hook. Only ASCII bytes
    /// trigger: a byte of a multi-byte UTF-8 character is not a
    /// character of its own, so the parser ignores a non-ASCII byte
    /// here (and in [`inline_skip_bytes`](Extension::inline_skip_bytes)).
    fn inline_triggers(&self) -> &[u8] {
        &[]
    }

    /// The bytes that must come right after the trigger `byte` for
    /// [`inline_trigger`](Extension::inline_trigger) to act on it, for
    /// a trigger that always starts the same way: `ww.` after the `w`
    /// of a `www.` autolink, say. Where the text does not go on with
    /// these bytes the parser does not call the hook, and the byte is
    /// literal text, exactly as if the hook had run and left the cursor
    /// in place. The parser then reads past such a byte without ending
    /// the text run it is in, so an extension whose trigger is a common
    /// letter or mark costs a document nothing where it cannot match.
    /// The default, no bytes, calls the hook at every occurrence.
    fn inline_trigger_follow(&self, byte: u8) -> &[u8] {
        let _ = byte;
        &[]
    }

    /// The bytes the emphasis flanking rules step over when they look
    /// at the characters around a delimiter run, as the reference
    /// steps over the special characters of an emphasis-like
    /// extension: strikethrough's `~`, whose runs pair as emphasis
    /// does. The default is none, so a trigger byte is an ordinary
    /// character to the flanking rules, as it is with no extension
    /// loaded, whether its hook takes it or declines (decision 0083).
    fn inline_skip_bytes(&self) -> &[u8] {
        &[]
    }

    /// Runs when the inline parser reaches one of this extension's
    /// trigger bytes. The hook may scan a delimiter run — which the
    /// emphasis machinery then pairs with a matching run — or emit
    /// nodes directly. The cursor must end past the bytes the hook
    /// consumed; a hook that leaves it at the trigger byte took
    /// nothing. The byte then goes to the next extension that triggers
    /// on it, in registration order, and is literal text when none
    /// takes it.
    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        let _ = ctx;
    }

    /// Runs when a `[`…`]` group matched no link: neither an inline
    /// `(` destination, nor a reference definition, nor an opener
    /// match. The hook may claim the whole group as one inline node of
    /// its own with [`claim`](InlineBracketCtx::claim). Check
    /// [`content_starts_with`](InlineBracketCtx::content_starts_with)
    /// before reading
    /// [`content`](InlineBracketCtx::content) — content exists only
    /// when the group is plain text and inline HTML, and building it
    /// per close bracket would make bracket-heavy input quadratic.
    /// An unclaimed group stays literal text, exactly as without the
    /// hook.
    fn inline_bracket(&self, ctx: &mut InlineBracketCtx<'_, '_, '_, '_>) {
        let _ = ctx;
    }

    /// An instance of this extension for one parse, for an extension
    /// whose parse hooks keep state of their own: a sandboxed
    /// component's memory, say. `None`, the default, has every parse
    /// call the registered extension itself, which is right when the
    /// parse hooks keep no state outside their blocks and the tree.
    ///
    /// One [`Options`] may parse on several threads at once, and a
    /// render hook may parse another document while its own renders,
    /// so state kept in the registered extension would be shared by
    /// documents that have nothing to do with each other (decision
    /// 0093). The instance belongs to its parse alone: every parse hook
    /// of that parse, from [`begin_parse`](Self::begin_parse) on, is
    /// called on it, by one thread at a time, and it is dropped when
    /// the parse is done.
    ///
    /// The instance must declare what the registered extension declares
    /// (its name, kinds, triggers, options, and so on): the
    /// declarations are read once, from the registered one.
    fn parse_instance(&self) -> Option<Arc<dyn Extension>> {
        None
    }

    /// An instance of this extension for one render, for an extension
    /// whose render hooks keep state of their own (a counter, output
    /// collected for the end of the document) or read its options.
    /// `None`, the default, has every render call the registered
    /// extension itself. The instance is to one render what a
    /// [`parse_instance`](Self::parse_instance) is to one parse: every
    /// render hook, from [`begin_render`](Self::begin_render) to the
    /// last [`fill_slot`](Self::fill_slot), is called on it (decision
    /// 0093).
    ///
    /// `values` holds the options as
    /// [`begin_parse_with`](Self::begin_parse_with) gets them, from the
    /// [`Options`] the render was given; it is empty for an extension
    /// that declares none.
    fn render_instance(&self, values: &[(String, OptionValue)]) -> Option<Arc<dyn Extension>> {
        let _ = values;
        None
    }

    /// Like [`render_instance`](Self::render_instance), with the active
    /// render [`Options`] (raw HTML policy, nesting limit, and HTML
    /// filters) so a render hook that renders inline sub-documents can
    /// apply the render's policy. Not part of the stable API.
    #[doc(hidden)]
    fn render_instance_with_options(
        &self,
        values: &[(String, OptionValue)],
        options: &Options,
    ) -> Option<Arc<dyn Extension>> {
        let _ = options;
        self.render_instance(values)
    }

    /// Identifies one of `zmark-core`'s canonical GFM built-in
    /// extensions without global state (decision 0099). The returned
    /// token binds its identity to the concrete `self` address of a
    /// private non-ZST canonical extension, so an external wrapper
    /// delegating this method cannot spoof the registered extension.
    #[cfg(feature = "native-gfm")]
    #[doc(hidden)]
    fn native_gfm_token(&self) -> Option<crate::native_gfm::NativeGfmToken<'_>> {
        None
    }

    /// Runs when a parse of a document with this extension registered
    /// begins, before the first line is processed, once per parse in
    /// registration order. Per-parse state belongs in a
    /// [`parse_instance`](Self::parse_instance), which this is then
    /// called on; on the registered extension, which parses may share,
    /// it can only note that a parse began.
    fn begin_parse(&self) {}

    /// The options this extension declares, in declaration order. A
    /// host sets their values with [`Options::set_extension_option`];
    /// each parse hands the values to
    /// [`begin_parse_with`](Extension::begin_parse_with). None by
    /// default.
    fn option_decls(&self) -> Vec<OptionDecl> {
        Vec::new()
    }

    /// [`begin_parse`](Extension::begin_parse) for an extension that
    /// declares options: `values` holds every declared option, in
    /// declaration order, with the value the host set or the default.
    /// Called instead of `begin_parse` when
    /// [`option_decls`](Extension::option_decls) is not empty; the
    /// default ignores the values and calls `begin_parse`.
    fn begin_parse_with(&self, values: &[(String, OptionValue)]) {
        let _ = values;
        self.begin_parse();
    }

    /// How an incremental update may treat documents parsed with this
    /// extension; see [`Incremental`]. The default,
    /// [`Incremental::FullParse`], is always correct.
    fn incremental(&self) -> Incremental {
        Incremental::FullParse
    }

    /// Whether this extension's blocks may take a closed paragraph
    /// before them, across blank lines, into themselves, the way a
    /// description list item takes the paragraph before its marker as
    /// its term. An incremental update then reparses that paragraph
    /// along with the edited block. Default false.
    fn takes_preceding_paragraph(&self) -> bool {
        false
    }

    /// The extension's latched error, if one has occurred: a hook that
    /// cannot continue — a sandboxed component out of fuel, say —
    /// records it here; the parse then continues with this extension
    /// declining every later decision, and the host reads the error
    /// back after the parse. Reading takes the error: the next call
    /// returns `None` until a new one is latched. An extension that
    /// answers with instances
    /// ([`parse_instance`](Self::parse_instance) and
    /// [`render_instance`](Self::render_instance)) keeps the first
    /// error of the instances made from it here, and a failed instance
    /// stops only its own parse or render.
    fn take_error(&self) -> Option<String> {
        None
    }

    /// Whether this extension's blocks hold other blocks: while one of
    /// them is open, the parser opens paragraphs, lists, quotes, code
    /// and other blocks inside it, the way it opens blocks inside a
    /// block quote or list item. Extension blocks without this are
    /// line accumulators: their lines are kept in the hook's state and
    /// [`close`](Extension::close) builds the children.
    fn contains_blocks(&self) -> bool {
        false
    }

    /// A pure look at a line, answering whether this extension would
    /// start a block on it. The parser consults it when a lazy
    /// paragraph continuation is considered: the line only lazily
    /// continues the paragraph when no built-in block start matches it
    /// and no extension would claim it — the same rule the reference
    /// implementation applies, where the lazy branch fires only when
    /// the block-start phase opened nothing. The hook sees the line
    /// from the current content position and the deepest container
    /// that still matches the line, with the arena to inspect it, so
    /// it can answer the way its [`try_start`](Extension::try_start)
    /// would once the failed blocks close. It must not change any
    /// state.
    fn block_start_looks(&self, ctx: &LookCtx<'_, '_>) -> bool {
        let _ = ctx;
        false
    }

    /// Runs once at the start of each HTML render, before the first
    /// node is rendered. State that a render keeps belongs in a
    /// [`render_instance`](Self::render_instance), which this is then
    /// called on: renders on several threads, or one inside another's
    /// hook, share the registered extension.
    fn begin_render(&self) {}

    /// Runs once at the end of each HTML render, after the last node.
    /// The hook appends its output to `out` — a wrapper an extension
    /// opened during the render closes here.
    fn document_suffix(&self, out: &mut String) {
        let _ = out;
    }

    /// Whether this extension fills slots (decision 0081). Only when
    /// some registered extension does is the finished output searched
    /// for slots; with none, the renderer pays nothing.
    fn fills_slots(&self) -> bool {
        false
    }

    /// Fills one slot a render hook left (see [`slot`]): writes the
    /// slot's HTML to `out` and returns true, or returns false to let
    /// the next filling extension, in registration order, have it. A
    /// slot no extension fills renders as nothing.
    ///
    /// The renderer calls it once per slot, in output order, after the
    /// last node and every [`document_suffix`](Self::document_suffix)
    /// have rendered, so what the hooks collected during the render
    /// (headings for a table of contents, identifiers already taken)
    /// is complete. Its output is final: a [`SLOT_MARK`] in it becomes
    /// U+FFFD rather than another slot.
    fn fill_slot(&self, key: &str, out: &mut String) -> bool {
        let _ = (key, out);
        false
    }

    /// Runs once after the document tree is complete, before the
    /// document is returned. Hooks may rewrite kinds, set attributes,
    /// or splice nodes; this is where heading identifiers, task list
    /// items, footnote collection and the disallowed raw HTML filter
    /// work.
    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        let _ = ctx;
    }

    /// The bytes whose text this extension's
    /// [`post_process`](Extension::post_process) pass looks for, such
    /// as the `@` of an email address: a pass that finds nothing to do
    /// in text without one of them can visit only the leaf blocks
    /// [`TreeCtx::marked_leaves`] lists rather than the whole tree.
    /// The inline parser notes these blocks as it reads them, at no
    /// cost to a block without the bytes.
    ///
    /// Only ASCII bytes other than the core's inline special characters
    /// (`\`, `` ` ``, `&`, `<`, `*`, `_`, `[`, `!`, `]`, line breaks)
    /// and any extension's [`inline_triggers`](Extension::inline_triggers)
    /// can be noted; declaring another byte, by any extension, leaves
    /// [`TreeCtx::marked_leaves`] `None`. Default none (decision 0086).
    fn text_marks(&self) -> &[u8] {
        &[]
    }

    /// Whether one-call HTML ([`Session::to_html`](crate::Session::to_html)
    /// and [`to_html`](crate::to_html)) may render a leaf block's inline
    /// content straight from the inline scan, without making it tree
    /// nodes, while this extension is registered (decision 0089).
    /// Answer true only when all of these hold:
    ///
    /// - [`inline_trigger`](Extension::inline_trigger) acts on the leaf
    ///   it is called for alone and keeps no state that another hook
    ///   reads, so it may run while the leaf renders;
    /// - [`inline_bracket`](Extension::inline_bracket) claims nothing;
    /// - [`post_process`](Extension::post_process) reads and changes
    ///   only leaf blocks whose text holds one of its
    ///   [`text_marks`](Extension::text_marks), with what they hold;
    /// - no render hook reads the nodes under a leaf block.
    ///
    /// A leaf still parses into the tree when its text holds a text
    /// mark of an extension that does not
    /// [`link_from_scan`](Extension::link_from_scan), or a trigger byte
    /// of an extension with a [`kind`](Extension::kinds) the scan
    /// cannot render, or when an extension claimed it; every leaf does
    /// when any registered extension answers false or renders a
    /// paragraph, a heading or an inline kind through
    /// [`render_kind`](Extension::render_kind). The scan renders an
    /// extension's nodes when every kind the extension declares is
    /// listed in [`stream_kinds`](Extension::stream_kinds), holds
    /// inline text or no children, and is rendered by no
    /// [`render_kind`](Extension::render_kind) hook; their streaming
    /// hooks then get a node with no place in a tree (see
    /// [`StreamNode`]), and the extension's
    /// [`inline_trigger`](Extension::inline_trigger) must make nodes
    /// of its own kinds only. The HTML is the same either way. Default
    /// false.
    fn inline_from_scan(&self) -> bool {
        false
    }

    /// Whether one-call HTML may render a leaf block whose text holds
    /// one of this extension's [`text_marks`](Extension::text_marks)
    /// straight from the inline scan, with
    /// [`text_links`](Extension::text_links) linking its text, rather
    /// than parse the leaf into the tree for
    /// [`post_process`](Extension::post_process) (decision 0092).
    /// Answer true only when [`inline_from_scan`](Extension::inline_from_scan)
    /// does and all that `post_process` does to a leaf block is what
    /// `text_links` describes. Default false.
    fn link_from_scan(&self) -> bool {
        false
    }

    /// The links [`post_process`](Extension::post_process) makes in
    /// `text`, one run of adjacent text nodes outside any link, as the
    /// pass would make them: each link's bytes of the run and its
    /// destination, pushed to `links` in order and without overlap.
    /// One-call HTML calls it for an extension that answers true to
    /// [`link_from_scan`](Extension::link_from_scan), on the text runs
    /// of leaf blocks that hold one of its text marks, and renders each
    /// link as a link node with that text would be. Default none.
    fn text_links(&self, text: &str, links: &mut Vec<TextLink>) {
        let _ = (text, links);
    }

    /// Brings this extension's pass up to date over an incremental
    /// update's reparsed window alone, where it can. Only a
    /// [`WholeTreePass`](Incremental::WholeTreePass) or
    /// [`DocumentPass`](Incremental::DocumentPass) extension is asked.
    ///
    /// The update mounted the blocks before and after the window from
    /// the previous document, with what the pass wrote there last time;
    /// `ctx` names the window's new blocks and the previous document's
    /// blocks they replace. Return true only when writing to the new
    /// blocks alone gives exactly what running
    /// [`post_process`](Extension::post_process) over the whole
    /// document would, and the new blocks hold nothing the pass would
    /// record a problem for; a slug that depends only on the headings
    /// before it, say, is unchanged everywhere when the replaced and
    /// the new blocks hold headings with the same slugs. Return false,
    /// having written nothing, to have the update run
    /// [`post_process`](Extension::post_process) over the whole
    /// document instead. Default false.
    fn post_process_window(&self, ctx: &mut WindowCtx<'_, '_, '_>) -> bool {
        let _ = ctx;
        false
    }

    /// Whether `problem` is one this extension's
    /// [`post_process`](Extension::post_process) records. Only a
    /// [`DocumentPass`](Incremental::DocumentPass) extension needs it:
    /// an update drops the claimed problems of the previous document
    /// before running the pass again. Default false.
    fn owns_problem(&self, problem: &crate::problems::Problem) -> bool {
        let _ = problem;
        false
    }

    /// Whether the HTML renderer must run raw HTML literals past this
    /// extension's [`html_filter`](Extension::html_filter) hook.
    /// Default false, so documents without a filtering extension pay
    /// nothing.
    fn filters_html(&self) -> bool {
        false
    }

    /// Decides whether a raw HTML literal that starts at `<` may pass
    /// through the output as is. Returning false has the renderer
    /// replace that one `<` with `&lt;`; every other `<` in the same
    /// literal is checked on its own, in inline raw HTML as in an HTML
    /// block. (The reference checks only the start of inline raw HTML;
    /// see `zmark_ext::tagfilter` for why zMark checks every `<`.) The
    /// default allows everything.
    fn html_filter(&self, literal: &[u8]) -> bool {
        let _ = literal;
        true
    }

    /// Renders one of this extension's nodes. `children` is the
    /// rendered HTML of the node's children along with their nodes;
    /// the hook appends its output to `out`. Children of a kind that
    /// declared [`inline_text`](KindDecl::inline_text) render as
    /// inline content, others as blocks. Unrendered kinds produce no
    /// output and are reported by `check`.
    fn render(&self, node: &ExtNode, children: &[RenderedChild<'_>], out: &mut String) {
        let _ = (node, children, out);
    }

    /// The kinds of this extension's nodes that render as a stream:
    /// [`render_open`](Self::render_open) writes the node's opening,
    /// the node's children render straight into the output after it,
    /// and [`render_close`](Self::render_close) writes its closing.
    /// Nodes of these kinds never reach [`render`](Self::render). Read
    /// once per render. A kind renders as a stream when any registered
    /// extension lists it, through the hooks of every extension that
    /// lists it, in registration order (decision 0076).
    ///
    /// Streaming writes each byte once, where `render` collects every
    /// child's HTML in a buffer of its own first; it suits nodes whose
    /// markup around their children does not depend on what the
    /// children render to. The children render as `render`'s would:
    /// as inline content for a kind that declared
    /// [`inline_text`](KindDecl::inline_text), as blocks otherwise, and
    /// each as if it began the output, so a block child adds no line
    /// break of its own before it.
    fn stream_kinds(&self) -> Vec<String> {
        Vec::new()
    }

    /// Writes the opening of a node of a kind listed in
    /// [`stream_kinds`](Self::stream_kinds), before its children.
    fn render_open(&self, node: StreamNode<'_>, out: &mut String) {
        let _ = (node, out);
    }

    /// Writes the closing of a node of a kind listed in
    /// [`stream_kinds`](Self::stream_kinds), after its children.
    fn render_close(&self, node: StreamNode<'_>, out: &mut String) {
        let _ = (node, out);
    }

    /// Renders a core node this extension claimed during parsing with
    /// [`crate::arena::Arena::set_extension`]. Runs instead of the node's built-in
    /// renderer: the hook writes the node's whole output — opening,
    /// children, closing — to `out`, pulling the children in with
    /// [`OverrideChildren::render_next`]. The children arrive the way
    /// the built-in renderer would have rendered them, so a hook that
    /// changes only the wrapping keeps the built-in child output.
    fn render_override(
        &self,
        node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) {
        let _ = (node, children, out);
    }

    /// The node kinds this extension renders through
    /// [`render_kind`](Self::render_kind): core kind names as
    /// [`crate::node::Node::kind_name`] spells them (`"link"`,
    /// `"paragraph"`, `"inline_html"`) or kinds another extension
    /// declared (`"footnote_reference"`). An extension that lists
    /// none renders only its own kinds and its claims. `"document"`
    /// is never rendered as a node and is ignored here.
    fn render_kinds(&self) -> Vec<String> {
        Vec::new()
    }

    /// Renders one node of a kind this extension listed in
    /// [`render_kinds`](Self::render_kinds), before any other
    /// rendering of it: the node's own extension and any claim are
    /// consulted only when every listing extension declines. The node
    /// arrives with its data as attributes (see
    /// `docs/extensions/api.md`, "Rendering any node kind") followed
    /// by the attributes a claim or its extension set, and the hook
    /// pulls its children in with [`OverrideChildren::render_next`].
    ///
    /// Returns true when the hook wrote the node's whole output, or
    /// false to decline, in which case whatever it wrote is dropped and
    /// the node renders as it would without the hook. Extensions are
    /// asked in registration order; the first that renders wins.
    ///
    /// The output is the extension's own: the URL safety policy does
    /// not apply to it, and raw HTML kinds (`html_block`,
    /// `inline_html`) reach the hook only under the `allow` raw HTML
    /// policy, so `escape`, `omit` and the safe preset keep their
    /// guarantees.
    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        let _ = (node, children, out);
        false
    }

    /// The bytes one of which must begin a line's content for
    /// [`try_start`](Extension::try_start) to open or convert a block
    /// on it: the first byte of the context's
    /// [`line`](BlockStartCtx::line). The parser does not call
    /// `try_start` on a line that begins with any other byte, except
    /// while the innermost open block is one of this extension's own
    /// (a table taking its next row), where every line still reaches
    /// the hook. An extension that starts no blocks returns
    /// `Some(&[])`. The default, `None`, says nothing about the line,
    /// so the hook is called on every one; an extension that declares
    /// its bytes lets a line of plain text skip the hooks altogether.
    fn block_start_bytes(&self) -> Option<&[u8]> {
        None
    }

    /// Runs where a new block could start, after the built-in block
    /// starts have all declined, once per line per extension in
    /// registration order, on the lines
    /// [`block_start_bytes`](Extension::block_start_bytes) lets through. The hook opens one of its blocks with
    /// [`open_extension`](BlockStartCtx::open_extension), converts an
    /// open paragraph into one with
    /// [`convert_paragraph`](BlockStartCtx::convert_paragraph), or
    /// declines by doing nothing. Opening consumes the line.
    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        let _ = ctx;
    }

    /// Runs for each line while an extension block of this extension
    /// is open, to decide what the line does to it. `Close` closes
    /// the block and leaves the line free to start other blocks;
    /// `CloseAndConsume` closes it and consumes the line whole — a
    /// closing fence; `Continue` keeps it open, the hook having
    /// consumed its prefix through the context's cursor. The hook may
    /// read the block's state; it should not depend on mutations here
    /// surviving, because a line that both continues the block and
    /// starts a new one closes it first.
    fn try_continue(&self, ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        let _ = ctx;
        ContinueOutcome::Close
    }

    /// Runs when an extension block closes, before the tree is
    /// returned. The hook builds the block's children under its node
    /// from the state it kept while the block was open.
    fn close(&self, state: &mut dyn std::any::Any, ctx: &mut CloseCtx<'_, '_>) {
        let _ = (state, ctx);
    }
}

/// A delimiter run scanned by an inline trigger hook.
///
/// The run's characters were consumed from the subject and pushed as a
/// text node; the emphasis machinery later pairs runs whose openers
/// and closers it accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Run {
    /// How many delimiter characters the run holds.
    pub length: usize,
    /// Whether the run may open (left-flanking, as for emphasis).
    pub can_open: bool,
    /// Whether the run may close (right-flanking, as for emphasis).
    pub can_close: bool,
}

/// The line an inline trigger fires on, from
/// [`InlineTriggerCtx::line`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct TriggerLine<'a> {
    /// The whole line, without its line ending.
    pub text: &'a str,
    /// The cursor's byte offset in `text`.
    pub column: usize,
    /// A number that is the same for every trigger on this line and
    /// differs between the lines of one parse. Two parses may reuse a
    /// serial.
    pub serial: u64,
}

/// A literal span that
/// [`literal_span`](InlineTriggerCtx::literal_span) found: its content
/// as written in the source, and its length from the cursor through
/// the closing run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct LiteralSpan<'a> {
    /// The source between the opening and the closing run.
    pub content: &'a str,
    /// The span's length in bytes, both runs included.
    pub len: usize,
}

/// The context an extension's inline trigger hook runs with.
///
/// The parser hands the hook the cursor at the trigger byte. Scanning
/// a run consumes its characters and creates their text node;
/// [`push_delim`](InlineTriggerCtx::push_delim) then puts the run on
/// the delimiter stack tagged with a node kind, so a later matching
/// run wraps the content between them in a node of that kind.
///
/// The methods are implemented next to the inline parser, which owns
/// the state they drive.
pub struct InlineTriggerCtx<'p, 'defs, 'a, 'ext> {
    pub(crate) inner: crate::inline::TriggerInner<'p, 'defs, 'a, 'ext>,
}

/// The context of a post-processing pass over the document tree.
#[non_exhaustive]
pub struct TreeCtx<'ctx, 'doc, 'opts, 'problems> {
    /// The document's arena; hooks rewrite nodes through it.
    pub arena: &'ctx mut crate::arena::Arena<'doc>,
    /// The tree root.
    pub root: crate::arena::NodeId,
    /// The source the tree's spans index into.
    pub source: &'doc str,
    /// The options the parse runs with; hooks may read other
    /// extensions' declarations, but never their private state.
    pub options: &'opts Options,
    /// The parse's problems; a hook that finds a broken reference or
    /// similar records it here with its source span.
    pub problems: &'problems mut Vec<crate::problems::Problem>,
    /// The leaf blocks whose text holds a byte some extension declared
    /// in [`Extension::text_marks`], when the parse can vouch for them.
    pub(crate) marked: Option<&'ctx [crate::arena::NodeId]>,
}

/// The context of [`Extension::post_process_window`]: an incremental
/// update's assembled document, the blocks it reparsed, and the
/// previous document's blocks they replace.
#[non_exhaustive]
pub struct WindowCtx<'ctx, 'doc, 'prev> {
    /// The assembled document's arena. A window pass writes only to
    /// the nodes of [`window`](Self::window)'s blocks.
    pub arena: &'ctx mut crate::arena::Arena<'doc>,
    /// The assembled document's root.
    pub root: crate::arena::NodeId,
    /// The new source the assembled document's spans index into.
    pub source: &'doc str,
    /// The options the update runs with.
    pub options: &'ctx Options,
    /// The reparsed top-level blocks, in document order, in `arena`.
    pub window: &'ctx [crate::arena::NodeId],
    /// The previous document's arena, with everything this and every
    /// other pass wrote there.
    pub previous: &'ctx crate::arena::Arena<'prev>,
    /// The previous document's top-level blocks the window replaces,
    /// in document order, in [`previous`](Self::previous).
    pub replaced: &'ctx [crate::arena::NodeId],
}

impl<'ctx, 'doc, 'opts, 'problems> TreeCtx<'ctx, 'doc, 'opts, 'problems> {
    /// The context of a pass over the tree under `root`, for a driver
    /// that runs passes itself (the incremental editor, or a test of
    /// one extension's pass).
    pub fn new(
        arena: &'ctx mut crate::arena::Arena<'doc>,
        root: crate::arena::NodeId,
        source: &'doc str,
        options: &'opts Options,
        problems: &'problems mut Vec<crate::problems::Problem>,
    ) -> Self {
        TreeCtx {
            arena,
            root,
            source,
            options,
            problems,
            marked: None,
        }
    }

    /// The leaf blocks (paragraphs, headings, and extension nodes of
    /// an inline text kind) whose text holds one of the bytes the
    /// extensions declared in [`Extension::text_marks`], in document
    /// order. When this is `Some`, no text node outside these blocks
    /// holds such a byte, so a pass that looks only for text with one
    /// of them can visit these blocks alone and find everything a walk
    /// of the whole tree finds. A block may be listed although its
    /// text nodes hold none: a trigger hook consumed the byte into a
    /// node of its own, say.
    ///
    /// `None` when the parse cannot vouch for the list, and a pass
    /// walks the tree under [`root`](Self::root) instead: the context
    /// came from [`TreeCtx::new`], a declared byte is one the inline
    /// parser cannot note, a hook made a text node with one outside
    /// the leaf blocks, or an earlier extension's pass changed the
    /// tree (decision 0086).
    #[must_use]
    pub fn marked_leaves(&self) -> Option<&'ctx [crate::arena::NodeId]> {
        self.marked
    }
}

impl<'ctx, 'doc, 'prev> WindowCtx<'ctx, 'doc, 'prev> {
    /// The context of a window pass, for a driver that runs passes
    /// itself (the incremental editor, or a test of one extension's
    /// window pass): the assembled document's `arena`, `root` and
    /// `source`, the reparsed `window` blocks, and the `previous`
    /// document's `replaced` blocks.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        arena: &'ctx mut crate::arena::Arena<'doc>,
        root: crate::arena::NodeId,
        source: &'doc str,
        options: &'ctx Options,
        window: &'ctx [crate::arena::NodeId],
        previous: &'ctx crate::arena::Arena<'prev>,
        replaced: &'ctx [crate::arena::NodeId],
    ) -> Self {
        WindowCtx {
            arena,
            root,
            source,
            options,
            window,
            previous,
            replaced,
        }
    }
}

/// What the place a new block would open in is.
///
/// The block-start hook sees this as the deepest open block.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum StartContainer {
    /// A container — the document, a block quote, a list item — that
    /// new blocks open inside.
    Container,
    /// An open paragraph. The hook can turn it into one of its blocks
    /// with [`convert_paragraph`](BlockStartCtx::convert_paragraph),
    /// keeping the paragraph's last line as the new block's first
    /// line.
    Paragraph,
    /// An extension block of the extension at this index is the
    /// deepest open block.
    Extension(usize),
}

/// The context of the block-start hook.
///
/// The hook sees the current line as it stands after the open
/// containers' prefixes were consumed, and what it would open in.
/// The methods are implemented next to the block parser, which owns
/// the state they drive.
pub struct BlockStartCtx<'p, 'a, 'l, 'ext> {
    pub(crate) inner: crate::parser::StartInner<'p, 'a, 'l, 'ext>,
}

/// The context an inline bracket hook runs with.
///
/// The inline parser hands the hook the plain-text content of a
/// `[`…`]` group that matched no link, plus the input positions of the
/// brackets. Claiming replaces the group — the `[`, the content nodes
/// and the `]` — with one inline node of the hook's kind, the way the
/// emphasis machinery replaces its run pairs.
pub struct InlineBracketCtx<'p, 'defs, 'a, 'ext> {
    pub(crate) inner: crate::inline::BracketInner<'p, 'defs, 'a, 'ext>,
}

/// The context of the block-continuation hook.
pub struct BlockContinueCtx<'c, 's, 'l> {
    /// The line's content from its first non-space byte, without the
    /// line ending.
    pub(crate) line: &'c [u8],
    /// The open block's state, taken out of the frame for the hook.
    pub(crate) state: Option<&'s mut dyn std::any::Any>,
    /// The line cursor, positioned where the container prefixes left
    /// it; a hook that consumes a prefix off the line advances it.
    pub(crate) cursor: &'c mut crate::parser::Cursor<'l>,
    /// Optional deferred close callback: if the hook marks a candidate
    /// closing fence while returning `Continue`, `walk` fires this
    /// callback and closes this container if and only if no descendant
    /// literal leaf or inner close fence consumes the line.
    #[cfg(feature = "_deferred-close")]
    pub(crate) defer_close: &'c mut Option<fn(&mut dyn std::any::Any)>,
}

/// The context of the block-close hook.
pub struct CloseCtx<'ctx, 'doc> {
    /// The document's arena; the hook builds its nodes through it.
    pub arena: &'ctx mut crate::arena::Arena<'doc>,
    /// The extension block's node, to build children under.
    pub node: crate::arena::NodeId,
    /// The byte offset where the block's first line began.
    pub start_offset: usize,
    /// The byte offset just past the block's last line.
    pub end_offset: usize,
}

impl<'p, 'a, 'l, 'ext> BlockStartCtx<'p, 'a, 'l, 'ext> {
    /// The index of the extension whose hook is running.
    pub fn extension(&self) -> usize {
        self.inner.extension_index()
    }

    /// The current line's content from its first non-space byte,
    /// without the line ending.
    pub fn line(&self) -> &'l [u8] {
        self.inner.line()
    }

    /// Whether the line is blank: only spaces and tabs remain. The
    /// parser asks no hook about such a line, so this is always false.
    pub fn line_blank(&self) -> bool {
        false
    }

    /// Whether the line's first non-space byte sits four or more
    /// virtual columns past the container prefixes.
    pub fn indented(&self) -> bool {
        self.inner.indented()
    }

    /// How many virtual columns the line's first non-space byte sits
    /// past the container prefixes.
    #[must_use]
    pub fn indent(&self) -> usize {
        self.inner.indent()
    }

    /// What the new block would open in.
    pub fn container(&self) -> StartContainer {
        self.inner.container()
    }

    /// The arena, for hooks that build their block's children.
    pub fn arena(&mut self) -> &mut crate::arena::Arena<'a> {
        self.inner.arena_mut()
    }

    /// Gives the text child of `node`, a node of a kind that holds inline
    /// text, the source offset of each of its bytes. A hook whose text is
    /// not a plain slice of the source (a table cell with its escaped
    /// pipes unescaped) uses this so the inline nodes parsed from the text
    /// get exact source spans. Without it, the text maps linearly from
    /// its node's span start.
    pub fn set_text_offsets(&mut self, node: crate::arena::NodeId, offsets: Vec<usize>) {
        self.inner.set_text_offsets(node, offsets);
    }

    /// The deepest open frame's node when it is an extension block.
    /// Used with [`container`](Self::container)'s
    /// [`StartContainer::Extension`] to append to an open extension
    /// block.
    pub fn open_node(&self) -> Option<crate::arena::NodeId> {
        self.inner.open_node()
    }

    /// The column the line's content starts at: the position the open
    /// containers' prefixes left, where `line` begins. The column a
    /// block-start decision's `consume` counts from.
    pub fn column(&self) -> usize {
        self.inner.cursor.col()
    }

    /// The open extension block's state, when the deepest open block
    /// is an extension block, downcast to the extension's own type.
    pub fn state<T: std::any::Any>(&mut self) -> Option<&mut T> {
        self.inner.frame_state()?.downcast_mut::<T>()
    }

    /// Consumes the rest of the line as content of the open block
    /// without opening a new one, for hooks that append to an open
    /// extension block directly.
    pub fn absorb_line(&mut self) {
        self.inner.absorb_line();
    }

    /// Consumes `bytes` more bytes of the line at the current content
    /// position without opening a block. The rest of the line becomes
    /// content of the open container as usual — typically a paragraph
    /// — and no further block-start scanning happens on the line. A
    /// hook that peels a prefix off a line the container itself keeps
    /// uses this, as the task list marker does. A count that ends
    /// inside a UTF-8 character runs on to the character's end.
    pub fn consume(&mut self, bytes: usize) {
        self.inner.consume(bytes);
    }

    /// The full current line, from its first byte — container prefixes
    /// and leading whitespace included — without its line ending. The
    /// hook's [`line`](Self::line) starts at the first non-space byte
    /// of the content; a hook that must match the line the way the
    /// reference implementation's scanners see it — from the very
    /// start, list markers and quote marks included — scans this.
    pub fn raw_line(&self) -> &'l [u8] {
        self.inner.raw_line()
    }

    /// The deepest open block's node when it is a plain container (the
    /// document, a block quote, a list or a list item), so a hook can
    /// inspect it and mark it with the arena.
    pub fn container_node(&self) -> Option<crate::arena::NodeId> {
        self.inner.container_node()
    }

    /// The open paragraph's accumulated text, if the deepest open
    /// block is a paragraph. The text stays in the frame; the hook
    /// that wants it for its own block's first line passes the byte
    /// offset where that line begins to
    /// [`convert_paragraph`](Self::convert_paragraph).
    pub fn paragraph_text(&self) -> Option<&str> {
        self.inner.paragraph_text()
    }

    /// [`line`](Self::line) as a slice of the source, borrowed for as
    /// long as the document, so a hook can build text nodes that
    /// borrow their text rather than copy it. `None` on a line where
    /// the parser replaced a NUL byte with U+FFFD, which is not the
    /// source as it stands.
    #[must_use]
    pub fn source_line(&self) -> Option<&'a str> {
        self.inner.source_line()
    }

    /// The source byte offset of [`line`](Self::line)'s first byte, so
    /// a hook that builds nodes out of the line can give them real
    /// spans. A position further into the line maps to the source
    /// through [`line_source_offsets`](Self::line_source_offsets).
    #[must_use]
    pub fn line_offset(&self) -> usize {
        self.inner.line_start_offset()
    }

    /// The source byte offset of every byte of [`line`](Self::line),
    /// and one more entry for the line's end, so a hook can give the
    /// nodes it builds out of the line their exact spans.
    ///
    /// The line is the source line from its first non-space byte,
    /// except that the parser replaced each NUL byte with the three
    /// bytes of U+FFFD: past a NUL, a position in the line is ahead of
    /// its source offset by two bytes for each NUL before it, and the
    /// three replacement bytes all map to the NUL's offset. Adding a
    /// line position to [`line_offset`](Self::line_offset) is only
    /// right for a line without NUL bytes.
    #[must_use]
    pub fn line_source_offsets(&self) -> Vec<usize> {
        self.inner.line_source_offsets()
    }

    /// The source span of the byte range `[start, end)` of the open
    /// paragraph's [`paragraph_text`](Self::paragraph_text), mapped
    /// through the paragraph's line anchors (container prefixes and
    /// line joins included), or `None` when no paragraph is open. A
    /// range past the text's end stops there.
    #[must_use]
    pub fn paragraph_span(&self, start: usize, end: usize) -> Option<crate::span::Span> {
        self.inner.paragraph_span(start, end)
    }

    /// Marks the open paragraph as having declined this extension's
    /// block: the hook will not be called with it again. A delimiter
    /// row that matches no header row uses this, so a later line
    /// cannot turn a paragraph that failed once into a block after
    /// all.
    pub fn visit_paragraph(&mut self) {
        self.inner.visit_paragraph();
    }

    /// Converts the open paragraph into an extension block of the
    /// running extension: the paragraph's node becomes a node of
    /// `kind`, the text before byte `pre_len` becomes a paragraph of
    /// its own in front of it (with `\|` unescaped to `|` and the
    /// whole prefix trimmed, as the reference implementations prepare
    /// a table's pre-header text), and the state box travels with the
    /// new frame. Consumes the rest of the line. Returns the new
    /// block's node. A `pre_len` inside a UTF-8 character runs on to the
    /// character's end, and one past the text's end counts as zero.
    ///
    /// # Panics
    ///
    /// Panics when no paragraph is open:
    /// [`paragraph_text`](Self::paragraph_text) is `None` then.
    pub fn convert_paragraph(
        &mut self,
        kind: impl Into<Name>,
        pre_len: usize,
        state: Box<dyn std::any::Any + Send>,
    ) -> crate::arena::NodeId {
        self.inner.convert_paragraph(kind.into(), pre_len, state)
    }

    /// Opens an extension block of the running extension inside the
    /// container the hook was called with, interrupting an open
    /// paragraph if one is open. The block's span starts at the line's
    /// first byte past its indentation. Consumes the rest of the line.
    pub fn open_extension(
        &mut self,
        kind: impl Into<Name>,
        state: Box<dyn std::any::Any + Send>,
    ) -> crate::arena::NodeId {
        self.inner.open_extension(kind.into(), state)
    }

    /// Opens a block like
    /// [`open_extension`](Self::open_extension), but leaves the rest of
    /// the line — everything after the marker the hook matched — for
    /// the parser to add to the new block as its first paragraph. Call
    /// [`seek_content`](Self::seek_content) to place the cursor first.
    pub fn open_extension_keep_rest(
        &mut self,
        kind: impl Into<Name>,
        state: Box<dyn std::any::Any + Send>,
    ) -> crate::arena::NodeId {
        #[cfg(feature = "_incremental-seam")]
        {
            self.inner
                .open_extension_keep_rest_with_attrs(kind.into(), Vec::new(), state)
        }
        #[cfg(not(feature = "_incremental-seam"))]
        {
            self.inner.open_extension_keep_rest(kind.into(), state)
        }
    }

    /// Like [`open_extension_keep_rest`](Self::open_extension_keep_rest),
    /// attaching `attrs` at open time so extensions need not box per-node
    /// state merely to carry attributes to `close`. Not part of the stable API.
    #[cfg(feature = "_incremental-seam")]
    #[doc(hidden)]
    pub fn open_extension_keep_rest_with_attrs(
        &mut self,
        kind: impl Into<Name>,
        attrs: Vec<(Name, AttrValue)>,
        state: Box<dyn std::any::Any + Send>,
    ) -> crate::arena::NodeId {
        self.inner
            .open_extension_keep_rest_with_attrs(kind.into(), attrs, state)
    }

    /// Moves the cursor to the line's first non-space byte and then
    /// `n` bytes further — the content after the marker bytes the hook
    /// matched. The hook opened its block with
    /// [`open_extension_keep_rest`](Self::open_extension_keep_rest).
    /// A count that ends inside a UTF-8 character runs on to the
    /// character's end.
    pub fn seek_content(&mut self, n: usize) {
        self.inner.cursor.skip_to_content();
        self.inner.cursor.bump_n(n);
    }
}

impl<'c, 's, 'l> BlockContinueCtx<'c, 's, 'l> {
    /// The line's content from its first non-space byte, without the
    /// line ending.
    pub fn line(&self) -> &'c [u8] {
        self.line
    }

    /// Marks the current line as a candidate closing fence for this
    /// container: the parser continues walking open descendants normally
    /// (executing each continuation hook at most once) and closes this
    /// container consuming the line if and only if no continuing literal
    /// leaf (`CodeBlock` / `HtmlBlock`) or inner closing fence consumes it.
    /// Not part of the stable API.
    #[doc(hidden)]
    pub fn defer_close_if_unused(&mut self, on_close: fn(&mut dyn std::any::Any)) {
        #[cfg(feature = "_deferred-close")]
        {
            *self.defer_close = Some(on_close);
        }
        #[cfg(not(feature = "_deferred-close"))]
        {
            let _ = on_close;
        }
    }

    /// Whether nothing but the container prefixes remains on the line:
    /// the line is blank after the prefixes the walk already consumed.
    /// A continuation hook that accepts this must consume the whole
    /// line.
    pub fn pure_blank(&self) -> bool {
        self.cursor.rest_len() == 0
    }

    /// The columns between the cursor and the line's first non-space
    /// byte — the leading indentation the hook may consume from.
    #[must_use]
    pub fn indent(&self) -> usize {
        let (pos, col) = self.cursor.find_nonspace();
        let _ = pos;
        col - self.cursor.col()
    }

    /// The column the line's content starts at: the position the open
    /// containers' prefixes left, where `line` begins. The column a
    /// continue decision's `consume` counts from.
    #[must_use]
    pub fn column(&self) -> usize {
        self.cursor.col()
    }

    /// The open block's state, downcast to the extension's own type.
    pub fn state<T: std::any::Any>(&mut self) -> Option<&mut T> {
        let state = self.state.as_deref_mut()?;
        state.downcast_mut::<T>()
    }

    /// Consumes `n` more columns off the line, advancing the cursor
    /// the way a container prefix does — through tabs, in columns. A
    /// character is one column however many bytes it takes. The
    /// parser opens whatever follows the consumed prefix inside the
    /// block.
    pub fn consume_cols(&mut self, n: usize) {
        self.cursor.advance_cols(n);
    }
}

/// What the HTML renderer does with raw HTML from the source: HTML
/// blocks and inline HTML tags, comments, processing instructions,
/// declarations and CDATA sections.
///
/// The policy covers markup the document's author wrote; markup the
/// renderer or a registered extension generates is not raw HTML and
/// renders as usual. Decision 0054 records the choice of outputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum RawHtml {
    /// Byte-for-byte passthrough, as the CommonMark specification
    /// requires. The default.
    #[default]
    Allow,
    /// The markup renders as visible text: every `&`, `<`, `>` and `"`
    /// is escaped, exactly as comrak's `escape` option does it.
    Escape,
    /// The markup is replaced by `<!-- raw HTML omitted -->`, exactly
    /// as the reference implementation's default (safe) mode does it.
    Omit,
}

impl RawHtml {
    /// The policy's name: `allow`, `escape` or `omit`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            RawHtml::Allow => "allow",
            RawHtml::Escape => "escape",
            RawHtml::Omit => "omit",
        }
    }

    /// The policy with the given name, or `None` for any other name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<RawHtml> {
        match name {
            "allow" => Some(RawHtml::Allow),
            "escape" => Some(RawHtml::Escape),
            "omit" => Some(RawHtml::Omit),
            _ => None,
        }
    }
}

/// The nesting limit [`Options::safe`] sets: the depth markdown-it's
/// default preset allows.
pub const SAFE_MAX_NESTING: usize = 100;

/// The parse and render options: the registered extensions, in order,
/// the raw HTML policy, and the optional input limits.
///
/// Registration order is run order; extensions that must see another's
/// output register after it.
#[derive(Default)]
pub struct Options {
    extensions: Vec<Arc<dyn Extension>>,
    /// The fenced-code highlighter, `None` (plain code) by default.
    highlighter: Option<Arc<dyn CodeHighlighter>>,
    /// What the renderer does with raw HTML; `Allow` by default.
    raw_html: RawHtml,
    /// The deepest container nesting the parser opens; `None`
    /// (unlimited) by default.
    max_nesting: Option<usize>,
    /// The largest input, in bytes, the checked parse entry points
    /// accept; `None` (unlimited) by default.
    max_input_bytes: Option<usize>,
    /// The longest fenced code, in bytes, offered to the highlighter;
    /// `None` (unlimited) by default.
    max_highlight_bytes: Option<usize>,
    /// The extension option values the host set: extension name,
    /// option name, value. Later entries replace earlier ones.
    option_values: Vec<(String, String, OptionValue)>,
    /// Whether code spans follow cmark 0.31.2's backtick memo bug, for
    /// the differential tests only (decision 0082).
    reference_code_span_memo: bool,
    /// The extensions' declarations, read on the first parse or render
    /// and kept until an extension or an option value changes
    /// (decision 0084).
    prepared: std::sync::OnceLock<Arc<crate::prepared::Prepared>>,
}

/// Highlights one fenced code block's text, given the language token
/// from its info string.
///
/// The HTML renderer calls [`highlight`](CodeHighlighter::highlight)
/// for every fenced block while a highlighter is registered on
/// [`Options`]; `None` from the hook means "unknown language, render
/// plain code" — never an error. The returned string is the inner HTML
/// of the `<code>` element: the hook escapes its own text (the
/// renderer's `escape_html` is public exactly so hooks and renderer
/// escape byte-identically) and may wrap fragments in `<span
/// class="…">`; the renderer adds no wrapper of its own beyond the
/// block's `<pre><code>`.
pub trait CodeHighlighter: Send + Sync {
    /// Highlights `code` as `language`, or declines with `None`.
    fn highlight(&self, code: &str, language: &str) -> Option<String>;

    /// A highlighter that shares this one's hook but latches its own
    /// errors, for one host call: a host whose calls run on several
    /// threads then reads back each call's own error. `None`, the
    /// default, has every call share this highlighter, which is right
    /// for one that latches none (decision 0093).
    fn instance(&self) -> Option<Arc<dyn CodeHighlighter>> {
        None
    }

    /// The error a failed highlight latched, taken (cleared) by the
    /// call. A highlighter supplied by a host language can fail — a
    /// callback that throws — and declines that block when it does; the
    /// bindings report the failure through the document's problems, the
    /// way they report a failed extension hook. The default reports
    /// nothing, for highlighters that cannot fail.
    fn take_error(&self) -> Option<String> {
        None
    }
}

impl Options {
    /// Makes code spans follow cmark 0.31.2's backtick memo, which
    /// leaves a code span literal after an unmatched run of backticks
    /// when an earlier span of its length was scanned. Not part of the
    /// API: the differential tests use it to tell that bug from other
    /// differences (decision 0082).
    #[doc(hidden)]
    pub fn reference_code_span_memo(&mut self, on: bool) -> &mut Self {
        self.reference_code_span_memo = on;
        self
    }

    /// Whether [`reference_code_span_memo`](Self::reference_code_span_memo)
    /// is on.
    #[doc(hidden)]
    #[must_use]
    pub fn uses_reference_code_span_memo(&self) -> bool {
        self.reference_code_span_memo
    }

    /// Empty options: plain CommonMark, no extensions.
    pub fn new() -> Self {
        Options::default()
    }

    /// The preset for rendering untrusted Markdown: raw HTML omitted
    /// ([`RawHtml::Omit`]) and container nesting limited to
    /// [`SAFE_MAX_NESTING`]. No extension is registered and no input
    /// size limit is set, since a sensible size depends on the host.
    /// The URL policy applies whatever the options.
    #[must_use]
    pub fn safe() -> Self {
        let mut options = Options::new();
        options
            .raw_html(RawHtml::Omit)
            .max_nesting(SAFE_MAX_NESTING);
        options
    }

    /// Sets the raw HTML policy. Off the default `Allow`, the output
    /// no longer matches the specification's examples wherever they
    /// hold raw HTML; that is the point.
    pub fn raw_html(&mut self, policy: RawHtml) -> &mut Self {
        self.raw_html = policy;
        self
    }

    /// The raw HTML policy.
    #[must_use]
    pub fn raw_html_policy(&self) -> RawHtml {
        self.raw_html
    }

    /// Limits container nesting: the parser opens no block quote, list
    /// item or block-holding extension block that would sit deeper than
    /// `depth` containers. A marker that would go past the limit is
    /// not a block start: it stays in the line as text, so `>>> x`
    /// with a limit of 2 is a paragraph `> x` inside two block quotes.
    /// A limit of zero opens no container at all.
    pub fn max_nesting(&mut self, depth: usize) -> &mut Self {
        self.max_nesting = Some(depth);
        self
    }

    /// The container nesting limit, `None` when unlimited.
    #[must_use]
    pub fn nesting_limit(&self) -> Option<usize> {
        self.max_nesting
    }

    /// Limits the input size: [`crate::parser::try_parse_with`] refuses
    /// a source longer than `bytes` bytes with
    /// [`crate::parser::InputTooLarge`], and every binding's parse
    /// reports the same error. The unchecked [`crate::parser::parse_with`]
    /// parses whatever it is given.
    pub fn max_input_bytes(&mut self, bytes: usize) -> &mut Self {
        self.max_input_bytes = Some(bytes);
        self
    }

    /// The input size limit in bytes, `None` when unlimited.
    #[must_use]
    pub fn input_limit(&self) -> Option<usize> {
        self.max_input_bytes
    }

    /// Limits highlighting: a fenced block whose code is longer than
    /// `bytes` bytes of UTF-8 renders as plain code, and the
    /// highlighter is never called for it. The code is the block's
    /// text, final line ending included. A highlighter's cost grows
    /// with the code, and a host one copies the code across the
    /// binding first, so a budget bounds both.
    pub fn max_highlight_bytes(&mut self, bytes: usize) -> &mut Self {
        self.max_highlight_bytes = Some(bytes);
        self
    }

    /// The highlighting budget in bytes, `None` when unlimited.
    #[must_use]
    pub fn highlight_limit(&self) -> Option<usize> {
        self.max_highlight_bytes
    }

    /// Registers an extension, keeping the existing registration
    /// order.
    pub fn extension(&mut self, ext: Arc<dyn Extension>) -> &mut Self {
        self.extensions.push(ext);
        self.prepared = std::sync::OnceLock::new();
        self
    }

    /// Sets the fenced-code highlighter, replacing any previous one.
    /// Off by default: without a highlighter, every fenced block
    /// renders as plain escaped code and the spec suite output stays
    /// byte-identical.
    pub fn highlighter(&mut self, highlighter: Arc<dyn CodeHighlighter>) -> &mut Self {
        self.highlighter = Some(highlighter);
        self
    }

    /// The registered highlighter, if any.
    pub fn code_highlighter(&self) -> Option<&Arc<dyn CodeHighlighter>> {
        self.highlighter.as_ref()
    }

    /// The registered extensions, in run order.
    pub fn extensions(&self) -> &[Arc<dyn Extension>] {
        &self.extensions
    }

    /// Whether no extension is registered; hook sites short-circuit on
    /// this.
    pub fn is_empty(&self) -> bool {
        self.extensions.is_empty()
    }

    /// Looks up a registered extension by name.
    pub fn by_name(&self, name: &str) -> Option<&Arc<dyn Extension>> {
        self.extensions.iter().find(|e| e.name() == name)
    }

    /// Sets an option of a registered extension, replacing any value
    /// set before. The value must have the type of the option's
    /// declared default.
    ///
    /// # Errors
    /// [`OptionError`] when no extension has that name, the extension
    /// declares no such option, or the value's type differs; nothing
    /// changes.
    pub fn set_extension_option(
        &mut self,
        extension: &str,
        name: &str,
        value: OptionValue,
    ) -> Result<&mut Self, OptionError> {
        let Some(registered) = self.by_name(extension) else {
            return Err(OptionError::UnknownExtension {
                extension: extension.to_string(),
            });
        };
        let decls = registered.option_decls();
        let Some(decl) = decls.iter().find(|decl| decl.name == name) else {
            return Err(OptionError::UnknownOption {
                extension: extension.to_string(),
                name: name.to_string(),
                valid: decls.into_iter().map(|decl| decl.name).collect(),
            });
        };
        if !decl.default.same_type(&value) {
            return Err(OptionError::WrongType {
                extension: extension.to_string(),
                name: name.to_string(),
                expected: decl.default.type_name(),
                found: value.type_name(),
            });
        }
        self.option_values
            .retain(|(ext, option, _)| !(ext == extension && option == name));
        self.option_values
            .push((extension.to_string(), name.to_string(), value));
        self.prepared = std::sync::OnceLock::new();
        Ok(self)
    }

    /// The value of an extension's option: the one the host set, or
    /// the declared default. `None` when the extension is not
    /// registered or declares no such option.
    #[must_use]
    pub fn extension_option(&self, extension: &str, name: &str) -> Option<OptionValue> {
        let registered = self.by_name(extension)?;
        let decl = registered
            .option_decls()
            .into_iter()
            .find(|decl| decl.name == name)?;
        Some(self.resolved(extension, decl))
    }

    fn resolved(&self, extension: &str, decl: OptionDecl) -> OptionValue {
        self.option_values
            .iter()
            .find(|(ext, option, _)| ext == extension && *option == decl.name)
            .map_or(decl.default, |(_, _, value)| value.clone())
    }

    /// The options one parse runs with, and the signal that it starts:
    /// each registered extension's
    /// [`parse_instance`](Extension::parse_instance) in its place where
    /// it has one, then, in registration order,
    /// [`Extension::begin_parse_with`] with the option values for an
    /// extension that declares options and [`Extension::begin_parse`]
    /// otherwise. Every parse entry point calls this once before the
    /// first line and hands the result to everything the parse does.
    /// Not part of the stable API (decision 0069).
    #[doc(hidden)]
    #[must_use]
    pub fn begin_parse(&self) -> Cow<'_, Options> {
        if self.extensions.is_empty() {
            return Cow::Borrowed(self);
        }
        let run = self.with_instances(|extension, _| extension.parse_instance());
        let prepared = self.prepared();
        for (extension, values) in run.extensions.iter().zip(&prepared.option_values) {
            match values {
                None => extension.begin_parse(),
                Some(values) => extension.begin_parse_with(values),
            }
        }
        run
    }

    /// The options one render runs with, and the signal that it starts:
    /// each registered extension's
    /// [`render_instance`](Extension::render_instance) in its place
    /// where it has one, then [`Extension::begin_render`] on each, in
    /// registration order.
    pub(crate) fn begin_render(&self) -> Cow<'_, Options> {
        if self.extensions.is_empty() {
            return Cow::Borrowed(self);
        }
        let run = self.with_instances(|extension, values| {
            extension.render_instance_with_options(values, self)
        });
        for extension in &run.extensions {
            extension.begin_render();
        }
        run
    }

    /// The options for one host call, which may parse and render more
    /// than once: an error any of it latches is on the extensions and
    /// the highlighter of these options alone, so calls on several
    /// threads each read back their own. Not part of the stable API
    /// (decision 0069).
    #[doc(hidden)]
    #[must_use]
    pub fn for_call(&self) -> Cow<'_, Options> {
        let mut run = self.with_instances(|extension, _| extension.parse_instance());
        if let Some(highlighter) = self.highlighter.as_ref().and_then(|own| own.instance()) {
            run.to_mut().highlighter = Some(highlighter);
        }
        run
    }

    /// These options with `instance`'s answer in the place of each
    /// extension it has one for; borrowed when it has none. `instance`
    /// gets the extension and its option values.
    fn with_instances(
        &self,
        instance: impl Fn(&dyn Extension, &[(String, OptionValue)]) -> Option<Arc<dyn Extension>>,
    ) -> Cow<'_, Options> {
        let mut run = Cow::Borrowed(self);
        if self.extensions.is_empty() {
            return run;
        }
        // Read before any copy is made, so the copies share it: the
        // instances declare what the registered extensions do.
        let prepared = self.prepared();
        for (index, extension) in self.extensions.iter().enumerate() {
            let values = prepared.option_values[index].as_deref().unwrap_or(&[]);
            if let Some(own) = instance(extension.as_ref(), values) {
                debug_assert_eq!(own.name(), extension.name(), "an instance keeps its name");
                run.to_mut().extensions[index] = own;
            }
        }
        run
    }

    /// The option values `extension`'s `begin_parse_with` receives, or
    /// `None` when it declares no options.
    pub(crate) fn resolved_values(
        &self,
        extension: &dyn Extension,
    ) -> Option<Vec<(String, OptionValue)>> {
        let decls = extension.option_decls();
        if decls.is_empty() {
            return None;
        }
        let name = extension.name();
        Some(
            decls
                .into_iter()
                .map(|decl| (decl.name.clone(), self.resolved(name, decl)))
                .collect(),
        )
    }

    /// Whether no extension option values were set on these options.
    #[cfg(any(feature = "native-gfm", feature = "stage1"))]
    pub(crate) fn has_no_extension_options(&self) -> bool {
        self.option_values.is_empty()
    }

    /// Whether these options configure a [`CodeHighlighter`], any
    /// `fills_slots` extension, or any `render_kinds` (`render_kind`) hook.
    /// Not part of the stable API.
    #[cfg(feature = "_incremental-seam")]
    #[doc(hidden)]
    #[must_use]
    pub fn has_custom_render_hooks(&self) -> bool {
        self.highlighter.is_some()
            || !self.prepared().kind_hooks.is_empty()
            || self.extensions.iter().any(|ext| ext.fills_slots())
    }

    /// The registered extensions' declarations, read the first time
    /// they are needed and kept until an extension or option value
    /// changes (decision 0084).
    pub(crate) fn prepared(&self) -> &crate::prepared::Prepared {
        if self.extensions.is_empty() {
            return &crate::prepared::PLAIN;
        }
        self.prepared
            .get_or_init(|| Arc::new(crate::prepared::Prepared::new(self)))
    }
}

impl Clone for Options {
    fn clone(&self) -> Self {
        Options {
            extensions: self.extensions.clone(),
            highlighter: self.highlighter.clone(),
            raw_html: self.raw_html,
            max_nesting: self.max_nesting,
            max_input_bytes: self.max_input_bytes,
            max_highlight_bytes: self.max_highlight_bytes,
            option_values: self.option_values.clone(),
            reference_code_span_memo: self.reference_code_span_memo,
            prepared: self.prepared.clone(),
        }
    }
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options")
            .field(
                "extensions",
                &self
                    .extensions
                    .iter()
                    .map(|e| e.name().to_string())
                    .collect::<Vec<_>>(),
            )
            .field("highlighter", &self.highlighter.is_some())
            .field("raw_html", &self.raw_html)
            .field("max_nesting", &self.max_nesting)
            .field("max_input_bytes", &self.max_input_bytes)
            .field("max_highlight_bytes", &self.max_highlight_bytes)
            .field("option_values", &self.option_values)
            .finish()
    }
}
