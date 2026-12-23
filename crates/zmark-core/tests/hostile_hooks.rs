//! An extension's hooks may make any calls, with any arguments, on any
//! document: the parse must not panic, and must leave a tree whose spans
//! lie in the source. A loaded or host extension is code the engine did
//! not write, and only its own output may suffer from what it asks for.

use std::sync::Arc;

use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    BlockContinueCtx, BlockStartCtx, CloseCtx, ContinueOutcome, ExtNode, Extension,
    InlineBracketCtx, InlineTriggerCtx, KindDecl, LookCtx, Options, RenderedChild,
};
use zmark_core::parser::parse_with;

/// A small generator: xorshift, seeded for each decision from what the
/// hook sees, so that a document always gets the same answers.
struct Rng(u64);

impl Rng {
    fn new(seed: u64, at: usize, text: &[u8]) -> Rng {
        let mut hash = seed ^ (at as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        for &byte in text {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
        Rng(hash | 1)
    }

    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % bound
    }

    /// Mostly a small number, now and then one no text reaches.
    fn amount(&mut self) -> usize {
        match self.below(12) {
            0 => usize::MAX,
            1 => usize::MAX / 2,
            2 => 1_000,
            _ => self.below(9),
        }
    }

    fn text(&mut self) -> String {
        ["", "x", "é", "long text", "*", "]", "a\nb"][self.below(7)].to_owned()
    }
}

/// Makes whatever calls its seed picks.
struct Hostile {
    seed: u64,
    blocks: bool,
}

impl Extension for Hostile {
    fn name(&self) -> &'static str {
        "hostile"
    }

    fn kinds(&self) -> Vec<KindDecl> {
        ["inline", "block"]
            .iter()
            .map(|kind| KindDecl {
                kind: (*kind).to_owned(),
                container: true,
                inline_text: *kind == "inline",
                attrs: Vec::new(),
            })
            .collect()
    }

    fn inline_triggers(&self) -> &[u8] {
        b"%*[]a"
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        let mut rng = Rng::new(self.seed, ctx.position(), ctx.line().text.as_bytes());
        for _ in 0..rng.below(4) {
            match rng.below(9) {
                0 => ctx.unput(rng.amount()),
                1 => {
                    let (back, take) = (rng.amount(), rng.amount());
                    ctx.emit_link(back, take, rng.text());
                }
                2 => ctx.emit_text(rng.amount(), rng.text()),
                3 => ctx.emit_node(rng.amount(), "inline", Vec::new()),
                4 => {
                    let run = if rng.below(2) == 0 {
                        ctx.scan_run()
                    } else {
                        ctx.scan_one()
                    };
                    // One push for each scan is the documented contract.
                    if rng.below(3) > 0 {
                        ctx.push_delim(&run, "inline");
                    }
                }
                5 => {
                    let run = ctx.scan_run();
                    ctx.push_quote(&run, "<<", "", "'");
                }
                6 => {
                    let _ = ctx.open_bracket(rng.amount(), "inline", Vec::new());
                }
                7 => {
                    let open = rng.amount();
                    let _ = ctx.literal_span(open, rng.below(2) == 0, rng.below(2) == 0);
                }
                _ => {
                    let _ = (ctx.byte(), ctx.preceding(), ctx.rest_of_line());
                    let _ = (ctx.line_prefix(), ctx.in_bracket());
                }
            }
        }
    }

    fn inline_bracket(&self, ctx: &mut InlineBracketCtx<'_, '_, '_, '_>) {
        let mut rng = Rng::new(self.seed, ctx.opener_position(), b"bracket");
        for _ in 0..rng.below(3) {
            match rng.below(3) {
                0 => ctx.claim("inline", Vec::new()),
                1 => ctx.claim_with_content("inline", Vec::new(), rng.amount()),
                _ => {
                    let _ = ctx.content();
                }
            }
        }
    }

    fn contains_blocks(&self) -> bool {
        self.blocks
    }

    fn block_start_looks(&self, ctx: &LookCtx<'_, '_>) -> bool {
        Rng::new(self.seed, ctx.column, ctx.line).below(3) == 0
    }

    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        let mut rng = Rng::new(self.seed, ctx.line_offset(), ctx.line());
        for _ in 0..rng.below(3) {
            match rng.below(8) {
                0 => {
                    ctx.open_extension("block", Box::new(()));
                }
                1 => {
                    ctx.open_extension_keep_rest("block", Box::new(()));
                }
                2 if ctx.paragraph_text().is_some() => {
                    ctx.convert_paragraph("block", rng.amount(), Box::new(()));
                }
                3 => ctx.consume(rng.amount()),
                4 => ctx.seek_content(rng.amount()),
                5 => ctx.absorb_line(),
                6 => ctx.visit_paragraph(),
                _ => {
                    let _ = ctx.paragraph_span(rng.amount(), rng.amount());
                    let _ = (ctx.source_line(), ctx.line_source_offsets());
                }
            }
        }
    }

    fn try_continue(&self, ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        let mut rng = Rng::new(self.seed, ctx.column(), ctx.line());
        if rng.below(2) == 0 {
            ctx.consume_cols(rng.amount());
        }
        match rng.below(4) {
            0 => ContinueOutcome::Close,
            1 => ContinueOutcome::CloseAndConsume,
            _ => ContinueOutcome::Continue,
        }
    }

    fn close(&self, _state: &mut dyn std::any::Any, _ctx: &mut CloseCtx<'_, '_>) {}

    fn render(&self, _node: &ExtNode, children: &[RenderedChild<'_>], out: &mut String) {
        out.push('{');
        for child in children {
            out.push_str(&child.html);
        }
        out.push('}');
    }
}

const TOKENS: &[&str] = &[
    "a", "%", "*", "**", "_", "[", "]", "](u)", "![", "é", "\u{a0}", "`", "<b>", "&amp;", "\\",
    " ", "\n", "\n\n", "\t", "> ", "- ", "1. ", "    ", "```\n", "# ", "\r\n", "\0", "~",
    "[a]: b\n",
];

fn source(rng: &mut Rng) -> String {
    (0..=rng.below(24))
        .map(|_| TOKENS[rng.below(TOKENS.len())])
        .collect()
}

#[test]
fn no_hook_call_panics_the_parse() {
    for round in 0..20_000_u64 {
        let mut rng = Rng::new(round, 0, b"document");
        let source = source(&mut rng);
        let mut options = Options::new();
        options.extension(Arc::new(Hostile {
            seed: round.wrapping_mul(0x5851_f42d_4c95_7f2d),
            blocks: round % 2 == 0,
        }));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let document = parse_with(&source, &options);
            for id in document.arena.iter() {
                let span = document.arena.span(id);
                assert!(
                    span.start <= span.end && span.end <= source.len(),
                    "span {span:?} of {}",
                    source.len()
                );
            }
            let _ = render_with(&document, &options);
            let _ = zmark_core::to_html(&source, &options);
        }));
        assert!(result.is_ok(), "round {round}: {source:?}");
    }
}
