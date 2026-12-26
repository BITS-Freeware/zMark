//! The tier-2 adapter: a loaded WebAssembly component behind the core
//! `Extension` trait.
//!
//! [`WasmExtension`] wraps a loaded [`SandboxExtension`] — the compiled
//! component plus the fuel and memory limits the manifest's `[wasm]`
//! table chose — in the object the parser and renderer drive. Every
//! hook the WIT world (`zmark:extension@1.0.0/hooks`) exposes is
//! routed to a component call: `init` in `begin_parse`,
//! `block-start-look` in `block_start_looks`, `block-start` in
//! `try_start`, `block-continue` in `try_continue`, `block-close` in
//! `close`, `inline-trigger` and `inline-bracket` in their hooks,
//! `post-process` in `post_process`, and `render` in `render`. The
//! trait's hooks the world does not expose — `front_matter_delimiter`,
//! `inline_triggers`, `begin_render`, `document_suffix`,
//! `render_override`, `filters_html`, `html_filter` — keep their
//! neutral defaults, so they decline.
//!
//! # State of one parse or render
//!
//! The component's state is its own instance memory: one component
//! instance serves one parse, or one render, and is dropped after. The
//! registered [`WasmExtension`] runs no document itself. Each parse and
//! each render gets a `WasmExtension` of its own from it
//! (`parse_instance`, `render_instance`), which shares the compiled
//! component and holds that document's component instance, so documents
//! handled at the same time, on several threads or one inside another's
//! render hook, never reach each other's state (decision 0093).
//! Instantiation and `init` run in `begin_parse` for a parse, and at
//! the first `render` call for a render, so rendering a document
//! without the component's kinds costs nothing.
//!
//! # Latched errors
//!
//! A hook call that fails — a trap, fuel exhaustion, the memory limit,
//! a malformed reply, or a component that declines `init` or `render` —
//! drops the component instance, and every later hook of that parse or
//! render declines (returns the neutral result). The first error is
//! kept, on the instance's extension and on the one it was made from,
//! until the host takes it with `take_error`. That is the format's
//! error-surfacing rule for tier 2 in `docs/extensions/format.md`: the
//! error surfaces as a parse problem the host reports, the document
//! still parses, and the extension's effects stop at the failure. The
//! next parse or render starts afresh.
//!
//! # Decision mappings the trait cannot express
//!
//! Three decisions the world allows have no counterpart in the trait's
//! hooks, and the adapter declines them rather than guessing:
//!
//! * `inline-trigger`'s `node` decision (claim a span at the trigger
//!   byte whole): `InlineTriggerCtx` only scans runs and pushes
//!   delimiters — it has no claim API — so a node decision declines
//!   and the trigger byte stays literal text.
//! * `inline-bracket`'s `delimiter` decision: `InlineBracketCtx`
//!   claims whole groups or nothing; a delimiter decision declines and
//!   the group stays literal text.
//! * A decision's `end` offset: the trait's APIs claim the whole
//!   bracket group or the whole scanned run, so a partial claim is not
//!   representable and the offset is ignored.
//!
//! Two more mappings are shaped by the trait where the world leaves
//! the engine's behavior open; both are documented on their hooks:
//! how a start decision opens when the deepest open block is a
//! paragraph (see `try_start`), and how a close decision's HTML
//! becomes the node's rendering (see `close`).

use std::borrow::Cow;
use std::sync::{Arc, Mutex};

use zmark_core::arena::{Arena, NodeId};
use zmark_core::extension::{
    AttrValue, BlockContinueCtx, BlockStartCtx, CloseCtx, ContinueOutcome, ExtNode,
    InlineBracketCtx, InlineTriggerCtx, KindDecl, LookCtx, RenderedChild, Run, StartContainer,
    TreeCtx,
};
use zmark_core::node::Node;

use crate::sandbox::{
    Consume, ContinueDecision, InlineAction, SandboxError, SandboxExtension, SandboxInstance,
};

/// The per-block state a `WasmExtension` frame carries.
///
/// The component keeps the block's state in its own instance memory,
/// so the box only marks the frame as this adapter's: the parser hands
/// it back through `try_continue` and `close`, whose downcasts must
/// succeed for every frame this adapter opened.
struct BlockState;

/// Where one parse or render is with its component instance.
enum Runtime {
    /// Nothing asked for it yet; a render instance's `render` calls
    /// `init` with these option values when it first needs it.
    Waiting(Vec<(String, crate::types::OptionValue)>),
    /// The live component instance.
    Running(Box<SandboxInstance>),
    /// No component to call: the registered extension, which runs no
    /// document, or a run that failed. Every hook declines.
    Off,
}

/// The first error of an extension and the instances made from it,
/// until the host takes it.
type Latch = Arc<Mutex<Option<String>>>;

/// What a registered extension and its instances share.
struct Shared {
    /// The validated manifest: the name, the declared kinds and their
    /// shapes, the options with their defaults, and the `[wasm]`
    /// section (limits, trigger bytes).
    manifest: crate::types::Manifest,
    /// The loaded component and its limits.
    extension: SandboxExtension,
    /// The trigger bytes the engine registers for the component's
    /// `inline-trigger` hook, taken from the manifest's
    /// `[wasm] inline_triggers` at construction.
    triggers: Vec<u8>,
}

/// A tier-2 extension: a WebAssembly component behind the
/// [`zmark_core::extension::Extension`] trait.
///
/// Built from a validated tier-2 manifest and the component binary it
/// names; `crate::package::load` is the normal constructor path.
pub struct WasmExtension {
    /// The manifest and the compiled component.
    shared: Arc<Shared>,
    /// This parse's or render's component instance, behind a mutex for
    /// the `&self` hooks.
    runtime: Mutex<Runtime>,
    /// The latched error, for `take_error`.
    error: Latch,
    /// The latch of the extension this instance was made from; `None`
    /// for the registered extension.
    origin: Option<Latch>,
}

impl WasmExtension {
    /// Builds the adapter for a validated tier-2 manifest and its
    /// loaded component. The caller — `package::load`, or a test
    /// building the pieces directly — has checked the manifest with
    /// `crate::manifest::parse` and the component with
    /// [`SandboxExtension::check`]; the checks are not repeated here.
    #[must_use]
    pub fn new(manifest: crate::types::Manifest, extension: SandboxExtension) -> Self {
        let triggers = manifest
            .wasm
            .as_ref()
            .map(|wasm| wasm.inline_triggers.clone())
            .unwrap_or_default();
        Self {
            shared: Arc::new(Shared {
                manifest,
                extension,
                triggers,
            }),
            runtime: Mutex::new(Runtime::Off),
            error: Latch::default(),
            origin: None,
        }
    }

    /// An extension for one parse or render, which latches its error
    /// here too.
    fn instance(&self, runtime: Runtime) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
            runtime: Mutex::new(runtime),
            error: Latch::default(),
            origin: Some(Arc::clone(&self.error)),
        }
    }

    /// The validated manifest.
    fn manifest(&self) -> &crate::types::Manifest {
        &self.shared.manifest
    }

    /// Locks the runtime. It cannot be poisoned in practice: every
    /// critical section only moves plain data, and a component call
    /// reports failures as returned errors, never as unwinds.
    fn lock(&self) -> std::sync::MutexGuard<'_, Runtime> {
        self.runtime.lock().expect("the runtime mutex stays sound")
    }

    /// Runs one component call against this run's component instance,
    /// starting it when it was waiting for a first call.
    ///
    /// Returns `None` when there is no component to call (an earlier
    /// failure ended it) or the call itself just failed. A failure
    /// latches its message and drops the component instance, so every
    /// later hook of this run declines.
    fn call<T>(
        &self,
        run: impl FnOnce(&mut SandboxInstance) -> Result<T, SandboxError>,
    ) -> Option<T> {
        let mut runtime = self.lock();
        if let Runtime::Waiting(values) = &*runtime {
            *runtime = self.start(values);
        }
        let Runtime::Running(instance) = &mut *runtime else {
            return None;
        };
        match run(instance) {
            Ok(value) => Some(value),
            Err(error) => {
                *runtime = Runtime::Off;
                self.keep(&error.to_string());
                None
            }
        }
    }

    /// Whether the manifest declares this kind. A component may only
    /// answer hooks with kinds it declared, so a foreign name cannot
    /// route another extension's renderer — or an undeclared shape —
    /// against content the component chose.
    fn owns_kind(&self, kind: &str) -> bool {
        self.manifest().kinds.iter().any(|entry| entry.kind == kind)
    }

    /// Latches a protocol violation: the component answered, but with
    /// data the manifest does not allow. The consequence matches a
    /// failed call: the message is kept, the component instance drops,
    /// and the later hooks decline.
    fn latch(&self, message: &str) {
        *self.lock() = Runtime::Off;
        self.keep(message);
    }

    /// Keeps an error for `take_error`, here and on the extension this
    /// instance was made from, unless an earlier one waits there.
    fn keep(&self, message: &str) {
        for latch in std::iter::once(&self.error).chain(&self.origin) {
            latch
                .lock()
                .expect("the error mutex stays sound")
                .get_or_insert_with(|| message.to_owned());
        }
    }

    /// A fresh component instance, initialized with the manifest's
    /// kinds and the option values. Any failure (instantiation, `init`,
    /// a limit hit during either) latches and leaves none.
    fn start(&self, options: &[(String, crate::types::OptionValue)]) -> Runtime {
        match self
            .shared
            .extension
            .instantiate()
            .and_then(|mut instance| {
                instance.init(&self.manifest().kinds, options)?;
                Ok(instance)
            }) {
            Ok(instance) => Runtime::Running(Box::new(instance)),
            Err(error) => {
                self.keep(&error.to_string());
                Runtime::Off
            }
        }
    }
}

impl zmark_core::extension::Extension for WasmExtension {
    fn name(&self) -> &str {
        &self.manifest().extension.name
    }

    fn inline_triggers(&self) -> &[u8] {
        &self.shared.triggers
    }

    fn kinds(&self) -> Vec<KindDecl> {
        self.manifest()
            .kinds
            .iter()
            .map(|entry| KindDecl {
                kind: entry.kind.clone(),
                container: entry.container,
                inline_text: entry.inline_text,
                attrs: entry.attrs.clone(),
            })
            .collect()
    }

    /// Extension blocks hold blocks: the world's `consume` decisions
    /// speak of "the rest of the line … processed inside the block as
    /// usual, typically as its first paragraph", which only a
    /// block-holding block can do. There is no per-kind flag to make
    /// this depend on, so it is a constant.
    fn contains_blocks(&self) -> bool {
        true
    }

    /// An extension for one parse, whose component instance
    /// `begin_parse` starts.
    fn parse_instance(&self) -> Option<Arc<dyn zmark_core::extension::Extension>> {
        Some(Arc::new(self.instance(Runtime::Off)))
    }

    /// An extension for one render, whose component instance starts at
    /// the first `render` call.
    fn render_instance(
        &self,
        values: &[(String, crate::types::OptionValue)],
    ) -> Option<Arc<dyn zmark_core::extension::Extension>> {
        Some(Arc::new(self.instance(Runtime::Waiting(values.to_vec()))))
    }

    /// Starts a parse: a fresh component instance under this
    /// extension's limits, initialized with the manifest's kinds and
    /// option defaults, exactly the state the sandbox's per-parse rule
    /// describes.
    fn begin_parse(&self) {
        let defaults: Vec<(String, crate::types::OptionValue)> = self
            .manifest()
            .options
            .iter()
            .map(|(name, decl)| (name.clone(), decl.default.clone()))
            .collect();
        self.begin_parse_with(&defaults);
    }

    /// The manifest's `[options.*]` declarations, so the host can set
    /// their values on the parse options.
    fn option_decls(&self) -> Vec<zmark_core::extension::OptionDecl> {
        crate::compile::option_decls(self.manifest())
    }

    /// [`begin_parse`](zmark_core::extension::Extension::begin_parse) with the option values the
    /// host set: the component's `init` receives them in place of the
    /// manifest's defaults.
    fn begin_parse_with(&self, values: &[(String, crate::types::OptionValue)]) {
        *self.lock() = self.start(values);
    }

    /// The class the manifest's `[wasm] incremental` declares; a full
    /// parse by default.
    fn incremental(&self) -> zmark_core::extension::Incremental {
        self.manifest()
            .wasm
            .as_ref()
            .map_or(zmark_core::extension::Incremental::FullParse, |wasm| {
                wasm.incremental
            })
    }

    /// The latched error, if one has occurred: returned and taken. The
    /// next call returns `None` until a new error is latched.
    fn take_error(&self) -> Option<String> {
        self.error
            .lock()
            .expect("the error mutex stays sound")
            .take()
    }

    /// The pure `block-start-look` call: whether the component would
    /// start a block on this line. An error latches and declines
    /// (`false`).
    fn block_start_looks(&self, ctx: &LookCtx<'_, '_>) -> bool {
        let line = lossy(ctx.line);
        let column = u32::try_from(ctx.column).unwrap_or(u32::MAX);
        self.call(|instance| instance.block_start_look(&line, ctx.indented, column))
            .is_some_and(|looked| looked)
    }

    /// The `block-start` call, with the decision mapped onto the
    /// context's opening APIs:
    ///
    /// * `whole-line` opens with `open_extension`, which consumes the
    ///   whole line.
    /// * `columns(n)` and `rest` move the cursor with `seek_content` —
    ///   to the content, then `n` bytes past it — and open with
    ///   `open_extension_keep_rest`, leaving the rest of the line for
    ///   the parser to add as the block's first paragraph. The world
    ///   counts `columns` from the same position the context's
    ///   `column` names; for the ASCII markers the format's block
    ///   starts are, columns and bytes coincide.
    ///
    /// The world's `container-kind` is passed through: `none` for the
    /// document and plain containers, `"paragraph"` for an open
    /// paragraph, the open block's kind for an extension block. When
    /// the deepest open block is a paragraph, the adapter opens rather
    /// than converts — `open_extension` interrupts the paragraph, and
    /// its text survives as its own paragraph node in front of the new
    /// block, which preserves the text without adopting the
    /// table-specific pre-paragraph rules `convert_paragraph` exists
    /// for. The decision's attributes are set on the opened node, in
    /// the decision's order.
    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        let container = ctx.container();
        let container_kind = match &container {
            StartContainer::Container => None,
            StartContainer::Paragraph => Some(String::from("paragraph")),
            StartContainer::Extension(_) => {
                let open = ctx.open_node();
                open.and_then(|node| match ctx.arena().kind(node) {
                    Node::Extension(ext) => Some(ext.kind.to_string()),
                    _ => None,
                })
            }
            // A kind of place a later version adds: the component's
            // hook has no name for it, so the extension declines.
            _ => return,
        };
        let line = lossy(ctx.line());
        let indented = ctx.indented();
        let column = u32::try_from(ctx.column()).unwrap_or(u32::MAX);
        let Some(Some(start)) = self.call(|instance| {
            instance.block_start(&line, indented, column, container_kind.as_deref())
        }) else {
            return;
        };
        if !self.owns_kind(&start.kind) {
            self.latch(&format!(
                "extension `{}` answered block-start with the undeclared kind `{}`",
                self.manifest().extension.name,
                start.kind
            ));
            return;
        }
        let state: Box<dyn std::any::Any + Send> = Box::new(BlockState);
        let node = match start.consume {
            Consume::WholeLine => ctx.open_extension(start.kind, state),
            Consume::Columns(n) => {
                ctx.seek_content(usize::try_from(n).unwrap_or(usize::MAX));
                ctx.open_extension_keep_rest(start.kind, state)
            }
            Consume::Rest => {
                ctx.seek_content(0);
                ctx.open_extension_keep_rest(start.kind, state)
            }
        };
        set_node_attrs(ctx.arena(), node, start.attrs);
    }

    /// The `block-continue` call, with the decision mapped onto the
    /// cursor: `keep` consumes the line as its `consume` names —
    /// `whole-line` consumes every remaining column, `columns(n)`
    /// consumes `n` columns from the position the container prefixes
    /// left — the same position the world counts from — and `rest`
    /// consumes nothing, so the whole line becomes the block's content;
    /// `close-line` closes the block and consumes the line whole;
    /// `none` closes the block and leaves the line free to start other
    /// blocks.
    ///
    /// `blank` is the world's "nothing but spaces remains after the
    /// container prefixes": the context's `line` already starts at the
    /// first non-space byte, so it is empty exactly then. `indented`
    /// is the context's indent reaching four columns.
    ///
    /// The state box only marks the frame — the component keeps the
    /// block's state in its own instance memory — so it is not read.
    fn try_continue(&self, ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        let blank = ctx.line().is_empty();
        let indented = ctx.indent() >= 4;
        let line = lossy(ctx.line());
        let column = u32::try_from(ctx.column()).unwrap_or(u32::MAX);
        let Some(Some(decision)) =
            self.call(|instance| instance.block_continue(&line, indented, column, blank))
        else {
            return ContinueOutcome::Close;
        };
        match decision {
            ContinueDecision::Keep(consume) => {
                match consume {
                    Consume::WholeLine => ctx.consume_cols(usize::MAX),
                    Consume::Columns(n) => {
                        ctx.consume_cols(usize::try_from(n).unwrap_or(usize::MAX))
                    }
                    Consume::Rest => {}
                }
                ContinueOutcome::Continue
            }
            ContinueDecision::CloseLine => ContinueOutcome::CloseAndConsume,
        }
    }

    /// The `block-close` call. When the component returns HTML, the
    /// world says the engine uses it as the node's whole rendering —
    /// the component owns the block's output and the engine's children
    /// render nowhere. The adapter realizes that by converting the
    /// node to a raw HTML block holding the returned HTML (newline-
    /// terminated, like every HTML block literal), dropping the
    /// children from the rendering. `none` keeps the node, and its
    /// children render through the usual renderer, the way a plain
    /// container does.
    fn close(&self, state: &mut dyn std::any::Any, ctx: &mut CloseCtx<'_, '_>) {
        // The state box only marks the frame as this adapter's; the
        // component's own state lived in the instance, which the
        // parser has just finished with.
        if state.downcast_mut::<BlockState>().is_none() {
            return;
        }
        let Some(Some(rendered)) = self.call(|instance| instance.block_close()) else {
            return;
        };
        let mut literal = rendered.html;
        if !literal.ends_with('\n') {
            literal.push('\n');
        }
        let kids = ctx.arena.take_children(ctx.node);
        ctx.arena.release_subtrees(&kids);
        ctx.arena.set_kind(
            ctx.node,
            Node::HtmlBlock(Box::new(zmark_core::node::HtmlBlockData {
                kind: 7,
                literal: Cow::Owned(literal),
            })),
        );
    }

    /// The `inline-trigger` call. The engine only reaches it for the
    /// bytes the manifest's `[wasm] inline_triggers` registers, which
    /// the adapter hands the engine at load. The line is the prefix
    /// before the cursor joined with the rest of the line, and `pos`
    /// is the prefix's length; of a line longer than
    /// `TRIGGER_CONTEXT` bytes on either side, the component gets
    /// that much of it, so a long line of trigger bytes costs a bounded
    /// copy for each rather than its whole length. A `delimiter` decision scans the run
    /// at the cursor and tags it with the decision's kind, the way a
    /// tier-1 span's delimiter works; `literal` leaves the byte as
    /// text; `node` declines, as the trait has no claim API here — a
    /// component that wants to claim a span whole uses the
    /// `inline-bracket` hook instead, whose claims carry `end`.
    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        let line = ctx.line();
        let (line, pos) = around(line.text, line.column, TRIGGER_CONTEXT);
        let pos = u32::try_from(pos).unwrap_or(u32::MAX);
        let Some(Some(InlineAction::Delimiter { kind, .. })) =
            self.call(|instance| instance.inline_trigger(line, pos))
        else {
            // `literal`, `node`, a declined call, or an error: the
            // trigger byte stays literal text.
            return;
        };
        if !self.owns_kind(&kind) {
            self.latch(&format!(
                "extension `{}` answered inline-trigger with the undeclared kind `{kind}`",
                self.manifest().extension.name
            ));
            return;
        }
        let run: Run = ctx.scan_run();
        ctx.push_delim(&run, &kind);
    }

    /// The `inline-bracket` call for `[`…`]` groups that matched no
    /// link. Only a group whose first node is plain text is decided
    /// on — that is when the world's `content` exists — and the check
    /// reads only the group's first node, so bracket-heavy input stays
    /// cheap. A `node` decision claims the whole group (the trait's
    /// claim has no `end` to stop early at); `literal` and
    /// `delimiter` leave the group as text.
    fn inline_bracket(&self, ctx: &mut InlineBracketCtx<'_, '_, '_, '_>) {
        let action = match ctx.content_starts_with(b"") {
            true => ctx
                .content()
                .and_then(|content| self.call(|instance| instance.inline_bracket(content))),
            false => None,
        };
        let Some(Some(InlineAction::Node { kind, attrs, end })) = action else {
            return;
        };
        if !self.owns_kind(&kind) {
            self.latch(&format!(
                "extension `{}` answered inline-bracket with the undeclared kind `{kind}`",
                self.manifest().extension.name
            ));
            return;
        }
        let attrs = attrs
            .into_iter()
            .map(|(name, value)| (name.into(), AttrValue::Str(value)))
            .collect();
        // The world's node decision keeps the group's content as the
        // node's inline children, up to the decision's `end`.
        ctx.claim_with_content(kind, attrs, end as usize);
    }

    /// The `post-process` pass: the component rewrites one text node's
    /// contents, the way a tier-1 replacement does. The walk covers
    /// every `Text` node — code blocks and raw HTML hold their text in
    /// node data rather than text children, and code spans do not
    /// exist yet at this pass — so text inside them is never offered,
    /// as the world asks. An error latches and ends the walk; every
    /// later call declines anyway.
    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        // Track a per-document allowance derived strictly from the original
        // source length and grant proportional byte credit only for text
        // nodes whose bytes still match their original source slice. Text
        // rewritten or expanded by an earlier post-processing extension
        // receives zero proportional credit.
        let mut remaining_source_bytes = ctx.source.len();
        let mut stack: Vec<NodeId> = vec![ctx.root];
        while let Some(id) = stack.pop() {
            let (text, credit_bytes) = match ctx.arena.kind(id) {
                Node::Text(text) => {
                    let span = ctx.arena.span(id);
                    let credit = if ctx.source.get(span.start..span.end) == Some(text.as_ref()) {
                        let granted = text.len().min(remaining_source_bytes);
                        remaining_source_bytes -= granted;
                        granted
                    } else {
                        0
                    };
                    (text.to_string(), credit)
                }
                _ => {
                    stack.extend(ctx.arena.children(id).iter().copied().rev());
                    continue;
                }
            };
            let Some(rewritten) =
                self.call(|instance| instance.post_process_with_credit(&text, credit_bytes))
            else {
                return;
            };
            if rewritten != text {
                ctx.arena.set_kind(id, Node::Text(Cow::Owned(rewritten)));
            }
            stack.extend(ctx.arena.children(id).iter().copied().rev());
        }
    }

    /// The `render` call: the component renders the node's whole
    /// output from the kind, the attributes (their values in the
    /// world's string form, as `attr_string` describes) and the
    /// children's rendered HTML. An error latches and renders nothing,
    /// the neutral result.
    fn render(&self, node: &ExtNode, children: &[RenderedChild<'_>], out: &mut String) {
        let attrs: Vec<(String, String)> = node
            .attrs
            .iter()
            .map(|(name, value)| (name.to_string(), attr_string(value)))
            .collect();
        let children_html: String = children.iter().map(|child| child.html.as_str()).collect();
        if let Some(html) =
            self.call(|instance| instance.render(&node.kind, &attrs, &children_html))
        {
            out.push_str(&html);
        }
    }
}

/// How many bytes of the line before the trigger byte, and from it on,
/// the component's `inline-trigger` hook sees at most.
const TRIGGER_CONTEXT: usize = 4096;

/// At most `reach` bytes of `line` on each side of `at`, cut at
/// character boundaries, and where `at` falls in them.
fn around(line: &str, at: usize, reach: usize) -> (&str, usize) {
    let mut start = at.saturating_sub(reach);
    while !line.is_char_boundary(start) {
        start += 1;
    }
    let mut end = at.saturating_add(reach).min(line.len());
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    (&line[start..end], at - start)
}

/// A node attribute's value in the world's string form: a string value
/// passes through; the typed values render as their Rust display, the
/// way the declarative tier's templates interpolate an `{attr}`.
fn attr_string(value: &AttrValue) -> String {
    match value {
        AttrValue::Str(text) => text.clone(),
        AttrValue::Int(number) => number.to_string(),
        AttrValue::Bool(flag) => flag.to_string(),
    }
}

/// The line's bytes as the string the component sees. The parser cuts
/// `line` at ASCII bytes — the scanner positions — so the slice is
/// valid UTF-8 and the lossy conversion borrows; a component never
/// sees invalid text because of the engine.
fn lossy(line: &[u8]) -> Cow<'_, str> {
    String::from_utf8_lossy(line)
}

/// Sets a start decision's attributes on the freshly opened extension
/// node. The node was created with empty attributes, so the decision's
/// list becomes the node's list, in the decision's order.
fn set_node_attrs(arena: &mut Arena<'_>, node: NodeId, attrs: Vec<(String, String)>) {
    if attrs.is_empty() {
        return;
    }
    let mut ext = match arena.kind(node) {
        Node::Extension(ext) => ext.clone(),
        _ => return,
    };
    ext.attrs = attrs
        .into_iter()
        .map(|(name, value)| (name.into(), AttrValue::Str(value)))
        .collect();
    arena.set_kind(node, Node::Extension(ext));
}
