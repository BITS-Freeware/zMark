//! The leaf blocks the inline parser lists for the extensions' text
//! marks (decision 0085): every text node that holds a mark byte lies
//! in a listed block, and the list is withheld wherever the parse
//! cannot vouch for that.

use std::borrow::Cow;
use std::sync::{Arc, Mutex};
use zmark_core::arena::{Arena, NodeId};
use zmark_core::extension::{
    BlockStartCtx, CloseCtx, Extension, InlineTriggerCtx, KindDecl, Options, TreeCtx,
};
use zmark_core::node::Node;
use zmark_core::parser::parse_with;
use zmark_core::span::Span;

const SPEC: &str = include_str!("../../../spec/spec.txt");

/// What one pass saw: the listed leaves, or `None`, and the text nodes
/// holding a mark byte that no listed leaf holds.
#[derive(Debug)]
struct Seen {
    listed: Option<Vec<NodeId>>,
    outside: Vec<String>,
}

/// Declares `bytes` as marks and records what its pass sees.
struct Marks {
    bytes: &'static [u8],
    seen: Mutex<Vec<Seen>>,
}

impl Marks {
    fn new(bytes: &'static [u8]) -> Arc<Self> {
        Arc::new(Marks {
            bytes,
            seen: Mutex::new(Vec::new()),
        })
    }

    fn take(&self) -> Seen {
        self.seen
            .lock()
            .expect("the record is never poisoned")
            .pop()
            .expect("the pass ran")
    }
}

/// Whether `id` or a node above it is one of `leaves`.
fn under(arena: &Arena<'_>, mut id: NodeId, leaves: &[NodeId]) -> bool {
    loop {
        if leaves.contains(&id) {
            return true;
        }
        match arena.parent(id) {
            Some(parent) => id = parent,
            None => return false,
        }
    }
}

impl Extension for Marks {
    fn name(&self) -> &str {
        "marks"
    }

    fn text_marks(&self) -> &[u8] {
        self.bytes
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        let listed = ctx.marked_leaves().map(<[NodeId]>::to_vec);
        let mut outside = Vec::new();
        let mut stack = vec![ctx.root];
        while let Some(id) = stack.pop() {
            if let Node::Text(text) = ctx.arena.kind(id) {
                let marked = text.bytes().any(|byte| self.bytes.contains(&byte));
                if marked && !under(ctx.arena, id, listed.as_deref().unwrap_or_default()) {
                    outside.push(text.to_string());
                }
            }
            stack.extend_from_slice(ctx.arena.children(id));
        }
        self.seen
            .lock()
            .expect("the record is never poisoned")
            .push(Seen { listed, outside });
    }
}

fn options(extensions: Vec<Arc<dyn Extension>>) -> Options {
    let mut options = Options::new();
    for extension in extensions {
        options.extension(extension);
    }
    options
}

/// The ways text comes to hold a byte other than a text run reading
/// past it: escapes, references, autolinks, a run's first byte after
/// a construct, and bytes inside constructs that are not text.
const EDGES: &[&str] = &[
    "alice@example.com\n",
    "*a*@b\n",
    "a&#64;b and &commat;\n",
    "a\\@b\n",
    "<alice@example.com> and <http://a@b>\n",
    "`a@b` code\n",
    "[link](mailto:a@b \"t@\")\n",
    "![a@b](c) and [x@y][]\n\n[x@y]: /u\n",
    "<span title=\"a@b\">x</span>\n",
    "# head@ing\n\nsetext@\n---\n",
    "> quoted@\n>\n> - item@\n",
    "    code@block\n\n```\nfence@\n```\n",
    "trailing@  \nhard\\\nbreak@\n",
    "@\n\n@@\n\n_@_\n",
];

#[test]
fn every_text_holding_a_mark_lies_in_a_listed_leaf() {
    let mut sources: Vec<String> = zmark_spec_harness::parse(SPEC)
        .expect("the vendored spec parses")
        .into_iter()
        .map(|example| example.markdown)
        .collect();
    sources.extend(EDGES.iter().map(|edge| (*edge).to_owned()));
    // A rare mark, the ones the edge cases use, and common letters
    // and punctuation, so every way of starting or ending a text run
    // meets a mark somewhere.
    for bytes in [
        b"@".as_slice(),
        b"e",
        b"a",
        b".",
        b"-",
        b"\"",
        b"/",
        b"#",
        b" ",
    ] {
        let marks = Marks::new(bytes);
        let options = options(vec![marks.clone()]);
        for source in &sources {
            let _ = parse_with(source, &options);
            let seen = marks.take();
            assert!(
                seen.listed.is_some(),
                "a core parse vouches for its marks: {source:?}"
            );
            assert!(
                seen.outside.is_empty(),
                "marks {:?}: texts {:?} lie outside every listed leaf of {source:?}",
                String::from_utf8_lossy(bytes),
                seen.outside
            );
        }
    }
}

#[test]
fn only_the_leaves_whose_text_holds_a_mark_are_listed() {
    let marks = Marks::new(b"@");
    let options = options(vec![marks.clone()]);
    let doc = parse_with(
        "plain\n\nwith @ sign\n\n# head@ing\n\n> plain too\n\n`a@b`\n",
        &options,
    );
    let listed = marks.take().listed.expect("vouched");
    let kinds: Vec<&Node<'_>> = listed.iter().map(|&id| doc.arena.kind(id)).collect();
    // The second paragraph and the heading; the `@` in the code span
    // is in no text node.
    assert_eq!(listed.len(), 2, "{kinds:?}");
    assert!(matches!(kinds[0], Node::Paragraph));
    assert!(matches!(kinds[1], Node::Heading(_)));
    // In document order.
    let starts: Vec<usize> = listed.iter().map(|&id| doc.arena.span(id).start).collect();
    assert!(
        starts.windows(2).all(|pair| pair[0] < pair[1]),
        "{starts:?}"
    );

    let _ = parse_with("no marks here\n\n- nor here\n", &options);
    assert_eq!(marks.take().listed, Some(Vec::new()));
}

/// Triggers on `%`: `%t` emits the text `at@`, `%l` links the next
/// two bytes, `%q` makes a quote whose texts hold an `@`.
struct Emitter;

impl Extension for Emitter {
    fn name(&self) -> &str {
        "emitter"
    }

    fn inline_triggers(&self) -> &[u8] {
        b"%"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        match ctx.rest_of_line().get(1) {
            Some(b't') => ctx.emit_text(2, "at@".to_owned()),
            Some(b'l') => ctx.emit_link(0, 4, "/u".to_owned()),
            Some(b'q') => {
                let run = ctx.scan_one();
                ctx.push_quote(&run, "«@", "@»", "@");
            }
            _ => {}
        }
    }
}

#[test]
fn text_a_trigger_makes_is_marked() {
    for source in ["a %t b\n", "a %l@b c\n", "a %qx\n", "%q\n"] {
        let marks = Marks::new(b"@");
        let options = options(vec![Arc::new(Emitter), marks.clone()]);
        let _ = parse_with(source, &options);
        let seen = marks.take();
        assert_eq!(
            seen.listed.as_ref().map(Vec::len),
            Some(1),
            "{source:?}: {seen:?}"
        );
        assert!(seen.outside.is_empty(), "{source:?}: {seen:?}");
    }
}

#[test]
fn a_mark_the_inline_parser_cannot_note_withholds_the_list() {
    // A trigger byte is the hook's to read, a special character its
    // handler's, and only ASCII bytes are noted.
    type Case = (&'static [u8], Vec<Arc<dyn Extension>>);
    let cases: [Case; 3] = [
        (b"%", vec![Arc::new(Emitter)]),
        (b"*", Vec::new()),
        (&[0xC3], Vec::new()),
    ];
    for (bytes, mut extensions) in cases {
        let marks = Marks::new(bytes);
        extensions.push(marks.clone());
        let _ = parse_with("a %t * \u{e9}\n", &options(extensions));
        assert!(marks.take().listed.is_none(), "{bytes:?}");
    }
}

#[test]
fn without_declared_marks_no_list_is_offered() {
    let marks = Marks::new(b"");
    let _ = parse_with("alice@example.com\n", &options(vec![marks.clone()]));
    assert!(marks.take().listed.is_none());
}

/// A pass that writes to the tree, or with `write` false only reads it.
struct Pass {
    write: bool,
}

impl Extension for Pass {
    fn name(&self) -> &str {
        if self.write { "writer" } else { "reader" }
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        if self.write {
            // Moves the last block to the front: a text could move out
            // of its leaf as easily.
            let mut kids = ctx.arena.children(ctx.root).to_vec();
            kids.rotate_right(1);
            ctx.arena.set_children(ctx.root, kids);
        } else {
            let _ = ctx.arena.children(ctx.root).len();
        }
    }
}

#[test]
fn an_earlier_pass_that_changes_the_tree_withholds_the_list() {
    let source = "a@b\n\nc\n";
    let marks = Marks::new(b"@");
    let _ = parse_with(
        source,
        &options(vec![Arc::new(Pass { write: false }), marks.clone()]),
    );
    assert_eq!(marks.take().listed.map(|listed| listed.len()), Some(1));

    let marks = Marks::new(b"@");
    let _ = parse_with(
        source,
        &options(vec![Arc::new(Pass { write: true }), marks.clone()]),
    );
    assert!(marks.take().listed.is_none());

    // A pass after the marks' own sees them: only earlier ones count.
    let marks = Marks::new(b"@");
    let _ = parse_with(
        source,
        &options(vec![marks.clone(), Arc::new(Pass { write: true })]),
    );
    assert!(marks.take().listed.is_some());
}

/// Opens a block at a `%%` line and gives it one text child, `text`,
/// from its close hook; with `inline` its kind is inline text, which
/// the inline parser reads like a paragraph's.
struct Hooked {
    inline: bool,
    text: &'static str,
}

impl Extension for Hooked {
    fn name(&self) -> &str {
        "hooked"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        vec![KindDecl {
            kind: "hooked".to_owned(),
            container: true,
            inline_text: self.inline,
            attrs: Vec::new(),
        }]
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        if ctx.line() == b"%%" {
            ctx.open_extension("hooked".to_owned(), Box::new(()));
        }
    }

    fn close(&self, _state: &mut dyn std::any::Any, ctx: &mut CloseCtx<'_, '_>) {
        let text = ctx.arena.alloc(
            Node::Text(Cow::Borrowed(self.text)),
            Span::empty(ctx.start_offset),
        );
        ctx.arena.push_child(ctx.node, text);
    }
}

#[test]
fn a_hook_text_with_a_mark_outside_every_leaf_withholds_the_list() {
    let source = "a@b\n\n%%\n";
    let run = |inline: bool, text: &'static str| {
        let marks = Marks::new(b"@");
        let _ = parse_with(
            source,
            &options(vec![Arc::new(Hooked { inline, text }), marks.clone()]),
        );
        marks.take()
    };
    // Outside every leaf: no list when the text holds a mark.
    assert!(run(false, "x@y").listed.is_none());
    assert_eq!(run(false, "xy").listed.map(|listed| listed.len()), Some(1));
    // A block of inline text is a leaf: the parser reads the hook's
    // text and lists the block.
    let seen = run(true, "x@y");
    assert_eq!(seen.listed.map(|listed| listed.len()), Some(2));
    assert!(seen.outside.is_empty());
}

#[test]
fn a_pass_a_driver_runs_itself_gets_no_list() {
    let options = Options::new();
    let mut doc = parse_with("a@b\n", &options);
    let mut problems = Vec::new();
    let root = doc.root;
    let ctx = TreeCtx::new(&mut doc.arena, root, "a@b\n", &options, &mut problems);
    assert!(ctx.marked_leaves().is_none());
}
