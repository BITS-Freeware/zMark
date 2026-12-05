//! What the writer knows about the extensions a document was parsed
//! with: which built-ins own which node kinds, and which characters text
//! must escape so it cannot open a built-in's syntax when re-parsed.

use std::collections::HashMap;
use std::sync::Arc;
use zmark_core::extension::{Extension, Options};

/// A node kind the writer writes in a built-in extension's own syntax.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Builtin {
    /// `front_matter`: the prologue, copied from its `source` attribute.
    FrontMatter,
    /// `table`, holding `table_row` and `table_cell` nodes.
    Table,
    /// `strikethrough`: `~~…~~`.
    Strikethrough,
    /// `footnote_definition`: `[^label]:` and indented blocks.
    FootnoteDefinition,
    /// `footnote_reference`: `[^label]`, or its literal text when it
    /// resolved to no definition.
    FootnoteReference,
    /// `description_list`, holding items, terms and details.
    DescriptionList,
    /// `math_inline`: `$…$`.
    MathInline,
    /// `math_display`: `$$…$$`.
    MathDisplay,
    /// `mark`: `==…==`.
    Mark,
    /// `wiki_link`: `[[target]]` or `[[target|label]]`.
    WikiLink,
}

/// The built-in node kinds, with the extension that owns each.
const KINDS: &[(&str, &str, Builtin)] = &[
    ("front_matter", "front_matter", Builtin::FrontMatter),
    ("tables", "table", Builtin::Table),
    ("strikethrough", "strikethrough", Builtin::Strikethrough),
    (
        "footnotes",
        "footnote_definition",
        Builtin::FootnoteDefinition,
    ),
    (
        "footnotes",
        "footnote_reference",
        Builtin::FootnoteReference,
    ),
    (
        "description_lists",
        "description_list",
        Builtin::DescriptionList,
    ),
    ("math", "math_inline", Builtin::MathInline),
    ("math", "math_display", Builtin::MathDisplay),
    ("highlight", "mark", Builtin::Mark),
    ("wiki_links", "wiki_link", Builtin::WikiLink),
];

/// The registered extensions, as the writer needs them.
#[derive(Default)]
pub(crate) struct Syntax {
    /// Each registered extension's name, by its index in the options.
    names: Vec<String>,
    /// Each declared node kind's owning extension name.
    kinds: HashMap<String, String>,
    /// The registered autolink extension, which checks that an email
    /// address written bare links again.
    autolink: Option<Arc<dyn Extension>>,
}

impl Syntax {
    /// Reads the registered extensions from `options`.
    pub(crate) fn new(options: &Options) -> Self {
        let mut names = Vec::new();
        let mut kinds = HashMap::new();
        let mut autolink = None;
        for extension in options.extensions() {
            let name = extension.name().to_owned();
            if name == "autolink" {
                autolink = Some(Arc::clone(extension));
            }
            for decl in extension.kinds() {
                kinds.insert(decl.kind, name.clone());
            }
            names.push(name);
        }
        Self {
            names,
            kinds,
            autolink,
        }
    }

    /// The registered autolink extension.
    pub(crate) fn autolink(&self) -> Option<Arc<dyn Extension>> {
        self.autolink.clone()
    }

    /// Whether the built-in called `name` is registered.
    pub(crate) fn has(&self, name: &str) -> bool {
        self.names.iter().any(|n| n == name)
    }

    /// The registered extension name at `index`, the index a claimed
    /// core node records.
    pub(crate) fn name_at(&self, index: usize) -> Option<&str> {
        self.names.get(index).map(String::as_str)
    }

    /// The built-in rule for a node of `kind`, when the built-in that
    /// declares it owns it. A loaded extension may declare a kind with
    /// a built-in kind's name when that built-in is not registered; its
    /// nodes are not the built-in's and get no rule.
    pub(crate) fn builtin(&self, kind: &str) -> Option<Builtin> {
        let owner = self.kinds.get(kind)?;
        KINDS
            .iter()
            .find(|(ext, k, _)| *k == kind && *ext == owner.as_str())
            .map(|(_, _, builtin)| *builtin)
    }

    /// Whether a node of `kind` belongs to an extension the writer has a
    /// rule for, including kinds a built-in rule writes as part of a
    /// larger construct (table rows and cells, description items).
    pub(crate) fn known_kind(&self, kind: &str) -> bool {
        match self.kinds.get(kind) {
            Some(owner) => matches!(
                owner.as_str(),
                "front_matter"
                    | "tables"
                    | "strikethrough"
                    | "footnotes"
                    | "description_lists"
                    | "math"
                    | "highlight"
                    | "wiki_links"
            ),
            None => false,
        }
    }

    /// The characters text must escape for the registered built-ins.
    pub(crate) fn escapes(&self) -> Escapes {
        Escapes {
            tilde: self.has("strikethrough"),
            pipe: self.has("tables"),
            dollar: self.has("math"),
            equals: self.has("highlight"),
            smart: self.has("smart_typography"),
            colon: self.has("description_lists"),
            autolink: self.has("autolink"),
            footnote: self.has("footnotes"),
            ..Escapes::default()
        }
    }
}

/// The characters, beyond the core's, that text escapes so the
/// registered built-ins cannot read syntax into it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Escapes {
    /// Strikethrough: every `~`.
    pub(crate) tilde: bool,
    /// Tables: every `|`, so a line cannot become a row.
    pub(crate) pipe: bool,
    /// Math: every `$`.
    pub(crate) dollar: bool,
    /// Highlight marks: every `=`.
    pub(crate) equals: bool,
    /// Smart typography: straight quotes, and `-` and `.` next to
    /// another of the same, which would become dashes and ellipses.
    pub(crate) smart: bool,
    /// Description lists: a `:` that starts a line.
    pub(crate) colon: bool,
    /// Autolinks: the `.` of a `www.` and the `:` of a `://`.
    pub(crate) autolink: bool,
    /// Footnotes: a `:` right after a `]`, which could complete a
    /// definition's label.
    pub(crate) footnote: bool,
    /// The text is the first child of an emphasis node.
    pub(crate) inner_start: bool,
    /// The text is the last child of an emphasis node.
    pub(crate) inner_end: bool,
    /// The delimiter characters of the extension spans around the text.
    pub(crate) enclosing: Enclosing,
    /// How unpaired extension delimiter characters are written.
    pub(crate) trigger: crate::Trigger,
}

/// The extension spans open around a position, counted by delimiter
/// character: `~` strikethrough, `=` highlight, `$` math. A count, not
/// a list, so text deep inside nested spans copies it in constant time.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Enclosing {
    tilde: u32,
    equals: u32,
    dollar: u32,
}

impl Enclosing {
    fn slot(&mut self, c: char) -> Option<&mut u32> {
        match c {
            '~' => Some(&mut self.tilde),
            '=' => Some(&mut self.equals),
            '$' => Some(&mut self.dollar),
            _ => None,
        }
    }

    /// A span delimited by `c` opens.
    pub(crate) fn push(&mut self, c: char) {
        if let Some(count) = self.slot(c) {
            *count += 1;
        }
    }

    /// The innermost span delimited by `c` closes.
    pub(crate) fn pop(&mut self, c: char) {
        if let Some(count) = self.slot(c) {
            *count = count.saturating_sub(1);
        }
    }

    /// Whether a span delimited by `c` is open.
    pub(crate) fn contains(self, c: char) -> bool {
        match c {
            '~' => self.tilde > 0,
            '=' => self.equals > 0,
            '$' => self.dollar > 0,
            _ => false,
        }
    }
}
