//! The renderer looks up an extension node's kind once per node and
//! keeps the kinds it found last by where their names are stored. Every
//! node still renders by its own kind: when names are separate copies
//! of one text, when kinds share a length, and when a document uses
//! more kinds than the renderer keeps at once.

use std::sync::Arc;

use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    CoreNode, ExtNode, Extension, InlineTriggerCtx, KindDecl, Name, Options, OverrideChildren,
    RenderedChild, StreamNode,
};
use zmark_core::parser::parse_with;

/// The kind names, each as a constant.
const KINDS: [&str; 7] = ["k0", "k1", "k2", "k3", "k4", "k5", "k6"];

/// `^N[...]` becomes a node of kind `kN`. The name is the constant
/// when `N` is followed by `s`, and a fresh copy of it otherwise. The
/// even kinds stream; the odd ones render through `render`.
struct Kinds;

impl Extension for Kinds {
    fn name(&self) -> &str {
        "kinds"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        KINDS
            .iter()
            .map(|kind| KindDecl {
                kind: (*kind).to_owned(),
                container: true,
                inline_text: true,
                attrs: Vec::new(),
            })
            .collect()
    }

    fn inline_triggers(&self) -> &[u8] {
        b"^"
    }

    fn stream_kinds(&self) -> Vec<String> {
        ["k0", "k2", "k4", "k6"].map(str::to_owned).to_vec()
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        let rest = ctx.rest_of_line();
        let Some(digit) = rest.get(1).filter(|byte| (b'0'..=b'6').contains(byte)) else {
            return;
        };
        let kind = KINDS[usize::from(digit - b'0')];
        let opened = match &rest[2..] {
            [b's', b'[', ..] => ctx.open_bracket(4, Name::from_static(kind), Vec::new()),
            [b'[', ..] => ctx.open_bracket(3, Name::from(kind.to_owned()), Vec::new()),
            _ => false,
        };
        assert!(opened, "{:?}", String::from_utf8_lossy(rest));
    }

    fn render(&self, node: &ExtNode, children: &[RenderedChild<'_>], out: &mut String) {
        out.push_str(&format!("[{}]", node.kind.as_str()));
        for child in children {
            out.push_str(&child.html);
        }
        out.push_str(&format!("[/{}]", node.kind.as_str()));
    }

    fn render_open(&self, node: StreamNode<'_>, out: &mut String) {
        out.push_str(&format!("<{}>", node.node().kind.as_str()));
    }

    fn render_close(&self, node: StreamNode<'_>, out: &mut String) {
        out.push_str(&format!("</{}>", node.node().kind.as_str()));
    }
}

/// Renders `k5` nodes and emphasis through `render_kind`.
struct Hooks;

impl Extension for Hooks {
    fn name(&self) -> &str {
        "hooks"
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["k5".to_owned(), "emphasis".to_owned()]
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        let (open, close) = match node.kind {
            "k5" => ("{k5}", "{/k5}"),
            "emphasis" => ("<i>", "</i>"),
            _ => return false,
        };
        out.push_str(open);
        while children.render_next(out) {}
        out.push_str(close);
        true
    }
}

/// A small deterministic generator, so a failure repeats.
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }
}

/// Some inline content and the HTML it renders as.
fn content(rng: &mut Lcg, depth: u32) -> (String, String) {
    let mut source = String::new();
    let mut html = String::new();
    for _ in 0..=rng.below(3) {
        if !source.is_empty() {
            source.push(' ');
            html.push(' ');
        }
        match rng.below(if depth == 0 { 2 } else { 4 }) {
            0 => {
                source.push_str("word");
                html.push_str("word");
            }
            1 => {
                source.push_str("*em*");
                html.push_str("<i>em</i>");
            }
            _ => {
                let digit = rng.below(7);
                let kind = KINDS[usize::try_from(digit).unwrap()];
                let (inner_source, inner_html) = content(rng, depth - 1);
                let constant = if rng.below(2) == 0 { "s" } else { "" };
                source.push_str(&format!("^{digit}{constant}[{inner_source}]"));
                let (open, close) = match digit {
                    5 => ("{k5}".to_owned(), "{/k5}".to_owned()),
                    _ if digit % 2 == 0 => (format!("<{kind}>"), format!("</{kind}>")),
                    _ => (format!("[{kind}]"), format!("[/{kind}]")),
                };
                html.push_str(&format!("{open}{inner_html}{close}"));
            }
        }
    }
    (source, html)
}

#[test]
fn every_node_renders_by_its_own_kind() {
    let mut options = Options::new();
    options.extension(Arc::new(Kinds));
    options.extension(Arc::new(Hooks));
    let mut rng = Lcg(7);
    let mut kinds_seen = 0;
    for _ in 0..300 {
        let (source, html) = content(&mut rng, 3);
        kinds_seen += source.matches('^').count();
        let source = format!("{source}\n");
        let rendered = render_with(&parse_with(&source, &options), &options);
        assert_eq!(rendered, format!("<p>{html}</p>\n"), "{source:?}");
    }
    assert!(kinds_seen > 500, "{kinds_seen} extension nodes");
}
