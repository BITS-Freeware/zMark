//! Tier-3 host extensions: extensions a binding supplies as callbacks.
//!
//! The extension format's third tier has no WebAssembly component: the
//! same manifest and spec describe the extension, but its behavior
//! lives in the host process, supplied through the binding's language
//! (see `docs/extensions/format.md` and decision 0035). This module is
//! the engine side of that contract, and it carries two surfaces that
//! build the same object:
//!
//! * [`ZMarkHostVTable`] — a `#[repr(C)]` table of function pointers and
//!   declared data. This is the surface Swift speaks, through the C
//!   ABI, and the shape the checked-in header exposes.
//! * [`HostHooks`] — boxed closures. This is the surface the other
//!   bindings use: Python builds one from a Python object, the wasm
//!   binding from JavaScript functions, and neither writes a line of
//!   `unsafe`.
//!
//! Both go through [`HostExtension::from_vtable`] and
//! [`HostExtension::from_hooks`], which validate the declared data the
//! same way the loader validates a tier-2 manifest — name and kind
//! patterns, attribute-name patterns, trigger bytes — and then hand
//! the resulting [`Extension`] to `Options::enable_host`.
//!
//! # The vocabulary
//!
//! The hooks are the tier-2 WIT vocabulary plus `render_override`,
//! which the WIT world does not expose but the trait does and M7
//! requires. Two shapes go beyond tier 2's WIT, both documented in
//! decision 0035: a `claim` consume on `block-start` — the task-list
//! pattern, where the hook marks a core node the parser already
//! opened and opens no block, which is the tier-3 route to
//! `render_override` — and typed attribute values, where a decision's
//! attributes carry a tag per value instead of tier-2's strings-only
//! form.
//!
//! # Call contract
//!
//! * Every byte buffer the engine passes a hook is borrowed for the
//!   duration of the call only; every buffer a hook hands back is read
//!   before the call returns; a callback never keeps engine memory.
//! * The host owns the context pointer: it must stay valid for every
//!   call, and [`ZMarkHostVTable::free_ctx`] runs when the last engine-side
//!   reference to the extension drops.
//! * Hook return values: `1` means the out-argument was written or
//!   the answer is yes, `0` means decline or no, a negative value
//!   reports failure.
//! * A hook that fails — a negative return, a malformed decision, an
//!   undeclared kind, or a panic — ends the extension's part in that
//!   parse or render: every later hook of it declines, and the error is
//!   latched for `Extension::take_error`, the first one winning. The
//!   next parse or render starts afresh. That is the format's
//!   error-surfacing rule, shared with tier 2.
//! * One extension may serve several documents at once: on several
//!   threads, when the host parses or renders on several, and one
//!   inside another, when a hook parses or renders. The engine keeps
//!   its own state for each apart; what the callbacks keep behind the
//!   context pointer is the host's to keep apart and thread-safe
//!   (decision 0093).
//!
//! # Memory discipline
//!
//! The declared data — the name, the kinds and their attribute names,
//! the trigger bytes — is copied at construction, so the host may free
//! its registration arrays as soon as `from_vtable` returns. Only the
//! context pointer is kept. This crate is the one place `unsafe` is
//! allowed (decision 0028); every raw-pointer read lives here, and
//! the bindings build on the safe closure surface or the C ABI.

use std::borrow::Cow;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use zmark_core::arena::{Arena, NodeId};
use zmark_core::extension::{
    AttrValue, BlockContinueCtx, BlockStartCtx, CloseCtx, ContinueOutcome, CoreNode, ExtNode,
    Extension, Incremental, InlineBracketCtx, InlineTriggerCtx, KindDecl, LookCtx, Name,
    OptionDecl, OptionValue, OverrideChildren, RenderedChild, StartContainer, TreeCtx,
};
use zmark_core::node::Node;

// ---------------------------------------------------------------------------
// The C surface: value types and the vtable.
// ---------------------------------------------------------------------------

/// A borrowed byte span. The engine fills spans it passes to a hook;
/// the host fills spans it hands back, and the engine reads them
/// before the call returns.
#[repr(C)]
pub struct ZMarkSpan {
    /// The bytes, borrowed for the call. Null with `len == 0` is an
    /// empty span.
    pub data: *const u8,
    /// The span's length in bytes.
    pub len: usize,
}

/// One attribute: a name and a typed value. The value's shape follows
/// `tag`: [`ZMARK_ATTR_STR`] reads `text`, [`ZMARK_ATTR_INT`] reads
/// `number`, [`ZMARK_ATTR_BOOL`] reads `number` as zero or non-zero.
/// Unused fields stay zero/null.
#[repr(C)]
pub struct ZMarkAttr {
    /// The attribute's name.
    pub name: ZMarkSpan,
    /// Which field carries the value: [`ZMARK_ATTR_STR`],
    /// [`ZMARK_ATTR_INT`] or [`ZMARK_ATTR_BOOL`].
    pub tag: i32,
    /// The value for the integer and boolean tags.
    pub number: i64,
    /// The value for the string tag.
    pub text: ZMarkSpan,
}

/// One declared kind: a name, its two shape flags and the attribute
/// names the kind carries.
#[repr(C)]
pub struct ZMarkKindDecl {
    /// The kind's name.
    pub kind: ZMarkSpan,
    /// Non-zero when the kind opens a block that holds blocks.
    pub container: i32,
    /// Non-zero when the kind may hold inline text.
    pub inline_text: i32,
    /// The kind's attribute names.
    pub attrs: *const ZMarkSpan,
    /// The number of attribute names.
    pub attrs_len: usize,
}

/// A `block-start` decision. The `tag` picks both the consume and how
/// the other fields read:
///
/// * [`ZMARK_START_WHOLE_LINE`] — open with the whole line consumed;
///   `kind` and the attributes apply.
/// * [`ZMARK_START_COLUMNS`] — seek `columns` columns past the
///   content and open, leaving the rest of the line as the block's
///   first paragraph; `kind`, `columns` and the attributes apply.
/// * [`ZMARK_START_REST`] — seek to the content and open, leaving
///   the whole rest of the line as the block's first paragraph; `kind`
///   and the attributes apply.
/// * [`ZMARK_START_CLAIM`] — the task-list pattern: consume `columns`
///   bytes off the line, claim the deepest plain container with the
///   attributes, and open nothing; `columns` and the attributes apply,
///   `kind` is ignored.
#[repr(C)]
pub struct ZMarkStartDecision {
    /// Which consume the decision names.
    pub tag: i32,
    /// The extension kind to open; ignored for the claim tag.
    pub kind: ZMarkSpan,
    /// The attributes to set on the opened or claimed node.
    pub attrs: *const ZMarkAttr,
    /// The number of attributes.
    pub attrs_len: usize,
    /// The columns to seek for [`ZMARK_START_COLUMNS`], or the bytes
    /// to consume for [`ZMARK_START_CLAIM`].
    pub columns: u32,
}

/// A `block-continue` decision: [`ZMARK_CONTINUE_KEEP`] consumes the
/// line's remaining columns as `columns` names (`u32::MAX` for every
/// remaining column, `0` for none) and keeps the block open;
/// [`ZMARK_CONTINUE_CLOSE_LINE`] closes the block and consumes the
/// line whole.
#[repr(C)]
pub struct ZMarkContinueDecision {
    /// Which continue the decision names.
    pub tag: i32,
    /// The columns to consume for the keep tag.
    pub columns: u32,
}

/// An inline decision. The `tag` picks the action:
///
/// * [`ZMARK_INLINE_LITERAL`] — leave the bytes as text.
/// * [`ZMARK_INLINE_DELIMITER`] — tag the run at the cursor with
///   `kind` (the `inline-trigger` hook only).
/// * [`ZMARK_INLINE_NODE`] — from the `inline-bracket` hook, claim the
///   bracket group's content as an inline node of `kind`, keeping up to
///   `end` bytes of it as the node's children; from the
///   `inline-trigger` hook, claim the `end` bytes from the cursor (at
///   least the trigger byte, at most the rest of the line) as one
///   inline node of `kind` with no children, the attributes carrying
///   what the span holds (decision 0061).
/// * [`ZMARK_INLINE_BRACKET`] — from the `inline-trigger` hook, take
///   the `end` bytes from the cursor, which must end with `[`, as the
///   marker of a bracket: the content up to its matching `]`, across
///   line breaks, becomes the children of one inline node of `kind`
///   (decision 0082). A marker never closed stays text.
#[repr(C)]
pub struct ZMarkInlineDecision {
    /// Which action the decision names.
    pub tag: i32,
    /// The extension kind for the delimiter and node tags.
    pub kind: ZMarkSpan,
    /// For the node tag: the content length to keep from a bracket
    /// group (the whole group when it reaches past the content), or the
    /// span length to claim from a trigger. For the bracket tag: the
    /// marker's length.
    pub end: u32,
    /// The typed attributes for the node tag, read as
    /// `zmark_attr` describes; null with zero length for none. Ignored
    /// for the other tags.
    pub attrs: *const ZMarkAttr,
    /// The attribute count; zero when `attrs` is null.
    pub attrs_len: usize,
}

/// A rendering a hook supplies: [`ZMARK_OUT_HTML`] with `html` set,
/// or [`ZMARK_OUT_NONE`] to decline.
#[repr(C)]
pub struct ZMarkRendered {
    /// Which outcome the hook chose.
    pub tag: i32,
    /// The HTML, for the [`ZMARK_OUT_HTML`] tag.
    pub html: ZMarkSpan,
}

/// The engine-provided fetch a render-override hook pulls children
/// with. `index` counts from zero up to the child count the hook was
/// handed; the engine writes the child's HTML into `out`. Returns `0`
/// when the child was delivered, negative when `index` is past the
/// last child, which is how the host stops.
pub type ZMarkChildFetch =
    unsafe extern "C" fn(ctx: *mut c_void, index: u32, out: *mut ZMarkSpan) -> i32;

/// One child a `render-kind` hook sees: the child's kind (a core kind
/// name such as `paragraph` or `text`, or an extension's kind) and its
/// HTML as the engine renders it. Both spans are borrowed for the call.
#[repr(C)]
pub struct ZMarkChild {
    /// The child's kind.
    pub kind: ZMarkSpan,
    /// The child's rendered HTML.
    pub html: ZMarkSpan,
}

// The decision tags. Constants rather than enums: C callers switch on
// them, and the header exposes them as defines.

/// `block-start`: open with the whole line consumed.
pub const ZMARK_START_WHOLE_LINE: i32 = 0;
/// `block-start`: seek past the content, open, keep the rest of the
/// line after `columns` columns as the block's first paragraph.
pub const ZMARK_START_COLUMNS: i32 = 1;
/// `block-start`: seek to the content, open, keep the whole rest of
/// the line as the block's first paragraph.
pub const ZMARK_START_REST: i32 = 2;
/// `block-start`: the task-list pattern — consume `columns` bytes,
/// claim the deepest plain container, open nothing.
pub const ZMARK_START_CLAIM: i32 = 3;

/// `block-continue`: consume `columns` more columns and keep going.
pub const ZMARK_CONTINUE_KEEP: i32 = 0;
/// `block-continue`: close the block and consume the line whole.
pub const ZMARK_CONTINUE_CLOSE_LINE: i32 = 1;

/// Inline: leave the bytes as text.
///
/// A C-surface value only: the Rust side declines by returning `None`.
#[allow(dead_code)]
pub const ZMARK_INLINE_LITERAL: i32 = 0;
/// Inline: tag the scanned run with the decision's kind.
pub const ZMARK_INLINE_DELIMITER: i32 = 1;
/// Inline: claim the bracket group's content as a node.
pub const ZMARK_INLINE_NODE: i32 = 2;
/// Inline (`inline-trigger` only): open a bracket whose content
/// becomes a node's children.
pub const ZMARK_INLINE_BRACKET: i32 = 3;

/// A hook outcome: no HTML, no decision, decline.
///
/// A C-surface value only: the Rust side declines by returning `None`.
#[allow(dead_code)]
pub const ZMARK_OUT_NONE: i32 = 0;
/// A hook outcome: the HTML in `html` applies.
pub const ZMARK_OUT_HTML: i32 = 1;

/// Attribute tag: `text` carries a string value.
pub const ZMARK_ATTR_STR: i32 = 0;
/// Attribute tag: `number` carries an integer value.
pub const ZMARK_ATTR_INT: i32 = 1;
/// Attribute tag: `number` carries a boolean value (zero or non-zero).
pub const ZMARK_ATTR_BOOL: i32 = 2;

/// Option type tag: `string` carries the value.
pub const ZMARK_OPTION_STRING: i32 = 0;
/// Option type tag: `boolean` carries the value (zero or non-zero).
pub const ZMARK_OPTION_BOOL: i32 = 1;
/// Option type tag: `number` carries the value.
pub const ZMARK_OPTION_NUMBER: i32 = 2;

/// One extension option: a name and a typed value. A host extension's
/// vtable declares its options with these (the value is the default),
/// `zmark_options_set_option` sets one, and the `init` hook receives
/// every declared option's value for the parse.
#[repr(C)]
pub struct ZMarkOptionValue {
    /// The option's name.
    pub name: ZMarkSpan,
    /// `ZMARK_OPTION_STRING`, `ZMARK_OPTION_BOOL` or
    /// `ZMARK_OPTION_NUMBER`.
    pub tag: i32,
    /// The value of a string option.
    pub string: ZMarkSpan,
    /// The value of a boolean option: zero or non-zero.
    pub boolean: i32,
    /// The value of a number option.
    pub number: f64,
}

/// Incremental class: every update takes a full parse. The default.
pub const ZMARK_INCREMENTAL_FULL_PARSE: i32 = 0;
/// Incremental class: the hooks keep no state from one top-level
/// block to the next and `post-process` is absent.
pub const ZMARK_INCREMENTAL_BLOCK_LOCAL: i32 = 1;
/// Incremental class: as block-local, and `post-process` rewrites each
/// text node from that text alone.
pub const ZMARK_INCREMENTAL_BLOCK_LOCAL_PASS: i32 = 2;

/// Reads an option value the host passed: the name and the typed
/// value, or why it is malformed.
///
/// # Safety
/// The value's spans must be valid reads for their lengths.
pub unsafe fn read_option(value: &ZMarkOptionValue) -> Result<(String, OptionValue), String> {
    let name = unsafe { read_str(&value.name) }?.to_owned();
    let typed = match value.tag {
        ZMARK_OPTION_STRING => OptionValue::String(unsafe { read_str(&value.string) }?.to_owned()),
        ZMARK_OPTION_BOOL => OptionValue::Bool(value.boolean != 0),
        ZMARK_OPTION_NUMBER => OptionValue::Number(value.number),
        tag => return Err(format!("option \"{name}\": unknown type tag {tag}")),
    };
    Ok((name, typed))
}

/// The class an `incremental` field names, or `None` for an unknown
/// value.
#[must_use]
pub fn incremental_from_tag(tag: i32) -> Option<Incremental> {
    match tag {
        ZMARK_INCREMENTAL_FULL_PARSE => Some(Incremental::FullParse),
        ZMARK_INCREMENTAL_BLOCK_LOCAL => Some(Incremental::BlockLocal),
        ZMARK_INCREMENTAL_BLOCK_LOCAL_PASS => Some(Incremental::BlockLocalPass),
        _ => None,
    }
}

/// The class a binding's string names: `full_parse`, `block_local` or
/// `block_local_pass`, the spelling the manifest's `[wasm]
/// incremental` uses.
#[must_use]
pub fn incremental_from_name(name: &str) -> Option<Incremental> {
    match name {
        "full_parse" => Some(Incremental::FullParse),
        "block_local" => Some(Incremental::BlockLocal),
        "block_local_pass" => Some(Incremental::BlockLocalPass),
        _ => None,
    }
}

// The hook function-pointer shapes, as type aliases for the contracts'
// documentation. The vtable spells the signatures out instead of using
// these aliases: cbindgen renders `Option<alias>` fields as opaque
// forward-declared structs, which do not compile, while an inline
// `Option<unsafe extern "C" fn(...)>` field renders as the nullable
// function pointer a C host expects.

/// `init`: called once per parse before any other hook, with the
/// value of every option the vtable declares, in declaration order
/// (the default, or the value `zmark_options_set_option` set). The
/// values are borrowed for the call. Negative return rejects the
/// parse — the extension latches and declines. Another parse with the
/// same extension may begin before this one ends, on another thread or
/// from inside a hook: state behind `ctx` must keep them apart.
pub type ZMarkHookInit = Option<
    unsafe extern "C" fn(
        ctx: *mut c_void,
        options: *const ZMarkOptionValue,
        options_len: usize,
    ) -> i32,
>;

/// `block-start-look`: whether the extension would start a block on
/// this line. Returns `1` for yes, `0` for no, negative for failure.
pub type ZMarkHookLook = Option<
    unsafe extern "C" fn(
        ctx: *mut c_void,
        line: *const u8,
        line_len: usize,
        indented: i32,
        column: u32,
    ) -> i32,
>;

/// `block-start`: writes a `zmark_start_decision` into `out` and
/// returns `1`, returns `0` to decline, or returns negative on
/// failure. `container_kind` is `None` for the document and plain
/// containers, `"paragraph"` for an open paragraph, the open block's
/// kind for an extension block — the same values tier 2 passes.
pub type ZMarkHookStart = Option<
    unsafe extern "C" fn(
        ctx: *mut c_void,
        line: *const u8,
        line_len: usize,
        indented: i32,
        column: u32,
        container_kind: *const u8,
        container_kind_len: usize,
        out: *mut ZMarkStartDecision,
    ) -> i32,
>;

/// `block-continue`: writes a `zmark_continue_decision` into `out`
/// and returns `1`, returns `0` to close, or returns negative on
/// failure.
pub type ZMarkHookContinue = Option<
    unsafe extern "C" fn(
        ctx: *mut c_void,
        line: *const u8,
        line_len: usize,
        indented: i32,
        column: u32,
        blank: i32,
        out: *mut ZMarkContinueDecision,
    ) -> i32,
>;

/// `block-close`: writes a `zmark_rendered` into `out` and returns
/// `1`, returns `0` to keep the node with its children rendered as a
/// plain container renders them, or returns negative on failure.
pub type ZMarkHookClose =
    Option<unsafe extern "C" fn(ctx: *mut c_void, out: *mut ZMarkRendered) -> i32>;

/// `inline-trigger`: called for the registered trigger bytes only.
/// Writes a `zmark_inline_decision` into `out` and returns `1`,
/// returns `0` to leave the byte as text, or returns negative on
/// failure. `line` is the active trigger window around the cursor: the
/// whole line when it is 4 KiB or shorter, and on a longer line every
/// whole character within 2 KiB of the trigger byte on each side, and
/// never more than 4 KiB on either side. `pos` is the cursor's byte
/// offset in that window. `line_id` is the same for every call that
/// shares the active window and never repeats for this extension once
/// the window moves, so a host that copies `line` into its own string
/// type can copy it once per window; the `line` pointer itself is valid
/// for the call only.
pub type ZMarkHookTrigger = Option<
    unsafe extern "C" fn(
        ctx: *mut c_void,
        line: *const u8,
        line_len: usize,
        pos: u32,
        line_id: u64,
        out: *mut ZMarkInlineDecision,
    ) -> i32,
>;

/// `inline-bracket`: called for `[`…`]` groups that matched no link,
/// with the group's content as text. Writes a
/// `zmark_inline_decision` into `out` and returns `1`, returns `0`
/// to leave the group as text, or returns negative on failure.
pub type ZMarkHookBracket = Option<
    unsafe extern "C" fn(
        ctx: *mut c_void,
        content: *const u8,
        content_len: usize,
        out: *mut ZMarkInlineDecision,
    ) -> i32,
>;

/// `post-process`: rewrites one text node's contents. Writes the
/// replacement into `out` and returns `1`, returns `0` to leave the
/// text unchanged, or returns negative on failure.
pub type ZMarkHookPostProcess = Option<
    unsafe extern "C" fn(
        ctx: *mut c_void,
        text: *const u8,
        text_len: usize,
        out: *mut ZMarkSpan,
    ) -> i32,
>;

/// `render`: renders one extension node whole. `attrs` arrive with
/// their typed tags; the children's rendered HTML arrives
/// concatenated. Writes a `zmark_rendered` into `out` and returns
/// `1`, returns `0` for the neutral result — the node renders
/// nothing — or returns negative on failure.
pub type ZMarkHookRender = Option<
    unsafe extern "C" fn(
        ctx: *mut c_void,
        kind: *const u8,
        kind_len: usize,
        attrs: *const ZMarkAttr,
        attrs_len: usize,
        children_html: *const u8,
        children_html_len: usize,
        out: *mut ZMarkRendered,
    ) -> i32,
>;

/// `render_override`: renders one claimed core node. The children
/// were pre-rendered with the built-in conventions before the call;
/// the hook pulls child `i`'s HTML by calling `fetch` with `i` and
/// `fetch_ctx`, in order, as many times as it wants. Writes a
/// `zmark_rendered` into `out` and returns `1`, returns `0` to
/// leave the node's output empty — a claimed node renders only
/// through its override, so a decline renders nothing — or returns
/// negative on failure.
pub type ZMarkHookRenderOverride = Option<
    unsafe extern "C" fn(
        ctx: *mut c_void,
        kind: *const u8,
        kind_len: usize,
        attrs: *const ZMarkAttr,
        attrs_len: usize,
        n_children: u32,
        fetch: ZMarkChildFetch,
        fetch_ctx: *mut c_void,
        out: *mut ZMarkRendered,
    ) -> i32,
>;

/// `render-kind`: renders one node of a kind the extension listed in
/// `render_kinds` (decision 0061). `attrs` arrive typed: the node's own
/// data first (a link's `destination`, a heading's `level`, raw HTML's
/// `literal`), then the attributes a claim or its extension set.
/// `children` holds each child's kind and HTML. `source_start` and
/// `source_end` are the node's span in the parsed source, in bytes
/// (decision 0081): a heading's text as written, `#` run included, is
/// the source between them. Writes a `zmark_rendered` into `out` and
/// returns `1` to render, returns `0` to decline — the node then
/// renders as it would without the hook — or returns negative on
/// failure.
pub type ZMarkHookRenderKind = Option<
    unsafe extern "C" fn(
        ctx: *mut c_void,
        kind: *const u8,
        kind_len: usize,
        attrs: *const ZMarkAttr,
        attrs_len: usize,
        children: *const ZMarkChild,
        children_len: usize,
        source_start: usize,
        source_end: usize,
        out: *mut ZMarkRendered,
    ) -> i32,
>;

/// `begin-render`: called once at the start of every render, before
/// any node renders, so the host can start what it collects during a
/// render. A render on another thread, or one a hook starts, may run
/// before this one ends: what `ctx` collects is kept per render.
/// Returns `0`, or negative on failure.
pub type ZMarkHookBeginRender = Option<unsafe extern "C" fn(ctx: *mut c_void) -> i32>;

/// `document-suffix`: called once at the end of every render; HTML it
/// writes into `out` (with `1` returned) follows the document's last
/// block, the way footnote definitions follow the document. Returns
/// `0` to add nothing, or negative on failure.
pub type ZMarkHookDocumentSuffix =
    Option<unsafe extern "C" fn(ctx: *mut c_void, out: *mut ZMarkRendered) -> i32>;

/// `fill-slot`: fills one slot a render hook left in its output — the
/// byte `0`, the key, the byte `0` — once the render is over and every
/// document suffix is written (decision 0081). Writes the slot's HTML
/// into `out` and returns `1`, returns `0` to let the next extension
/// fill it (a slot no extension fills renders as nothing), or returns
/// negative on failure.
pub type ZMarkHookFillSlot = Option<
    unsafe extern "C" fn(
        ctx: *mut c_void,
        key: *const u8,
        key_len: usize,
        out: *mut ZMarkRendered,
    ) -> i32,
>;

/// Frees a host's context once nothing in the engine refers to it.
pub type ZMarkFreeCtx = Option<unsafe extern "C" fn(ctx: *mut c_void)>;

/// The tier-3 vtable: the declared data plus one function pointer per
/// hook, every hook optional. A `None` hook declines.
///
/// The declared data is read and copied during
/// [`HostExtension::from_vtable`]; the host may free it afterwards.
/// The context pointer and the function pointers must stay valid for
/// as long as the extension does.
///
/// A later minor release may append hooks; `struct_size` tells the
/// engine which ones the host's header had (decision 0069). Zero every
/// field before filling it in, as `= {0}` or `memset` does in C, so a
/// hook left out declines.
#[repr(C)]
#[non_exhaustive]
pub struct ZMarkHostVTable {
    /// `sizeof(zmark_host_vtable)` as the host's header declares it.
    /// The engine reads the fields that size covers and treats the
    /// rest as zero.
    pub struct_size: usize,
    /// The host's context, the first argument of every hook.
    pub ctx: *mut c_void,
    /// Called with the context when the last engine-side reference to
    /// the extension drops. Optional.
    pub free_ctx: ZMarkFreeCtx,
    /// The extension's name.
    pub name: ZMarkSpan,
    /// The declared kinds.
    pub kinds: *const ZMarkKindDecl,
    /// The number of declared kinds.
    pub kinds_len: usize,
    /// The inline trigger bytes to register.
    pub triggers: *const u8,
    /// The number of trigger bytes.
    pub triggers_len: usize,
    /// The declared options, each with its default value. At most 32,
    /// names matching `[a-z][a-z0-9_-]*`, each declared once.
    pub options: *const ZMarkOptionValue,
    /// The number of declared options.
    pub options_len: usize,
    /// How incremental updates may treat the extension:
    /// `ZMARK_INCREMENTAL_FULL_PARSE` (zero, the safe default),
    /// `ZMARK_INCREMENTAL_BLOCK_LOCAL` or
    /// `ZMARK_INCREMENTAL_BLOCK_LOCAL_PASS`. A block-local class is a
    /// promise: a wrong one makes updates disagree with a full parse.
    pub incremental: i32,
    /// The `init` hook, or null.
    pub init: ZMarkHookInit,
    /// The `block-start-look` hook, or null.
    pub block_start_look: ZMarkHookLook,
    /// The `block-start` hook, or null.
    pub block_start: ZMarkHookStart,
    /// The `block-continue` hook, or null.
    pub block_continue: ZMarkHookContinue,
    /// The `block-close` hook, or null.
    pub block_close: ZMarkHookClose,
    /// The `inline-trigger` hook, or null.
    pub inline_trigger: ZMarkHookTrigger,
    /// The `inline-bracket` hook, or null.
    pub inline_bracket: ZMarkHookBracket,
    /// The `post-process` hook, or null.
    pub post_process: ZMarkHookPostProcess,
    /// The `render` hook, or null.
    pub render: ZMarkHookRender,
    /// The `render_override` hook, or null.
    pub render_override: ZMarkHookRenderOverride,
    /// The front matter delimiter the extension claims, such as `---`
    /// or `+++`; an empty span claims none. Validated as the built-in
    /// front matter extension's delimiter is: 1-16 printable ASCII
    /// bytes.
    pub front_matter_delimiter: ZMarkSpan,
    /// The node kinds the `render_kind` hook renders: core kind names
    /// or other extensions' kinds.
    pub render_kinds: *const ZMarkSpan,
    /// The number of render kinds.
    pub render_kinds_len: usize,
    /// The `render_kind` hook, or null.
    pub render_kind: ZMarkHookRenderKind,
    /// The `begin_render` hook, or null.
    pub begin_render: ZMarkHookBeginRender,
    /// The `document_suffix` hook, or null.
    pub document_suffix: ZMarkHookDocumentSuffix,
    /// The `fill_slot` hook, or null.
    pub fill_slot: ZMarkHookFillSlot,
}

impl Default for ZMarkHostVTable {
    /// A vtable with `struct_size` set and everything else zero: no
    /// context, no declared data, every hook null.
    fn default() -> Self {
        crate::sized::zeroed_sized()
    }
}

// SAFETY: `#[repr(C)]`, `struct_size` first, and every field a raw
// pointer, an optional function pointer, an integer or a `ZMarkSpan`,
// all valid when zero.
unsafe impl crate::sized::SizedStruct for ZMarkHostVTable {
    const C_NAME: &'static str = "zmark_host_vtable";
    // The 1.0 table ends with `fill_slot`; hooks a later release
    // appends go after it and leave this unchanged.
    const MIN_SIZE: usize =
        std::mem::offset_of!(ZMarkHostVTable, fill_slot) + std::mem::size_of::<ZMarkHookFillSlot>();
}

// ---------------------------------------------------------------------------
// The safe surface: boxed closures.
// ---------------------------------------------------------------------------

/// A `block-start` decision in the closure surface.
#[derive(Debug, Clone, PartialEq)]
pub struct StartDecision {
    /// What the engine does with the line.
    pub consume: StartConsume,
    /// The extension kind to open; ignored for claims.
    pub kind: String,
    /// The attributes to set on the opened or claimed node.
    pub attrs: Vec<(Name, AttrValue)>,
}

/// What a `block-start` decision does with the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartConsume {
    /// Open with the whole line consumed.
    WholeLine,
    /// Seek `n` columns past the content, open, keep the rest of the
    /// line as the block's first paragraph.
    Columns(u32),
    /// Seek to the content, open, keep the whole rest of the line as
    /// the block's first paragraph.
    Rest,
    /// The task-list pattern: consume `n` bytes, claim the deepest
    /// plain container, open nothing.
    Claim(u32),
}

/// A `block-continue` decision in the closure surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinueDecision {
    /// Consume the line as the consume names and keep the block open.
    Keep(ContinueConsume),
    /// Close the block and consume the line whole.
    CloseLine,
}

/// What a keep decision consumes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinueConsume {
    /// Every remaining column.
    WholeLine,
    /// `n` columns from the position the container prefixes left.
    Columns(u32),
    /// Nothing: the whole line becomes the block's content.
    Rest,
}

/// An `inline-bracket` claim in the closure surface: claim the
/// bracket group's content as an inline node of `kind`, keeping up to
/// `end` bytes of it as the node's children.
#[derive(Debug, Clone, PartialEq)]
pub struct BracketClaim {
    /// The extension kind to claim with.
    pub kind: String,
    /// The attributes to set on the claimed node.
    pub attrs: Vec<(Name, AttrValue)>,
    /// The content length to keep; the whole group when it reaches
    /// past the content.
    pub end: u32,
}

/// An `inline-trigger` decision in the closure surface.
#[derive(Debug, Clone, PartialEq)]
pub enum TriggerDecision {
    /// Tag the delimiter run at the cursor with this kind; runs of the
    /// same byte and kind pair up and wrap what lies between them.
    Delimiter(String),
    /// Claim a whole span from the cursor as one inline node with no
    /// children (decision 0061).
    Node(NodeClaim),
    /// Open a bracket: the claim's `take` bytes from the cursor, which
    /// must end with `[`, are its marker, and the content up to the
    /// matching `]`, across line breaks, becomes the children of one
    /// inline node of the claim's kind (decision 0082). A marker never
    /// closed stays text.
    Bracket(NodeClaim),
}

/// A trigger's span claim: `take` bytes from the cursor (at least the
/// trigger byte, at most the rest of the line) become one inline node
/// of `kind` with `attrs`.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeClaim {
    /// The extension kind to claim with.
    pub kind: String,
    /// The attributes to set on the node.
    pub attrs: Vec<(Name, AttrValue)>,
    /// How many bytes from the cursor the node spans.
    pub take: u32,
}

/// The `init` hook: called once per parse before any other hook, with
/// every declared option's value for the parse, in declaration order.
pub type InitHook = Box<dyn Fn(&[(String, OptionValue)]) -> Result<(), String> + Send + Sync>;

/// The `block-start-look` hook: whether the extension would start a
/// block on this line.
pub type LookHook = Box<dyn Fn(&str, bool, u32) -> Result<bool, String> + Send + Sync>;

/// The `block-start` hook: a decision, or `None` to decline.
pub type StartHook = Box<
    dyn Fn(&str, bool, u32, Option<&str>) -> Result<Option<StartDecision>, String> + Send + Sync,
>;

/// The `block-continue` hook: a decision, or `None` to close.
pub type ContinueHook =
    Box<dyn Fn(&str, bool, u32, bool) -> Result<Option<ContinueDecision>, String> + Send + Sync>;

/// The `block-close` hook: the block's HTML, or `None` to keep the
/// node with its children rendered as a plain container renders them.
pub type CloseHook = Box<dyn Fn() -> Result<Option<String>, String> + Send + Sync>;

/// The `inline-trigger` hook: a delimiter tag, a span claim or a bracket, or
/// `None` to leave the byte as text.
pub type TriggerHook =
    Box<dyn Fn(&str, u32, u64) -> Result<Option<TriggerDecision>, String> + Send + Sync>;

/// The `inline-bracket` hook: a claim, or `None` to leave the group
/// as text.
pub type BracketHook = Box<dyn Fn(&str) -> Result<Option<BracketClaim>, String> + Send + Sync>;

/// The `post-process` hook: the replacement for one text node's
/// contents, or `None` to leave it unchanged.
pub type PostHook = Box<dyn Fn(&str) -> Result<Option<String>, String> + Send + Sync>;

/// The `render` hook: the extension node's whole output, or `None`
/// for the neutral result — the node renders nothing.
pub type RenderNodeHook =
    Box<dyn Fn(&str, &[(String, String)], &str) -> Result<Option<String>, String> + Send + Sync>;

/// The `render-override` hook: renders one claimed core node. The
/// children's HTML arrives pre-rendered, one string per child; the
/// callback writes the node's whole output and returns whether it
/// wrote — a `false` return leaves the node's output empty, and a
/// claimed node renders only through its override.
pub type OverrideHook =
    Box<dyn Fn(&CoreNode<'_>, &[String], &mut String) -> Result<bool, String> + Send + Sync>;

/// The `render-kind` hook: renders one node of a listed kind from its
/// kind, typed attributes, span and children (each child's kind and
/// HTML), or `None` to decline so the node renders as usual. The span
/// counts [`HostHooks::span_units`]; the node's own span, in bytes, is
/// on the [`CoreNode`].
pub type RenderKindHook = Box<
    dyn Fn(&CoreNode<'_>, (usize, usize), &[(String, String)]) -> Result<Option<String>, String>
        + Send
        + Sync,
>;

/// The `begin-render` hook: called once at the start of every render.
pub type BeginRenderHook = Box<dyn Fn() -> Result<(), String> + Send + Sync>;

/// The `document-suffix` hook: HTML to follow the document's last
/// block, or `None` for nothing.
pub type SuffixHook = Box<dyn Fn() -> Result<Option<String>, String> + Send + Sync>;

/// The `fill-slot` hook: the HTML for the slot named by the key, or
/// `None` to let the next extension fill it.
pub type FillSlotHook = Box<dyn Fn(&str) -> Result<Option<String>, String> + Send + Sync>;

/// The units the span a `render-kind` hook gets counts: bytes for C
/// and Swift, UTF-16 code units for JavaScript, characters for Python
/// — each language's own string index (decision 0081).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SpanUnits {
    /// UTF-8 bytes.
    #[default]
    Bytes,
    /// UTF-16 code units.
    Utf16,
    /// Unicode scalar values.
    Chars,
}

/// The closure surface: one boxed callback per hook, every hook
/// optional. A `None` hook declines.
///
/// The callbacks see the same values the C hooks see, in the shapes
/// the language bindings find natural. Callback failures travel
/// through `Result` where the C surface uses negative returns, and a
/// panic in any callback latches, like a failed call.
///
/// Build one from [`HostHooks::default`] and set the hooks you need:
/// the struct is `#[non_exhaustive]`, so a later minor version can add
/// hooks without breaking that code.
#[non_exhaustive]
pub struct HostHooks {
    /// The options the extension declares, with their defaults. The
    /// host sets values on the parse options; `init` receives them.
    pub options: Vec<OptionDecl>,
    /// How incremental updates may treat the extension: a full parse
    /// unless the host promises a block-local class.
    pub incremental: Incremental,
    /// `init`: called once per parse before any other hook. An error
    /// latches and the extension declines for the parse.
    pub init: Option<InitHook>,
    /// `block-start-look`: whether the extension would start a block
    /// on this line.
    pub block_start_look: Option<LookHook>,
    /// `block-start`: a decision, or `None` to decline.
    pub block_start: Option<StartHook>,
    /// `block-continue`: a decision, or `None` to close.
    pub block_continue: Option<ContinueHook>,
    /// `block-close`: the block's HTML, or `None` to keep the node
    /// with its children rendered as a plain container renders them.
    pub block_close: Option<CloseHook>,
    /// `inline-trigger`: the kind to tag the run at the cursor with,
    /// or `None` to leave the byte as text.
    pub inline_trigger: Option<TriggerHook>,
    /// `inline-bracket`: a claim, or `None` to leave the group as
    /// text.
    pub inline_bracket: Option<BracketHook>,
    /// `post-process`: the replacement for one text node's contents,
    /// or `None` to leave it unchanged.
    pub post_process: Option<PostHook>,
    /// `render`: the extension node's whole output, or `None` for the
    /// neutral result — the node renders nothing.
    pub render: Option<RenderNodeHook>,
    /// `render_override`: renders one claimed core node.
    pub render_override: Option<OverrideHook>,
    /// The front matter delimiter the extension claims, if any.
    pub front_matter_delimiter: Option<String>,
    /// The node kinds `render_kind` renders.
    pub render_kinds: Vec<String>,
    /// `render-kind`: renders one node of a listed kind, or declines.
    pub render_kind: Option<RenderKindHook>,
    /// `begin-render`: called once at the start of every render.
    pub begin_render: Option<BeginRenderHook>,
    /// `document-suffix`: HTML to follow the document's last block.
    pub document_suffix: Option<SuffixHook>,
    /// `fill-slot`: the HTML for one slot a render hook left.
    pub fill_slot: Option<FillSlotHook>,
    /// The units of the span `render_kind` gets.
    pub span_units: SpanUnits,
}

// ---------------------------------------------------------------------------
// Construction and validation.
// ---------------------------------------------------------------------------

impl Default for HostHooks {
    /// Every hook declined: an extension that does nothing.
    fn default() -> Self {
        Self {
            options: Vec::new(),
            incremental: Incremental::FullParse,
            init: None,
            block_start_look: None,
            block_start: None,
            block_continue: None,
            block_close: None,
            inline_trigger: None,
            inline_bracket: None,
            post_process: None,
            render: None,
            render_override: None,
            front_matter_delimiter: None,
            render_kinds: Vec::new(),
            render_kind: None,
            begin_render: None,
            document_suffix: None,
            fill_slot: None,
            span_units: SpanUnits::Bytes,
        }
    }
}

/// Why a vtable or a hook set was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum HostError {
    /// The extension's name is not a valid extension name.
    Name {
        /// What was wrong.
        reason: String,
    },
    /// The extension's name is reserved for a built-in.
    Reserved {
        /// The rejected name.
        name: String,
    },
    /// A declared kind is not valid.
    Kind {
        /// The kind's name, when it was readable.
        name: String,
        /// What was wrong.
        reason: String,
    },
    /// A declared attribute name is not valid.
    Attr {
        /// The kind the attribute belongs to.
        kind: String,
        /// The rejected attribute name, when it was readable.
        name: String,
        /// What was wrong.
        reason: String,
    },
    /// The trigger bytes are not valid.
    Triggers {
        /// What was wrong.
        reason: String,
    },
    /// An option declaration is not valid.
    Option {
        /// The option's name, when it was readable.
        name: String,
        /// What was wrong.
        reason: String,
    },
    /// The incremental class is not one a host extension may declare.
    Incremental {
        /// What was wrong.
        reason: String,
    },
    /// The extension's name is already registered.
    Duplicate {
        /// The rejected name.
        name: String,
    },
    /// A render kind is not valid.
    RenderKind {
        /// The kind's name, when it was readable.
        name: String,
        /// What was wrong.
        reason: String,
    },
    /// The front matter delimiter is not valid.
    FrontMatter {
        /// What was wrong.
        reason: String,
    },
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HostError::Name { reason } => write!(f, "host extension: {reason}"),
            HostError::Reserved { name } => {
                write!(
                    f,
                    "host extension: the name \"{name}\" is reserved for a built-in extension"
                )
            }
            HostError::Kind { name, reason } => {
                write!(f, "host extension kind \"{name}\": {reason}")
            }
            HostError::Attr { kind, name, reason } => {
                write!(
                    f,
                    "host extension kind \"{kind}\" attribute \"{name}\": {reason}"
                )
            }
            HostError::Triggers { reason } => write!(f, "host extension triggers: {reason}"),
            HostError::Option { name, reason } => {
                write!(f, "host extension option \"{name}\": {reason}")
            }
            HostError::Incremental { reason } => {
                write!(f, "host extension incremental class: {reason}")
            }
            HostError::Duplicate { name } => write!(
                f,
                "host extension: the name \"{name}\" is already registered"
            ),
            HostError::RenderKind { name, reason } => {
                write!(f, "host extension render kind \"{name}\": {reason}")
            }
            HostError::FrontMatter { reason } => {
                write!(f, "host extension front matter delimiter: {reason}")
            }
        }
    }
}

impl std::error::Error for HostError {}

/// The greatest name length the manifest rules allow, in bytes.
const MAX_NAME_BYTES: usize = 64;

/// The most node kinds one extension renders through `render_kind`.
const MAX_RENDER_KINDS: usize = 64;

/// Validates the kinds a host extension renders through `render_kind`:
/// each a kind name (`[a-z][a-z0-9_-]*`, as core and built-in kinds are
/// spelled), never `document`, and each listed once.
fn check_render_kinds(kinds: &[String]) -> Result<(), HostError> {
    if kinds.len() > MAX_RENDER_KINDS {
        return Err(HostError::RenderKind {
            name: String::new(),
            reason: format!("at most {MAX_RENDER_KINDS} render kinds"),
        });
    }
    for (index, kind) in kinds.iter().enumerate() {
        if !is_attr_name(kind) {
            return Err(HostError::RenderKind {
                name: kind.clone(),
                reason: "must match [a-z][a-z0-9_-]*".to_string(),
            });
        }
        if kind == "document" {
            return Err(HostError::RenderKind {
                name: kind.clone(),
                reason: "the document is never rendered as a node".to_string(),
            });
        }
        if kinds[..index].contains(kind) {
            return Err(HostError::RenderKind {
                name: kind.clone(),
                reason: "listed twice".to_string(),
            });
        }
    }
    Ok(())
}

/// Validates a front matter delimiter: 1-16 printable ASCII bytes with
/// no space, so it can only ever match a whole delimiter line.
fn check_front_matter_delimiter(delimiter: &str) -> Result<(), HostError> {
    if delimiter.is_empty() || delimiter.len() > 16 {
        return Err(HostError::FrontMatter {
            reason: "must be 1-16 bytes".to_string(),
        });
    }
    if !delimiter.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(HostError::FrontMatter {
            reason: "must be printable ASCII with no spaces".to_string(),
        });
    }
    Ok(())
}

/// The most options one extension declares, as the manifest rules
/// allow.
const MAX_OPTIONS: usize = 32;

/// Checks option declarations against the manifest's rules: at most
/// 32, names matching `[a-z][a-z0-9_-]*`, each declared once.
fn check_options(options: &[OptionDecl]) -> Result<(), HostError> {
    if options.len() > MAX_OPTIONS {
        return Err(HostError::Option {
            name: String::new(),
            reason: format!("at most {MAX_OPTIONS} options"),
        });
    }
    for (index, decl) in options.iter().enumerate() {
        if !is_attr_name(&decl.name) {
            return Err(HostError::Option {
                name: decl.name.clone(),
                reason: "must match [a-z][a-z0-9_-]*".to_string(),
            });
        }
        if options[..index].iter().any(|other| other.name == decl.name) {
            return Err(HostError::Option {
                name: decl.name.clone(),
                reason: "declared twice".to_string(),
            });
        }
    }
    Ok(())
}

/// The extension names reserved for the core built-ins, the same list
/// the loader's manifest rules reserve.
const RESERVED_NAMES: [&str; 9] = [
    "tables",
    "strikethrough",
    "autolink",
    "tasklist",
    "tagfilter",
    "footnotes",
    "front_matter",
    "heading_identifiers",
    "description_lists",
];

/// Whether `name` is a valid extension or kind name: 1 to 64 bytes,
/// matching `[a-z][a-z0-9-]*` — the manifest's rule, applied without
/// regular expressions.
fn is_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_NAME_BYTES
        && bytes[0].is_ascii_lowercase()
        && bytes[1..]
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

/// Whether `name` is a valid attribute name: matching
/// `[a-z][a-z0-9_-]*` — the manifest's rule.
fn is_attr_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_NAME_BYTES
        && bytes[0].is_ascii_lowercase()
        && bytes[1..].iter().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'_' || *byte == b'-'
        })
}

/// Whether `byte` is one of the core's own inline trigger bytes,
/// which an extension can never claim.
fn is_core_trigger_byte(byte: u8) -> bool {
    matches!(
        byte,
        b'\\' | b'`' | b'&' | b'<' | b'*' | b'_' | b'[' | b'!' | b']'
    )
}

/// A tier-3 host extension: the declared data plus callbacks, behind
/// the core [`Extension`] trait.
///
/// Built with [`HostExtension::from_vtable`] (the C surface) or
/// [`HostExtension::from_hooks`] (the closure surface), then handed to
/// the safe module's `Options::enable_host` — or to the C ABI's
/// `zmark_options_enable_host`, which does both steps.
pub struct HostExtension {
    /// What this extension and its instances share.
    shared: Arc<Shared>,
    /// Whether a hook of this parse or render has failed, after which
    /// every hook of it declines.
    failed: AtomicBool,
    /// The latched error, for `take_error`.
    error: Latch,
    /// The latch of the extension this instance was made from; `None`
    /// for the registered extension.
    origin: Option<Latch>,
    /// The engine's `(serial, start, end)` of the line window the
    /// trigger hook last fired on, which is unique within one parse,
    /// and the id that window got.
    line: Mutex<Option<(LineWindowKey, u64)>>,
    /// The source the last span conversion indexed, for spans in
    /// units other than bytes. A document renders from one source,
    /// which outlives its render, so no other source can take its
    /// address while an instance holds the index.
    offsets: Mutex<Option<OffsetIndex>>,
}

/// Identity of a clipped line window within one parse: `(serial, start, end)`.
type LineWindowKey = (u64, usize, usize);

/// The first error of an extension and the instances made from it,
/// until the host takes it.
type Latch = Arc<Mutex<Option<String>>>;

/// The declared data and the callbacks, which a registered extension
/// shares with the instance each parse and each render gets.
struct Shared {
    /// The extension's name, copied at construction.
    name: String,
    /// The declared kinds, copied at construction.
    kinds: Vec<KindDecl>,
    /// The inline trigger bytes, copied at construction.
    triggers: Vec<u8>,
    /// The callbacks.
    hooks: HostHooks,
    /// The context pointer and its free function, for the C surface's
    /// lifetime contract.
    cleanup: Option<(unsafe extern "C" fn(ctx: *mut c_void), HostCtx)>,
    /// How many lines have got an id: a binding keys its converted copy
    /// of a line by it, so no two lines of any parse share one.
    lines: AtomicU64,
}

impl HostExtension {
    /// Gives the context back to the host: `free_ctx` will not run when
    /// this extension drops. The C entry point calls it when it refuses
    /// an extension it already built, so every refusal leaves the
    /// context with the host, as the header promises.
    #[cfg(feature = "c-abi")]
    pub(crate) fn release_ctx(&mut self) {
        // Nothing has parsed with a refused extension, so no instance
        // shares the data.
        if let Some(shared) = Arc::get_mut(&mut self.shared) {
            shared.cleanup = None;
        }
    }

    /// An extension over `shared`, which latches its errors in `origin`
    /// too.
    fn over(shared: Arc<Shared>, origin: Option<Latch>) -> Self {
        Self {
            shared,
            failed: AtomicBool::new(false),
            error: Latch::default(),
            origin,
            line: Mutex::new(None),
            offsets: Mutex::new(None),
        }
    }

    /// The instance one parse or render works with: the same callbacks,
    /// with state and errors of its own.
    fn instance(&self) -> Arc<dyn Extension> {
        Arc::new(Self::over(
            Arc::clone(&self.shared),
            Some(Arc::clone(&self.error)),
        ))
    }

    /// The id of the line window `(serial, start, end)` in this parse.
    fn line_id(&self, key: LineWindowKey) -> u64 {
        let mut line = self
            .line
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match *line {
            Some((last, id)) if last == key => id,
            _ => {
                let id = self.shared.lines.fetch_add(1, Ordering::Relaxed) + 1;
                *line = Some((key, id));
                id
            }
        }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        if let Some((free_ctx, ctx)) = self.cleanup {
            // SAFETY: the host contract — the free function stays
            // valid for the extension's lifetime and accepts the
            // context it was registered with.
            unsafe { free_ctx(ctx.ptr()) };
        }
    }
}

impl std::fmt::Debug for HostExtension {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostExtension")
            .field("name", &self.shared.name)
            .field("kinds", &self.shared.kinds.len())
            .field("triggers", &self.shared.triggers.len())
            .finish_non_exhaustive()
    }
}

/// A context pointer wrapped so a closure over it is `Send` and
/// `Sync`. The host contract guarantees both: the context is valid
/// for the duration of every call and the host keeps its own state
/// thread-safe.
/// The context pointer the hooks carry. A raw pointer is a value the
/// closures can copy freely; the vtable's owner keeps it valid.
#[derive(Clone, Copy)]
struct HostCtx(*mut c_void);

unsafe impl Send for HostCtx {}
unsafe impl Sync for HostCtx {}

impl HostCtx {
    /// The context pointer, read through the wrapper so a closure
    /// captures the whole `HostCtx` value — whose `Send`/`Sync`
    /// impls carry the host contract — instead of the bare pointer
    /// field, which the compiler's capture analysis would otherwise
    /// grab directly and reject.
    fn ptr(self) -> *mut c_void {
        self.0
    }
}

/// Validates a C `(ptr, len)` slice before constructing a Rust slice:
/// rejects null pointers with non-zero lengths, misaligned pointers,
/// and lengths whose total byte size overflows `isize::MAX`.
///
/// # Safety
/// When `len > 0`, `ptr` must be valid for reads of `len` elements of
/// `T` for `'a`.
unsafe fn checked_slice<'a, T>(ptr: *const T, len: usize) -> Result<&'a [T], &'static str> {
    if len == 0 {
        return Ok(&[]);
    }
    if ptr.is_null() {
        return Err("pointer is null with non-zero length");
    }
    if !ptr.is_aligned() {
        return Err("pointer is not aligned for its element type");
    }
    let Some(bytes) = len.checked_mul(std::mem::size_of::<T>()) else {
        return Err("slice length overflows byte size");
    };
    if bytes > isize::MAX as usize {
        return Err("slice byte length exceeds maximum addressable size");
    }
    // SAFETY: `len > 0`, `ptr` is non-null and aligned, `bytes <= isize::MAX`,
    // and the caller's contract promises `len` readable elements.
    Ok(unsafe { std::slice::from_raw_parts(ptr, len) })
}

/// Reads a vtable's option declarations; `check_options` validates
/// them when the extension is built.
///
/// # Safety
/// `options` must hold `options_len` valid `zmark_option_value` entries
/// whose spans are valid reads, or be null when `options_len == 0`.
unsafe fn options_from_vtable(vtable: &ZMarkHostVTable) -> Result<Vec<OptionDecl>, HostError> {
    let mut options = Vec::new();
    if vtable.options_len == 0 {
        return Ok(options);
    }
    if vtable.options_len > MAX_OPTIONS {
        return Err(HostError::Option {
            name: String::new(),
            reason: format!("at most {MAX_OPTIONS} options"),
        });
    }
    // SAFETY: the caller's contract — `options_len` entries are valid
    // reads.
    let entries =
        unsafe { checked_slice(vtable.options, vtable.options_len) }.map_err(|reason| {
            HostError::Option {
                name: String::new(),
                reason: reason.to_string(),
            }
        })?;
    for entry in entries {
        // SAFETY: the caller's contract — each entry's spans are valid
        // reads.
        let (name, default) =
            unsafe { read_option(entry) }.map_err(|reason| HostError::Option {
                name: String::new(),
                reason,
            })?;
        options.push(OptionDecl { name, default });
    }
    Ok(options)
}

impl HostExtension {
    /// Builds a tier-3 extension from a `#[repr(C)]` vtable: the
    /// surface Swift reaches through the C ABI.
    ///
    /// The declared data is validated the same way the loader
    /// validates a tier-2 manifest and copied, so the host may free
    /// its registration arrays when this returns. The context pointer
    /// and the function pointers are kept; `ZMarkHostVTable::free_ctx`
    /// runs when the extension drops.
    ///
    /// # Errors
    /// [`HostError`] when the declared data breaks the manifest's
    /// rules — a bad name, a reserved name, a bad kind or attribute
    /// name, or bad trigger bytes.
    ///
    /// # Safety
    /// The vtable's spans, kind array and trigger bytes must be valid
    /// reads for their lengths for the duration of this call; the
    /// function pointers and the context pointer must stay valid for
    /// the extension's lifetime. The out-arguments the hooks write
    /// must be valid for their types when the hook returns `1`.
    pub unsafe fn from_vtable(vtable: &ZMarkHostVTable) -> Result<Self, HostError> {
        let name = unsafe { read_str(&vtable.name) }
            .map_err(|reason| HostError::Name { reason })?
            .to_owned();
        let mut kinds = Vec::new();
        if vtable.kinds_len > 0 {
            // SAFETY: the caller's contract — `kinds_len` entries of
            // `ZMarkKindDecl` are valid reads.
            let entries =
                unsafe { checked_slice(vtable.kinds, vtable.kinds_len) }.map_err(|reason| {
                    HostError::Kind {
                        name: String::new(),
                        reason: reason.to_string(),
                    }
                })?;
            for entry in entries {
                let kind = unsafe { read_str(&entry.kind) }
                    .map_err(|reason| HostError::Kind {
                        name: String::new(),
                        reason,
                    })?
                    .to_owned();
                let mut attrs = Vec::new();
                if entry.attrs_len > 0 {
                    // SAFETY: the caller's contract — `attrs_len`
                    // spans are valid reads.
                    let names = unsafe { checked_slice(entry.attrs, entry.attrs_len) }.map_err(
                        |reason| HostError::Attr {
                            kind: kind.clone(),
                            name: String::new(),
                            reason: reason.to_string(),
                        },
                    )?;
                    for span in names {
                        let attr = unsafe { read_str(span) }.map_err(|reason| HostError::Attr {
                            kind: kind.clone(),
                            name: String::new(),
                            reason,
                        })?;
                        attrs.push(attr.to_owned());
                    }
                }
                kinds.push(KindDecl {
                    kind,
                    container: entry.container != 0,
                    inline_text: entry.inline_text != 0,
                    attrs,
                });
            }
        }
        // SAFETY: the caller's contract — `triggers_len` bytes are
        // valid reads.
        let triggers = unsafe { triggers_from_vtable(vtable) }?;
        // SAFETY: the caller's contract — `options_len` entries are
        // valid reads.
        let options = unsafe { options_from_vtable(vtable) }?;
        let incremental =
            incremental_from_tag(vtable.incremental).ok_or_else(|| HostError::Incremental {
                reason: format!("unknown class {}", vtable.incremental),
            })?;
        // SAFETY: the caller's contract — the delimiter span and the
        // `render_kinds_len` spans are valid reads.
        let (front_matter_delimiter, render_kinds) = unsafe { render_data_from_vtable(vtable) }?;
        // SAFETY: the caller's vtable contract — the spans, arrays and
        // function pointers are valid reads for the duration of this
        // call, and the pointers stay valid for the extension's
        // lifetime.
        let mut hooks = unsafe { hooks_from_vtable(vtable) };
        hooks.options = options;
        hooks.incremental = incremental;
        hooks.front_matter_delimiter = front_matter_delimiter;
        hooks.render_kinds = render_kinds;
        let cleanup = vtable
            .free_ctx
            .map(|free_ctx| (free_ctx, HostCtx(vtable.ctx)));
        Self::build(name, kinds, triggers, hooks, cleanup)
    }

    /// Builds a tier-3 extension from boxed callbacks: the surface the
    /// Python and wasm bindings use, with no `unsafe` on their side.
    ///
    /// The declared data is validated the same way
    /// [`HostExtension::from_vtable`] validates it.
    ///
    /// # Errors
    /// [`HostError`] when the declared data breaks the manifest's
    /// rules.
    pub fn from_hooks(
        name: String,
        kinds: Vec<KindDecl>,
        triggers: Vec<u8>,
        hooks: HostHooks,
    ) -> Result<Self, HostError> {
        Self::build(name, kinds, triggers, hooks, None)
    }

    /// The shared constructor: validates the declared data and builds
    /// the extension.
    fn build(
        name: String,
        kinds: Vec<KindDecl>,
        triggers: Vec<u8>,
        hooks: HostHooks,
        cleanup: Option<(unsafe extern "C" fn(ctx: *mut c_void), HostCtx)>,
    ) -> Result<Self, HostError> {
        if !is_name(&name) {
            return Err(HostError::Name {
                reason: "the name must match [a-z][a-z0-9-]* and be 1-64 bytes".to_string(),
            });
        }
        if RESERVED_NAMES.contains(&name.as_str()) {
            return Err(HostError::Reserved { name });
        }
        for (kind_index, declared) in kinds.iter().enumerate() {
            if !is_name(&declared.kind) {
                return Err(HostError::Kind {
                    name: declared.kind.clone(),
                    reason: "must match [a-z][a-z0-9-]*".to_string(),
                });
            }
            if kinds[..kind_index]
                .iter()
                .any(|other| other.kind == declared.kind)
            {
                return Err(HostError::Kind {
                    name: declared.kind.clone(),
                    reason: "declared twice".to_string(),
                });
            }
            for (attr_index, attr) in declared.attrs.iter().enumerate() {
                if !is_attr_name(attr) {
                    return Err(HostError::Attr {
                        kind: declared.kind.clone(),
                        name: attr.clone(),
                        reason: "must match [a-z][a-z0-9_-]*".to_string(),
                    });
                }
                if declared.attrs[..attr_index].contains(attr) {
                    return Err(HostError::Attr {
                        kind: declared.kind.clone(),
                        name: attr.clone(),
                        reason: "declared twice".to_string(),
                    });
                }
            }
        }
        if triggers.len() > 32 {
            return Err(HostError::Triggers {
                reason: "at most 32 trigger bytes".to_string(),
            });
        }
        for &byte in &triggers {
            if !byte.is_ascii_graphic() {
                return Err(HostError::Triggers {
                    reason: "each trigger must be one printable ASCII byte".to_string(),
                });
            }
            if is_core_trigger_byte(byte) {
                return Err(HostError::Triggers {
                    reason: "the core's own trigger bytes never reach the hook".to_string(),
                });
            }
        }
        let mut seen = Vec::new();
        for &byte in &triggers {
            if seen.contains(&byte) {
                return Err(HostError::Triggers {
                    reason: "each trigger byte is declared once".to_string(),
                });
            }
            seen.push(byte);
        }
        check_options(&hooks.options)?;
        check_render_kinds(&hooks.render_kinds)?;
        if let Some(delimiter) = &hooks.front_matter_delimiter {
            check_front_matter_delimiter(delimiter)?;
        }
        if !matches!(
            hooks.incremental,
            Incremental::FullParse | Incremental::BlockLocal | Incremental::BlockLocalPass
        ) {
            return Err(HostError::Incremental {
                reason: "a host extension declares full_parse, block_local or block_local_pass"
                    .to_string(),
            });
        }
        Ok(Self::over(
            Arc::new(Shared {
                name,
                kinds,
                triggers,
                hooks,
                cleanup,
                lines: AtomicU64::new(0),
            }),
            None,
        ))
    }

    /// Whether a hook of this parse or render has failed.
    fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    /// Ends this extension's part in the parse or render with an error,
    /// which waits for `take_error` here and on the extension this
    /// instance was made from, unless an earlier one waits there.
    fn latch(&self, message: impl Into<String>) {
        let message = message.into();
        self.failed.store(true, Ordering::Relaxed);
        for latch in std::iter::once(&self.error).chain(&self.origin) {
            latch
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get_or_insert_with(|| message.clone());
        }
    }

    /// Calls a hook with panic handling: a panic latches with the
    /// panic's message and reports as declined. The `run` closure
    /// returns `Option<T>`: `None` for declined or failed, `Some` for
    /// an answer.
    fn call<T>(&self, run: impl FnOnce() -> Option<T>) -> Option<T> {
        if self.failed() {
            return None;
        }
        match catch_unwind(AssertUnwindSafe(run)) {
            Ok(answer) => answer,
            Err(panic) => {
                self.latch(super::panic_message(&panic));
                None
            }
        }
    }

    /// Calls a `Result`-returning hook the way the C surface calls a
    /// hook: an error is a failed call — it latches the message and
    /// the hook declines — and so does a panic.
    fn call_result<T>(&self, run: impl FnOnce() -> Result<Option<T>, String>) -> Option<T> {
        match self.call(|| Some(run())) {
            Some(Ok(value)) => value,
            Some(Err(message)) => {
                self.latch(message);
                None
            }
            None => None,
        }
    }

    /// Whether the vtable declared `kind`. A hook may only answer with
    /// kinds its extension declared, so a foreign name cannot route
    /// another extension's renderer against content the hook chose.
    fn owns_kind(&self, kind: &str) -> bool {
        self.shared
            .kinds
            .iter()
            .any(|declared| declared.kind == kind)
    }
}

/// An option as the C surface passes it, borrowing `name` and
/// `value`.
fn option_to_c(name: &str, value: &OptionValue) -> ZMarkOptionValue {
    let empty = ZMarkSpan {
        data: std::ptr::null(),
        len: 0,
    };
    let name = ZMarkSpan {
        data: name.as_ptr(),
        len: name.len(),
    };
    match value {
        OptionValue::String(text) => ZMarkOptionValue {
            name,
            tag: ZMARK_OPTION_STRING,
            string: ZMarkSpan {
                data: text.as_ptr(),
                len: text.len(),
            },
            boolean: 0,
            number: 0.0,
        },
        OptionValue::Bool(flag) => ZMarkOptionValue {
            name,
            tag: ZMARK_OPTION_BOOL,
            string: empty,
            boolean: i32::from(*flag),
            number: 0.0,
        },
        OptionValue::Number(number) => ZMarkOptionValue {
            name,
            tag: ZMARK_OPTION_NUMBER,
            string: empty,
            boolean: 0,
            number: *number,
        },
    }
}

/// Reads a vtable span as text: an empty span is an empty string, a
/// `len` past a null pointer or invalid UTF-8 is malformed.
///
/// # Safety
/// The span's bytes must be valid reads for `len` — the caller's
/// contract for every span it registers.
unsafe fn read_str<'a>(span: &ZMarkSpan) -> Result<&'a str, String> {
    if span.len == 0 {
        return Ok("");
    }
    if span.data.is_null() {
        return Err("a byte span with a length must carry a pointer".to_string());
    }
    // SAFETY: the caller's contract — `len` bytes are valid reads.
    let bytes = unsafe { checked_slice(span.data, span.len) }.map_err(str::to_string)?;
    std::str::from_utf8(bytes).map_err(|_| "a byte span must hold valid UTF-8".to_string())
}

/// Reads and validates the vtable's declared trigger bytes.
///
/// # Safety
///
/// `triggers_len` bytes at `triggers` must be valid reads.
unsafe fn triggers_from_vtable(vtable: &ZMarkHostVTable) -> Result<Vec<u8>, HostError> {
    let mut triggers = Vec::new();
    if vtable.triggers_len > 0 {
        if vtable.triggers_len > 32 {
            return Err(HostError::Triggers {
                reason: "at most 32 trigger bytes".to_string(),
            });
        }
        // SAFETY: the caller's contract — `triggers_len` bytes are
        // valid reads.
        let bytes =
            unsafe { checked_slice(vtable.triggers, vtable.triggers_len) }.map_err(|reason| {
                HostError::Triggers {
                    reason: reason.to_string(),
                }
            })?;
        for &byte in bytes {
            if !byte.is_ascii_graphic() {
                return Err(HostError::Triggers {
                    reason: "each trigger must be one printable ASCII byte".to_string(),
                });
            }
            if is_core_trigger_byte(byte) {
                return Err(HostError::Triggers {
                    reason: "the core's own trigger bytes never reach the hook".to_string(),
                });
            }
            if triggers.contains(&byte) {
                return Err(HostError::Triggers {
                    reason: "each trigger byte is declared once".to_string(),
                });
            }
            triggers.push(byte);
        }
    }
    Ok(triggers)
}

/// Reads the vtable's front matter delimiter and render kinds
/// (decision 0061); `build` validates both.
///
/// # Safety
///
/// The delimiter span and the `render_kinds_len` spans at
/// `render_kinds` must be valid reads.
unsafe fn render_data_from_vtable(
    vtable: &ZMarkHostVTable,
) -> Result<(Option<String>, Vec<String>), HostError> {
    // SAFETY: the caller's contract — the span is a valid read.
    let delimiter = unsafe { read_str(&vtable.front_matter_delimiter) }
        .map_err(|reason| HostError::FrontMatter { reason })?;
    let front_matter_delimiter = (!delimiter.is_empty()).then(|| delimiter.to_owned());
    let mut render_kinds = Vec::new();
    if vtable.render_kinds_len > 0 {
        if vtable.render_kinds_len > MAX_RENDER_KINDS {
            return Err(HostError::RenderKind {
                name: String::new(),
                reason: format!("at most {MAX_RENDER_KINDS} render kinds"),
            });
        }
        // SAFETY: the caller's contract — `render_kinds_len` spans
        // are valid reads.
        let spans = unsafe { checked_slice(vtable.render_kinds, vtable.render_kinds_len) }
            .map_err(|reason| HostError::RenderKind {
                name: String::new(),
                reason: reason.to_string(),
            })?;
        for span in spans {
            let kind = unsafe { read_str(span) }.map_err(|reason| HostError::RenderKind {
                name: String::new(),
                reason,
            })?;
            render_kinds.push(kind.to_owned());
        }
    }
    Ok((front_matter_delimiter, render_kinds))
}

/// Builds the closure surface from a vtable: each present hook becomes
/// a closure over the context pointer and the function pointer, and a
/// negative return or a malformed answer is the closure's error, which
/// the extension latches. The closures own a [`HostCtx`] so the raw pointer's
/// `Send`/`Sync` guarantee comes from the host contract, stated once
/// here rather than re-argued at every hook.
///
/// The function is one flat table on purpose: each closure mirrors one
/// vtable field in order, so the reader checks each hook against its C
/// contract without following helper indirection. Splitting it would
/// hide that correspondence.
#[allow(clippy::too_many_lines)]
unsafe fn hooks_from_vtable(vtable: &ZMarkHostVTable) -> HostHooks {
    let ctx = HostCtx(vtable.ctx);
    HostHooks {
        options: Vec::new(),
        incremental: Incremental::FullParse,
        init: vtable.init.map(|hook| {
            Box::new(move |values: &[(String, OptionValue)]| {
                let c_values: Vec<ZMarkOptionValue> = values
                    .iter()
                    .map(|(name, value)| option_to_c(name, value))
                    .collect();
                // SAFETY: the host contract — the hook is valid and
                // accepts the context it was registered with; the
                // values borrow `values` for the call.
                let status = unsafe { hook(ctx.ptr(), c_values.as_ptr(), c_values.len()) };
                if status < 0 {
                    Err(format!("the init hook failed with status {status}"))
                } else {
                    Ok(())
                }
            }) as InitHook
        }),
        block_start_look: vtable.block_start_look.map(|hook| {
            Box::new(move |line: &str, indented: bool, column: u32| {
                // SAFETY: the host contract, as above; the line's
                // bytes are borrowed for the call.
                let status = unsafe {
                    hook(
                        ctx.ptr(),
                        line.as_ptr(),
                        line.len(),
                        i32::from(indented),
                        column,
                    )
                };
                if status < 0 {
                    return Err(format!(
                        "the block-start-look hook failed with status {status}"
                    ));
                }
                Ok(status > 0)
            }) as Box<dyn Fn(&str, bool, u32) -> Result<bool, String> + Send + Sync>
        }),
        block_start: vtable.block_start.map(|hook| {
            Box::new(
                move |line: &str,
                      indented: bool,
                      column: u32,
                      container: Option<&str>|
                      -> Result<Option<StartDecision>, String> {
                    let container = container.unwrap_or("");
                    let mut slot = std::mem::MaybeUninit::<ZMarkStartDecision>::zeroed();
                    // SAFETY: the host contract; when the hook returns
                    // 1 it has written the active fields (the rest stay
                    // zeroed).
                    let status = unsafe {
                        hook(
                            ctx.ptr(),
                            line.as_ptr(),
                            line.len(),
                            i32::from(indented),
                            column,
                            container.as_ptr(),
                            container.len(),
                            slot.as_mut_ptr(),
                        )
                    };
                    if status < 0 {
                        return Err(format!("the block-start hook failed with status {status}"));
                    }
                    if status == 0 {
                        return Ok(None);
                    }
                    // SAFETY: `slot` was zero-initialized and the hook
                    // returned 1.
                    let decision = unsafe { slot.assume_init() };
                    unsafe { start_from_c(&decision) }.map(Some)
                },
            )
                as Box<
                    dyn Fn(&str, bool, u32, Option<&str>) -> Result<Option<StartDecision>, String>
                        + Send
                        + Sync,
                >
        }),
        block_continue: vtable.block_continue.map(|hook| {
            Box::new(
                move |line: &str,
                      indented: bool,
                      column: u32,
                      blank: bool|
                      -> Result<Option<ContinueDecision>, String> {
                    let mut slot = std::mem::MaybeUninit::<ZMarkContinueDecision>::zeroed();
                    // SAFETY: the host contract; a return of 1 means
                    // the hook wrote the active fields.
                    let status = unsafe {
                        hook(
                            ctx.ptr(),
                            line.as_ptr(),
                            line.len(),
                            i32::from(indented),
                            column,
                            i32::from(blank),
                            slot.as_mut_ptr(),
                        )
                    };
                    if status < 0 {
                        return Err(format!(
                            "the block-continue hook failed with status {status}"
                        ));
                    }
                    if status == 0 {
                        return Ok(None);
                    }
                    // SAFETY: `slot` was zero-initialized and the hook
                    // returned 1.
                    let decision = unsafe { slot.assume_init() };
                    continue_from_c(&decision).map(Some)
                },
            )
                as Box<
                    dyn Fn(&str, bool, u32, bool) -> Result<Option<ContinueDecision>, String>
                        + Send
                        + Sync,
                >
        }),
        block_close: vtable.block_close.map(|hook| {
            Box::new(move || -> Result<Option<String>, String> {
                let mut slot = std::mem::MaybeUninit::<ZMarkRendered>::zeroed();
                // SAFETY: the host contract; a return of 1 means the
                // hook wrote the rendering.
                let status = unsafe { hook(ctx.ptr(), slot.as_mut_ptr()) };
                if status < 0 {
                    return Err(format!("the block-close hook failed with status {status}"));
                }
                if status == 0 {
                    return Ok(None);
                }
                // SAFETY: `slot` was zero-initialized and the hook
                // returned 1.
                unsafe { rendered_from_c("block-close", &slot.assume_init()) }.map(Some)
            }) as Box<dyn Fn() -> Result<Option<String>, String> + Send + Sync>
        }),
        inline_trigger: vtable.inline_trigger.map(|hook| {
            Box::new(
                move |line: &str,
                      pos: u32,
                      line_id: u64|
                      -> Result<Option<TriggerDecision>, String> {
                    let mut slot = std::mem::MaybeUninit::<ZMarkInlineDecision>::zeroed();
                    // SAFETY: the host contract; a return of 1 means
                    // the hook wrote the active fields.
                    let status = unsafe {
                        hook(
                            ctx.ptr(),
                            line.as_ptr(),
                            line.len(),
                            pos,
                            line_id,
                            slot.as_mut_ptr(),
                        )
                    };
                    if status < 0 {
                        return Err(format!(
                            "the inline-trigger hook failed with status {status}"
                        ));
                    }
                    if status == 0 {
                        return Ok(None);
                    }
                    // SAFETY: `slot` was zero-initialized and the hook
                    // returned 1.
                    let decision = unsafe { slot.assume_init() };
                    match decision.tag {
                        ZMARK_INLINE_LITERAL => Ok(None),
                        ZMARK_INLINE_DELIMITER => match unsafe { read_str(&decision.kind) } {
                            Ok(kind) => Ok(Some(TriggerDecision::Delimiter(kind.to_owned()))),
                            Err(reason) => Err(format!("inline-trigger: {reason}")),
                        },
                        ZMARK_INLINE_NODE | ZMARK_INLINE_BRACKET => {
                            // SAFETY: the contract — a node decision's
                            // kind span and attribute array are valid
                            // reads until the hook's next call.
                            let kind = unsafe { read_str(&decision.kind) }
                                .map_err(|reason| format!("inline-trigger: {reason}"))?;
                            let attrs = unsafe { read_attrs(decision.attrs, decision.attrs_len) }
                                .ok_or_else(|| {
                                "inline-trigger: malformed attributes".to_string()
                            })?;
                            let claim = NodeClaim {
                                kind: kind.to_owned(),
                                attrs,
                                take: decision.end,
                            };
                            Ok(Some(if decision.tag == ZMARK_INLINE_BRACKET {
                                TriggerDecision::Bracket(claim)
                            } else {
                                TriggerDecision::Node(claim)
                            }))
                        }
                        tag => Err(format!("inline-trigger: unknown decision tag {tag}")),
                    }
                },
            )
                as Box<
                    dyn Fn(&str, u32, u64) -> Result<Option<TriggerDecision>, String> + Send + Sync,
                >
        }),
        inline_bracket: vtable.inline_bracket.map(|hook| {
            Box::new(
                move |content: &str| -> Result<Option<BracketClaim>, String> {
                    let mut slot = std::mem::MaybeUninit::<ZMarkInlineDecision>::zeroed();
                    // SAFETY: the host contract; a return of 1 means
                    // the hook wrote the active fields.
                    let status = unsafe {
                        hook(
                            ctx.ptr(),
                            content.as_ptr(),
                            content.len(),
                            slot.as_mut_ptr(),
                        )
                    };
                    if status < 0 {
                        return Err(format!(
                            "the inline-bracket hook failed with status {status}"
                        ));
                    }
                    if status == 0 {
                        return Ok(None);
                    }
                    // SAFETY: `slot` was zero-initialized and the hook
                    // returned 1.
                    let decision = unsafe { slot.assume_init() };
                    unsafe { bracket_from_c(&decision) }
                },
            ) as Box<dyn Fn(&str) -> Result<Option<BracketClaim>, String> + Send + Sync>
        }),
        post_process: vtable.post_process.map(|hook| {
            Box::new(move |text: &str| -> Result<Option<String>, String> {
                let mut slot = std::mem::MaybeUninit::<ZMarkSpan>::zeroed();
                // SAFETY: the host contract; a return of 1 means the
                // hook wrote the replacement.
                let status =
                    unsafe { hook(ctx.ptr(), text.as_ptr(), text.len(), slot.as_mut_ptr()) };
                if status < 0 {
                    return Err(format!("the post-process hook failed with status {status}"));
                }
                if status == 0 {
                    return Ok(None);
                }
                // SAFETY: `slot` was zero-initialized and the hook
                // returned 1.
                let span = unsafe { slot.assume_init() };
                match unsafe { read_str(&span) } {
                    Ok(rewritten) => Ok(Some(rewritten.to_owned())),
                    Err(reason) => Err(format!("post-process: {reason}")),
                }
            }) as Box<dyn Fn(&str) -> Result<Option<String>, String> + Send + Sync>
        }),
        render: vtable.render.map(|hook| {
            Box::new(
                move |kind: &str,
                      attrs: &[(String, String)],
                      children: &str|
                      -> Result<Option<String>, String> {
                    let c_attrs = attrs_to_c(attrs);
                    let mut slot = std::mem::MaybeUninit::<ZMarkRendered>::zeroed();
                    // SAFETY: the host contract; a return of 1 means
                    // the hook wrote the rendering.
                    let status = unsafe {
                        hook(
                            ctx.ptr(),
                            kind.as_ptr(),
                            kind.len(),
                            c_attrs.as_ptr(),
                            c_attrs.len(),
                            children.as_ptr(),
                            children.len(),
                            slot.as_mut_ptr(),
                        )
                    };
                    if status < 0 {
                        return Err(format!("the render hook failed with status {status}"));
                    }
                    if status == 0 {
                        return Ok(None);
                    }
                    // SAFETY: `slot` was zero-initialized and the hook
                    // returned 1.
                    unsafe { rendered_from_c("render", &slot.assume_init()) }.map(Some)
                },
            )
                as Box<
                    dyn Fn(&str, &[(String, String)], &str) -> Result<Option<String>, String>
                        + Send
                        + Sync,
                >
        }),
        render_override: vtable.render_override.map(|hook| {
            Box::new(
                move |node: &CoreNode,
                      children: &[String],
                      out: &mut String|
                      -> Result<bool, String> {
                    let c_attrs = typed_attrs_to_c(node.attrs);
                    let children_slice: &[String] = children;
                    let mut slot = std::mem::MaybeUninit::<ZMarkRendered>::zeroed();
                    // SAFETY: `children_slice` lives on this stack frame
                    // for the duration of the hook call.
                    let status = unsafe {
                        hook(
                            ctx.ptr(),
                            node.kind.as_ptr(),
                            node.kind.len(),
                            c_attrs.as_ptr(),
                            c_attrs.len(),
                            u32::try_from(children_slice.len()).unwrap_or(u32::MAX),
                            fetch_children,
                            (&raw const children_slice).cast_mut().cast::<c_void>(),
                            slot.as_mut_ptr(),
                        )
                    };
                    if status < 0 {
                        return Err(format!(
                            "the render-override hook failed with status {status}"
                        ));
                    }
                    if status == 0 {
                        // A decline renders nothing: a claimed node
                        // renders only through its override.
                        return Ok(false);
                    }
                    // SAFETY: `slot` was zero-initialized and the hook
                    // returned 1.
                    let html = unsafe { rendered_from_c("render-override", &slot.assume_init()) }?;
                    out.push_str(&html);
                    Ok(true)
                },
            )
                as Box<
                    dyn Fn(&CoreNode, &[String], &mut String) -> Result<bool, String> + Send + Sync,
                >
        }),
        // The declared data is read by `from_vtable`.
        front_matter_delimiter: None,
        render_kinds: Vec::new(),
        render_kind: vtable.render_kind.map(|hook| {
            Box::new(
                move |node: &CoreNode,
                      span: (usize, usize),
                      children: &[(String, String)]|
                      -> Result<Option<String>, String> {
                    let c_attrs = typed_attrs_to_c(node.attrs);
                    let c_children: Vec<ZMarkChild> = children
                        .iter()
                        .map(|(kind, html)| ZMarkChild {
                            kind: span_of(kind.as_bytes()),
                            html: span_of(html.as_bytes()),
                        })
                        .collect();
                    let mut slot = std::mem::MaybeUninit::<ZMarkRendered>::zeroed();
                    // SAFETY: the host contract; the attribute and
                    // child arrays borrow vectors that outlive the call.
                    let status = unsafe {
                        hook(
                            ctx.ptr(),
                            node.kind.as_ptr(),
                            node.kind.len(),
                            c_attrs.as_ptr(),
                            c_attrs.len(),
                            c_children.as_ptr(),
                            c_children.len(),
                            span.0,
                            span.1,
                            slot.as_mut_ptr(),
                        )
                    };
                    if status < 0 {
                        return Err(format!("the render-kind hook failed with status {status}"));
                    }
                    if status == 0 {
                        return Ok(None);
                    }
                    // SAFETY: `slot` was zero-initialized and the hook
                    // returned 1.
                    unsafe { rendered_from_c("render-kind", &slot.assume_init()) }.map(Some)
                },
            ) as RenderKindHook
        }),
        begin_render: vtable.begin_render.map(|hook| {
            Box::new(move || -> Result<(), String> {
                // SAFETY: the host contract.
                let status = unsafe { hook(ctx.ptr()) };
                if status < 0 {
                    return Err(format!("the begin-render hook failed with status {status}"));
                }
                Ok(())
            }) as BeginRenderHook
        }),
        document_suffix: vtable.document_suffix.map(|hook| {
            Box::new(move || -> Result<Option<String>, String> {
                let mut slot = std::mem::MaybeUninit::<ZMarkRendered>::zeroed();
                // SAFETY: the host contract; a return of 1 means the
                // hook wrote the rendering.
                let status = unsafe { hook(ctx.ptr(), slot.as_mut_ptr()) };
                if status < 0 {
                    return Err(format!(
                        "the document-suffix hook failed with status {status}"
                    ));
                }
                if status == 0 {
                    return Ok(None);
                }
                // SAFETY: `slot` was zero-initialized and the hook
                // returned 1.
                unsafe { rendered_from_c("document-suffix", &slot.assume_init()) }.map(Some)
            }) as SuffixHook
        }),
        fill_slot: vtable.fill_slot.map(|hook| {
            Box::new(move |key: &str| -> Result<Option<String>, String> {
                let mut slot = std::mem::MaybeUninit::<ZMarkRendered>::zeroed();
                // SAFETY: the host contract; the key borrows a string
                // that outlives the call, and a return of 1 means the
                // hook wrote the rendering.
                let status = unsafe { hook(ctx.ptr(), key.as_ptr(), key.len(), slot.as_mut_ptr()) };
                if status < 0 {
                    return Err(format!("the fill-slot hook failed with status {status}"));
                }
                if status == 0 {
                    return Ok(None);
                }
                // SAFETY: `slot` was zero-initialized and the hook
                // returned 1.
                unsafe { rendered_from_c("fill-slot", &slot.assume_init()) }.map(Some)
            }) as FillSlotHook
        }),
        span_units: SpanUnits::Bytes,
    }
}

// ---------------------------------------------------------------------------
// The trait implementation.
// ---------------------------------------------------------------------------

impl Extension for HostExtension {
    fn name(&self) -> &str {
        &self.shared.name
    }

    fn inline_triggers(&self) -> &[u8] {
        &self.shared.triggers
    }

    fn kinds(&self) -> Vec<KindDecl> {
        self.shared.kinds.clone()
    }

    /// Extension blocks hold blocks, the way tier 2's do: the
    /// vocabulary's consume decisions speak of "the rest of the line
    /// processed inside the block as usual", which only a
    /// block-holding block can do. There is no per-kind flag to make
    /// this depend on, so it is a constant.
    fn contains_blocks(&self) -> bool {
        true
    }

    /// Every parse and every render gets an instance of its own, so
    /// one's error, line ids and span index never reach another that
    /// runs at the same time (decision 0093). State the host keeps
    /// behind its callbacks is the host's to keep apart.
    fn parse_instance(&self) -> Option<Arc<dyn Extension>> {
        Some(self.instance())
    }

    fn render_instance(&self, values: &[(String, OptionValue)]) -> Option<Arc<dyn Extension>> {
        let _ = values;
        Some(self.instance())
    }

    /// Starts a parse with the options' defaults.
    fn begin_parse(&self) {
        let defaults: Vec<(String, OptionValue)> = self
            .shared
            .hooks
            .options
            .iter()
            .map(|decl| (decl.name.clone(), decl.default.clone()))
            .collect();
        self.begin_parse_with(&defaults);
    }

    fn option_decls(&self) -> Vec<OptionDecl> {
        self.shared.hooks.options.clone()
    }

    /// Starts a parse with the option values the host set: `init`
    /// receives them.
    fn begin_parse_with(&self, values: &[(String, OptionValue)]) {
        if let Some(init) = &self.shared.hooks.init {
            let _: Option<()> = self.call_result(|| init(values).map(|()| None));
        }
    }

    fn incremental(&self) -> Incremental {
        self.shared.hooks.incremental
    }

    /// The latched error, if one has occurred: returned and taken.
    fn take_error(&self) -> Option<String> {
        let mut slot = self
            .error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slot.take()
    }

    /// The pure `block-start-look` call: whether the extension would
    /// start a block on this line. A failure latches and declines
    /// (`false`).
    fn block_start_looks(&self, ctx: &LookCtx<'_, '_>) -> bool {
        let Some(hook) = &self.shared.hooks.block_start_look else {
            return false;
        };
        let line = lossy(ctx.line);
        let column = u32::try_from(ctx.column).unwrap_or(u32::MAX);
        self.call_result(|| hook(&line, ctx.indented, column).map(Some))
            .unwrap_or(false)
    }

    /// The `block-start` call, with the decision mapped onto the
    /// context's opening APIs, the same mappings tier 2 uses:
    ///
    /// * `whole-line` opens with `open_extension`, which consumes the
    ///   whole line.
    /// * `columns(n)` and `rest` move the cursor with `seek_content`
    ///   and open with `open_extension_keep_rest`, leaving the rest of
    ///   the line for the parser to add as the block's first
    ///   paragraph.
    /// * `claim(n)` — the task-list pattern — marks the deepest plain
    ///   container with `set_extension` and the decision's attributes,
    ///   consumes `n` bytes off the line, and opens nothing.
    ///
    /// When the deepest open block is a paragraph, the extension opens
    /// rather than converts, as tier 2 does: the paragraph's text
    /// survives as its own paragraph node in front of the new block.
    /// A decision naming an undeclared kind, or a claim with no plain
    /// container open, is a malformed decision and latches.
    fn try_start(&self, ctx: &mut BlockStartCtx<'_, '_, '_, '_>) {
        let Some(hook) = &self.shared.hooks.block_start else {
            return;
        };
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
            // A kind of place a later version adds: the host's hook has
            // no name for it, so the extension declines.
            _ => return,
        };
        let line = lossy(ctx.line());
        let column = u32::try_from(ctx.column()).unwrap_or(u32::MAX);
        let decision =
            self.call_result(|| hook(&line, ctx.indented(), column, container_kind.as_deref()));
        let Some(decision) = decision else {
            return;
        };
        match decision.consume {
            StartConsume::WholeLine => {
                if !self.owns_kind(&decision.kind) {
                    self.latch(format!(
                        "extension `{}` answered block-start with the undeclared kind `{}`",
                        self.shared.name, decision.kind
                    ));
                    return;
                }
                let state: Box<dyn std::any::Any + Send> = Box::new(());
                let node = ctx.open_extension(decision.kind, state);
                set_typed_attrs(ctx.arena(), node, decision.attrs);
            }
            StartConsume::Columns(n) => {
                if !self.owns_kind(&decision.kind) {
                    self.latch(format!(
                        "extension `{}` answered block-start with the undeclared kind `{}`",
                        self.shared.name, decision.kind
                    ));
                    return;
                }
                ctx.seek_content(usize::try_from(n).unwrap_or(usize::MAX));
                let state: Box<dyn std::any::Any + Send> = Box::new(());
                let node = ctx.open_extension_keep_rest(decision.kind, state);
                set_typed_attrs(ctx.arena(), node, decision.attrs);
            }
            StartConsume::Rest => {
                if !self.owns_kind(&decision.kind) {
                    self.latch(format!(
                        "extension `{}` answered block-start with the undeclared kind `{}`",
                        self.shared.name, decision.kind
                    ));
                    return;
                }
                ctx.seek_content(0);
                let state: Box<dyn std::any::Any + Send> = Box::new(());
                let node = ctx.open_extension_keep_rest(decision.kind, state);
                set_typed_attrs(ctx.arena(), node, decision.attrs);
            }
            StartConsume::Claim(bytes) => {
                let Some(item) = ctx.container_node() else {
                    self.latch(format!(
                        "extension `{}` answered block-start with a claim but no plain container is open",
                        self.shared.name
                    ));
                    return;
                };
                let index = ctx.extension();
                let arena = ctx.arena();
                arena.set_extension(item, index);
                set_attrs_on(arena, item, decision.attrs);
                ctx.consume(usize::try_from(bytes).unwrap_or(usize::MAX));
            }
        }
    }

    /// The `block-continue` call, with the decision mapped onto the
    /// cursor the way tier 2 maps it: `keep` consumes the line as its
    /// consume names, `close-line` closes the block and consumes the
    /// line whole. `blank` is whether nothing but spaces remains after
    /// the container prefixes, which is when the context's line is
    /// empty.
    fn try_continue(&self, ctx: &mut BlockContinueCtx<'_, '_, '_>) -> ContinueOutcome {
        let Some(hook) = &self.shared.hooks.block_continue else {
            return ContinueOutcome::Close;
        };
        let blank = ctx.line().is_empty();
        let indented = ctx.indent() >= 4;
        let line = lossy(ctx.line());
        let column = u32::try_from(ctx.column()).unwrap_or(u32::MAX);
        let decision = self.call_result(|| hook(&line, indented, column, blank));
        let Some(decision) = decision else {
            return ContinueOutcome::Close;
        };
        match decision {
            ContinueDecision::Keep(consume) => {
                match consume {
                    ContinueConsume::WholeLine => ctx.consume_cols(usize::MAX),
                    ContinueConsume::Columns(n) => {
                        ctx.consume_cols(usize::try_from(n).unwrap_or(usize::MAX));
                    }
                    ContinueConsume::Rest => {}
                }
                ContinueOutcome::Continue
            }
            ContinueDecision::CloseLine => ContinueOutcome::CloseAndConsume,
        }
    }

    /// The `block-close` call. When the hook returns HTML, the node's
    /// whole rendering is that HTML — the extension owns the block's
    /// output and the engine's children render nowhere — realized by
    /// converting the node to a raw HTML block holding the returned
    /// HTML, newline-terminated, the way tier 2 realizes it. A decline
    /// keeps the node, and its children render through the usual
    /// renderer, the way a plain container does.
    fn close(&self, state: &mut dyn std::any::Any, ctx: &mut CloseCtx<'_, '_>) {
        // The state box marks the frame as this extension's, the way
        // tier 2's does, so a frame another extension opened is left
        // alone.
        if state.downcast_ref::<()>().is_none() {
            return;
        }
        let Some(hook) = &self.shared.hooks.block_close else {
            return;
        };
        let Some(html) = self.call_result(|| hook.as_ref()()) else {
            return;
        };
        let mut literal = html;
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
    /// bytes `inline_triggers` registers. The hook receives a borrowed
    /// trigger window around the cursor (the whole line when it is
    /// 4 KiB or shorter, and otherwise every whole character within
    /// 2 KiB of the trigger byte on each side, and at most 4 KiB on
    /// either side) and `pos` as the cursor's byte offset in that window;
    /// `line_id` is the same for every trigger sharing the active
    /// window and never repeats for this extension once the window
    /// moves, so a binding converts each window once. A kind answer
    /// tags the run at the cursor; anything else leaves the byte as
    /// text, the way tier 2 treats literal and node decisions.
    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        let Some(hook) = &self.shared.hooks.inline_trigger else {
            return;
        };
        let line = ctx.line();
        let (window, offset, start, end) = trigger_window(line.text, line.column);
        let pos = u32::try_from(offset).unwrap_or(u32::MAX);
        let line_id = self.line_id((line.serial, start, end));
        let Some(decision) = self.call_result(|| hook(window, pos, line_id)) else {
            return;
        };
        let kind = match &decision {
            TriggerDecision::Delimiter(kind) => kind,
            TriggerDecision::Node(claim) | TriggerDecision::Bracket(claim) => &claim.kind,
        };
        if !self.owns_kind(kind) {
            self.latch(format!(
                "extension `{}` answered inline-trigger with the undeclared kind `{kind}`",
                self.shared.name
            ));
            return;
        }
        match decision {
            TriggerDecision::Delimiter(kind) => {
                let run = ctx.scan_run();
                ctx.push_delim(&run, &kind);
            }
            TriggerDecision::Node(claim) => {
                // The claim covers at least the trigger byte and at
                // most the rest of the line.
                let rest = ctx.rest_of_line().len();
                let take = (claim.take as usize).clamp(1, rest.max(1));
                ctx.emit_node(take, &claim.kind, claim.attrs);
            }
            TriggerDecision::Bracket(claim) => {
                // The marker lies on the line and ends with `[`;
                // anything else is the host's mistake.
                let take = claim.take as usize;
                if take > ctx.rest_of_line().len()
                    || !ctx.open_bracket(take, &claim.kind, claim.attrs)
                {
                    self.latch(format!(
                        "extension `{}` answered inline-trigger with a bracket marker of {take} bytes that does not end with `[` on the line",
                        self.shared.name
                    ));
                }
            }
        }
    }

    /// The `inline-bracket` call for `[`…`]` groups that matched no
    /// link. Only a group whose first node is plain text is decided
    /// on — that is when the content exists — and the check reads only
    /// the group's first node, so bracket-heavy input stays cheap. A
    /// claim takes the whole group, keeping up to `end` bytes of the
    /// content as the node's children.
    fn inline_bracket(&self, ctx: &mut InlineBracketCtx<'_, '_, '_, '_>) {
        let Some(hook) = &self.shared.hooks.inline_bracket else {
            return;
        };
        if !ctx.content_starts_with(b"") {
            return;
        }
        let Some(content) = ctx.content() else {
            return;
        };
        let content = content.to_owned();
        let Some(claim) = self.call_result(|| hook(&content)) else {
            return;
        };
        if !self.owns_kind(&claim.kind) {
            self.latch(format!(
                "extension `{}` answered inline-bracket with the undeclared kind `{}`",
                self.shared.name, claim.kind
            ));
            return;
        }
        ctx.claim_with_content(claim.kind, claim.attrs, claim.end as usize);
    }

    /// The `post-process` pass: the extension rewrites one text node's
    /// contents, the way a tier-1 replacement does. The walk covers
    /// every `Text` node — code blocks and raw HTML hold their text in
    /// node data rather than text children, and code spans do not
    /// exist yet at this pass — so text inside them is never offered.
    /// A failure latches and ends the walk.
    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        let Some(hook) = &self.shared.hooks.post_process else {
            return;
        };
        let mut stack: Vec<NodeId> = vec![ctx.root];
        while let Some(id) = stack.pop() {
            let text = if let Node::Text(text) = ctx.arena.kind(id) {
                text.to_string()
            } else {
                stack.extend(ctx.arena.children(id).iter().copied());
                continue;
            };
            match self.call_result(|| hook(&text)) {
                Some(rewritten) => {
                    if rewritten != text {
                        ctx.arena.set_kind(id, Node::Text(Cow::Owned(rewritten)));
                    }
                }
                // A declined text node stays as it is and the pass goes
                // on; only a failure, which latches, ends the pass.
                None if self.failed() => return,
                None => {}
            }
            stack.extend(ctx.arena.children(id).iter().copied());
        }
    }

    /// The `render` call: the extension renders the node's whole
    /// output from the kind, the attributes in their display form and
    /// the children's rendered HTML. A failure latches and renders
    /// nothing, the neutral result.
    fn render(&self, node: &ExtNode, children: &[RenderedChild<'_>], out: &mut String) {
        let Some(hook) = &self.shared.hooks.render else {
            return;
        };
        let attrs: Vec<(String, String)> = node
            .attrs
            .iter()
            .map(|(name, value)| (name.to_string(), attr_string(value)))
            .collect();
        let children_html: String = children.iter().map(|child| child.html.as_str()).collect();
        if let Some(html) = self.call_result(|| hook(&node.kind, &attrs, &children_html)) {
            out.push_str(&html);
        }
    }

    /// The `render_override` call for a claimed core node. The
    /// children are pre-rendered with the built-in conventions —
    /// pulling them one by one and concatenating is the same output,
    /// because the built-in's per-child conventions do not depend on
    /// the output so far — so the callback receives one HTML string
    /// per child and assembles its output freely.
    fn render_override(
        &self,
        node: &CoreNode,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) {
        let Some(hook) = &self.shared.hooks.render_override else {
            return;
        };
        let mut rendered: Vec<String> = Vec::new();
        let mut scratch = String::new();
        while children.render_next(&mut scratch) {
            rendered.push(std::mem::take(&mut scratch));
        }
        let owned = *node;
        let _ = self.call_result(|| hook(&owned, &rendered, out).map(Some));
    }

    fn front_matter_delimiter(&self) -> Option<&str> {
        self.shared.hooks.front_matter_delimiter.as_deref()
    }

    fn render_kinds(&self) -> Vec<String> {
        if self.shared.hooks.render_kind.is_none() {
            return Vec::new();
        }
        self.shared.hooks.render_kinds.clone()
    }

    /// The `render-kind` call. The children are pre-rendered with the
    /// built-in conventions, each with its kind, as `render_override`
    /// pre-renders them; a decline or a failure leaves the node to its
    /// usual rendering.
    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        let Some(hook) = &self.shared.hooks.render_kind else {
            return false;
        };
        let kinds: Vec<String> = children
            .kinds()
            .iter()
            .map(|kind| (*kind).to_owned())
            .collect();
        let mut rendered: Vec<(String, String)> = Vec::with_capacity(kinds.len());
        let mut scratch = String::new();
        for kind in kinds {
            if !children.render_next(&mut scratch) {
                break;
            }
            rendered.push((kind, std::mem::take(&mut scratch)));
        }
        let span = self.span_in_units(node);
        match self.call_result(|| hook(node, span, &rendered)) {
            Some(html) => {
                out.push_str(&html);
                true
            }
            None => false,
        }
    }

    fn begin_render(&self) {
        *self
            .offsets
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        if let Some(hook) = &self.shared.hooks.begin_render {
            let _: Option<()> = self.call_result(|| hook().map(|()| None));
        }
    }

    fn document_suffix(&self, out: &mut String) {
        if let Some(hook) = &self.shared.hooks.document_suffix {
            if let Some(html) = self.call_result(hook) {
                out.push_str(&html);
            }
        }
    }

    fn fills_slots(&self) -> bool {
        self.shared.hooks.fill_slot.is_some()
    }

    fn fill_slot(&self, key: &str, out: &mut String) -> bool {
        let Some(hook) = &self.shared.hooks.fill_slot else {
            return false;
        };
        match self.call_result(|| hook(key)) {
            Some(html) => {
                out.push_str(&html);
                true
            }
            None => false,
        }
    }
}

impl HostExtension {
    /// The node's span in the units the hooks count. Byte spans pass
    /// through; other units go through an index of the source, built
    /// once per source and render, so converting every hooked node's
    /// span costs about as much as reading the source once.
    fn span_in_units(&self, node: &CoreNode<'_>) -> (usize, usize) {
        let (start, end) = (node.span.start, node.span.end);
        if self.shared.hooks.span_units == SpanUnits::Bytes {
            return (start, end);
        }
        let mut cached = self
            .offsets
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let fresh = cached
            .as_ref()
            .is_none_or(|index| !index.indexes(node.source, self.shared.hooks.span_units));
        if fresh {
            *cached = Some(OffsetIndex::new(node.source, self.shared.hooks.span_units));
        }
        let index = cached.as_ref().expect("built above");
        (
            index.convert(node.source, start),
            index.convert(node.source, end),
        )
    }
}

/// Converts byte offsets in one source to UTF-16 code units or
/// characters: the count at the first character boundary of every
/// 64-byte block, so a conversion counts at most one block's
/// characters.
struct OffsetIndex {
    /// The source's address and length: which source this indexes.
    /// A render clears the index before it starts, so no other source
    /// can take this one's address while the index lives.
    source: (usize, usize),
    units: SpanUnits,
    /// Empty for an ASCII source, where every unit is one byte.
    marks: Vec<(usize, usize)>,
}

impl OffsetIndex {
    const BLOCK: usize = 64;

    fn new(source: &str, units: SpanUnits) -> Self {
        let mut marks = Vec::new();
        if !source.is_ascii() {
            marks.reserve(source.len() / Self::BLOCK + 1);
            let mut counted = 0;
            for (at, ch) in source.char_indices() {
                while marks.len() * Self::BLOCK <= at {
                    marks.push((at, counted));
                }
                counted += Self::width(units, ch);
            }
        }
        Self {
            source: (source.as_ptr() as usize, source.len()),
            units,
            marks,
        }
    }

    fn width(units: SpanUnits, ch: char) -> usize {
        match units {
            SpanUnits::Utf16 => ch.len_utf16(),
            SpanUnits::Chars => 1,
            SpanUnits::Bytes => ch.len_utf8(),
        }
    }

    fn indexes(&self, source: &str, units: SpanUnits) -> bool {
        self.source == (source.as_ptr() as usize, source.len()) && self.units == units
    }

    /// `offset` in units: clamped to the source and moved back to a
    /// character boundary, since an extension may set any span.
    fn convert(&self, source: &str, offset: usize) -> usize {
        let mut offset = offset.min(source.len());
        while !source.is_char_boundary(offset) {
            offset -= 1;
        }
        if self.marks.is_empty() {
            return offset;
        }
        // The block's mark is at its first boundary, and `offset` is a
        // boundary of it or past every mark, so the mark is not after it.
        let block = (offset / Self::BLOCK).min(self.marks.len() - 1);
        let (from, counted) = self.marks[block];
        counted
            + source[from..offset]
                .chars()
                .map(|ch| Self::width(self.units, ch))
                .sum::<usize>()
    }
}

// ---------------------------------------------------------------------------
// Decision conversion and small helpers.
// ---------------------------------------------------------------------------

/// How many bytes of the line before the trigger byte, and from it on,
/// a host's `inline-trigger` hook sees at most (decision 0094).
const TRIGGER_CONTEXT: usize = 4096;

/// Half the trigger context: stepping the window in `TRIGGER_STEP`
/// chunks keeps at most `TRIGGER_CONTEXT` bytes on each side of the
/// cursor and at least `TRIGGER_STEP` bytes of lookbehind/lookahead
/// (up to the line's ends), while sharing one window and one `line_id`
/// across every trigger in each 2 KiB stretch.
const TRIGGER_STEP: usize = TRIGGER_CONTEXT / 2;

/// A window of `line` around `at` with at most `TRIGGER_CONTEXT` bytes
/// on each side, cut at UTF-8 character boundaries. Returns
/// `(window, offset_in_window, start, end)`.
fn trigger_window(line: &str, at: usize) -> (&str, usize, usize, usize) {
    let at = at.min(line.len());
    let (mut start, mut end) = if line.len() <= TRIGGER_CONTEXT {
        (0, line.len())
    } else {
        let chunk = at / TRIGGER_STEP;
        let start = chunk.saturating_sub(1) * TRIGGER_STEP;
        let end = (chunk + 2).saturating_mul(TRIGGER_STEP).min(line.len());
        (start, end)
    };
    while !line.is_char_boundary(start) {
        start += 1;
    }
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    (&line[start..end], at - start, start, end)
}

/// Reads a `block-start` decision the C surface wrote, validating its
/// tags and spans; a malformed decision is an error.
unsafe fn start_from_c(decision: &ZMarkStartDecision) -> Result<StartDecision, String> {
    let consume = match decision.tag {
        ZMARK_START_WHOLE_LINE => StartConsume::WholeLine,
        ZMARK_START_COLUMNS => StartConsume::Columns(decision.columns),
        ZMARK_START_REST => StartConsume::Rest,
        ZMARK_START_CLAIM => StartConsume::Claim(decision.columns),
        tag => return Err(format!("block-start: the unknown consume tag {tag}")),
    };
    // SAFETY: the caller's contract — the decision's attribute array
    // and spans are valid reads.
    let attrs = unsafe { read_attrs(decision.attrs, decision.attrs_len) }
        .ok_or_else(|| "block-start: a malformed attribute list".to_string())?;
    if matches!(consume, StartConsume::Claim(_)) {
        return Ok(StartDecision {
            consume,
            kind: String::new(),
            attrs,
        });
    }
    // SAFETY: as above.
    let kind =
        unsafe { read_str(&decision.kind) }.map_err(|reason| format!("block-start: {reason}"))?;
    Ok(StartDecision {
        consume,
        kind: kind.to_owned(),
        attrs,
    })
}

/// Reads a `block-continue` decision the C surface wrote; an unknown
/// tag is an error.
fn continue_from_c(decision: &ZMarkContinueDecision) -> Result<ContinueDecision, String> {
    match decision.tag {
        ZMARK_CONTINUE_KEEP => Ok(ContinueDecision::Keep(match decision.columns {
            u32::MAX => ContinueConsume::WholeLine,
            columns => ContinueConsume::Columns(columns),
        })),
        ZMARK_CONTINUE_CLOSE_LINE => Ok(ContinueDecision::CloseLine),
        tag => Err(format!("block-continue: the unknown tag {tag}")),
    }
}

/// Reads an `inline-bracket` decision the C surface wrote: a claim,
/// `None` for one that leaves the group as text, or an error for a
/// malformed one.
unsafe fn bracket_from_c(decision: &ZMarkInlineDecision) -> Result<Option<BracketClaim>, String> {
    match decision.tag {
        // `literal` and `delimiter` leave the group as text, the way
        // tier 2 declines them.
        ZMARK_INLINE_LITERAL | ZMARK_INLINE_DELIMITER => Ok(None),
        ZMARK_INLINE_NODE => {
            // SAFETY: the caller's contract — the decision's kind span and
            // attribute array are valid reads.
            let kind = unsafe { read_str(&decision.kind) }
                .map_err(|reason| format!("inline-bracket: {reason}"))?
                .to_owned();
            // The bracket claim carries typed attributes the same way a block
            // start does.
            let attrs = unsafe { read_attrs(decision.attrs, decision.attrs_len) }
                .ok_or_else(|| "inline-bracket: a malformed attribute list".to_string())?;
            Ok(Some(BracketClaim {
                kind,
                attrs,
                end: decision.end,
            }))
        }
        tag => Err(format!("inline-bracket: unknown decision tag {tag}")),
    }
}

/// Reads the `zmark_rendered` the C surface's `hook` wrote; a tag that
/// is not HTML or a bad span is an error.
unsafe fn rendered_from_c(hook: &str, rendered: &ZMarkRendered) -> Result<String, String> {
    if rendered.tag != ZMARK_OUT_HTML {
        return Err(format!("the {hook} hook returned a malformed rendering"));
    }
    // SAFETY: the caller's contract — the rendering's span is a valid
    // read.
    unsafe { read_str(&rendered.html) }
        .map(str::to_owned)
        .map_err(|reason| format!("render: {reason}"))
}

/// Reads an attribute array the C surface wrote, as typed values.
///
/// # Safety
/// `attrs` must be a valid read of `len` entries — the caller's
/// contract — and each entry's spans must be valid reads.
unsafe fn read_attrs(attrs: *const ZMarkAttr, len: usize) -> Option<Vec<(Name, AttrValue)>> {
    if len == 0 {
        return Some(Vec::new());
    }
    // SAFETY: the caller's contract — `len` entries are valid reads.
    let entries = unsafe { checked_slice(attrs, len) }.ok()?;
    let mut out = Vec::with_capacity(entries.len().min(16));
    for entry in entries {
        let name = match unsafe { read_str(&entry.name) } {
            Ok(name) => name.to_owned(),
            Err(_) => return None,
        };
        let value = match entry.tag {
            ZMARK_ATTR_STR => match unsafe { read_str(&entry.text) } {
                Ok(text) => AttrValue::Str(text.to_owned()),
                Err(_) => return None,
            },
            ZMARK_ATTR_INT => AttrValue::Int(entry.number),
            ZMARK_ATTR_BOOL => AttrValue::Bool(entry.number != 0),
            _ => return None,
        };
        out.push((name.into(), value));
    }
    Some(out)
}

/// Builds the C surface's attribute array from display-form pairs, each
/// a string whatever type the attribute had.
fn attrs_to_c(attrs: &[(String, String)]) -> Vec<ZMarkAttr> {
    attrs
        .iter()
        .map(|(name, value)| ZMarkAttr {
            name: span_of(name.as_bytes()),
            tag: ZMARK_ATTR_STR,
            number: 0,
            text: span_of(value.as_bytes()),
        })
        .collect()
}

/// Builds the C surface's attribute array from typed pairs.
fn typed_attrs_to_c(attrs: &[(Name, AttrValue)]) -> Vec<ZMarkAttr> {
    attrs
        .iter()
        .map(|(name, value)| match value {
            AttrValue::Str(text) => ZMarkAttr {
                name: span_of(name.as_bytes()),
                tag: ZMARK_ATTR_STR,
                number: 0,
                text: span_of(text.as_bytes()),
            },
            AttrValue::Int(number) => ZMarkAttr {
                name: span_of(name.as_bytes()),
                tag: ZMARK_ATTR_INT,
                number: *number,
                text: ZMarkSpan {
                    data: std::ptr::null(),
                    len: 0,
                },
            },
            AttrValue::Bool(flag) => ZMarkAttr {
                name: span_of(name.as_bytes()),
                tag: ZMARK_ATTR_BOOL,
                number: i64::from(*flag),
                text: ZMarkSpan {
                    data: std::ptr::null(),
                    len: 0,
                },
            },
        })
        .collect()
}

/// A borrowed span over `bytes`, valid for the call it is passed in.
fn span_of(bytes: &[u8]) -> ZMarkSpan {
    ZMarkSpan {
        data: bytes.as_ptr(),
        len: bytes.len(),
    }
}

/// The engine-provided fetch a render-override hook pulls children
/// with: child `i`'s pre-rendered HTML, copied into `out`. A negative
/// return means the index is past the last child, which is how the
/// host stops.
unsafe extern "C" fn fetch_children(ctx: *mut c_void, index: u32, out: *mut ZMarkSpan) -> i32 {
    if ctx.is_null() || out.is_null() {
        return -1;
    }
    // SAFETY: `render_override` passes a pointer to a live `&[String]`
    // for the duration of the hook call.
    let children = unsafe { *(ctx as *const &[String]) };
    match children.get(index as usize) {
        Some(html) => {
            // SAFETY: `out` was checked non-null and is writable.
            unsafe {
                (*out).data = html.as_ptr();
                (*out).len = html.len();
            }
            0
        }
        None => -1,
    }
}

/// A node attribute's value in display form: a string value passes
/// through; the typed values render as their Rust display, the way the
/// declarative tier's templates interpolate an `{attr}`.
fn attr_string(value: &AttrValue) -> String {
    match value {
        AttrValue::Str(text) => text.clone(),
        AttrValue::Int(number) => number.to_string(),
        AttrValue::Bool(flag) => flag.to_string(),
    }
}

/// The line's bytes as text. The parser cuts `line` at ASCII bytes —
/// the scanner positions — so the slice is valid UTF-8 and the lossy
/// conversion borrows; a hook never sees invalid text because of the
/// engine.
fn lossy(line: &[u8]) -> Cow<'_, str> {
    String::from_utf8_lossy(line)
}

/// Sets a start decision's typed attributes on a freshly opened
/// extension node. The node was created with empty attributes, so the
/// decision's list becomes the node's list, in the decision's order.
fn set_typed_attrs(arena: &mut Arena<'_>, node: NodeId, attrs: Vec<(Name, AttrValue)>) {
    if attrs.is_empty() {
        return;
    }
    let mut ext = match arena.kind(node) {
        Node::Extension(ext) => ext.clone(),
        _ => return,
    };
    ext.attrs.extend(attrs);
    arena.set_kind(node, Node::Extension(ext));
}

/// Sets typed attributes on any node, in order — the claim path, where
/// the node already carries its own data.
fn set_attrs_on(arena: &mut Arena<'_>, node: NodeId, attrs: Vec<(Name, AttrValue)>) {
    for (name, value) in attrs {
        arena.set_attr(node, name, value);
    }
}

#[cfg(test)]
mod tests {
    use super::{OffsetIndex, SpanUnits, TRIGGER_CONTEXT, TRIGGER_STEP, trigger_window};

    /// What a host's trigger hook can count on (docs/extensions/api.md,
    /// Limits): the whole line when it is 4 KiB or shorter, and on a
    /// longer line every whole character within 2 KiB of the trigger
    /// byte on each side, but never more than 4 KiB on either side.
    /// The cursors sit around each 2 KiB step, where the window moves
    /// and the guarantee is tightest, and at both ends of the line.
    #[test]
    fn a_trigger_window_holds_every_character_within_two_kib() {
        let mut lines = vec![
            String::new(),
            "a".repeat(TRIGGER_CONTEXT),
            "a".repeat(TRIGGER_CONTEXT + 1),
            "a".repeat(5 * TRIGGER_STEP + 7),
        ];
        for wide in ["é", "€", "😀"] {
            for shift in 0..4 {
                lines.push("a".repeat(shift) + &wide.repeat(3 * TRIGGER_CONTEXT / wide.len()));
            }
        }
        for line in &lines {
            let mut cursors: Vec<usize> = (0..=line.len() / TRIGGER_STEP + 1)
                .flat_map(|step| {
                    (0..9).map(move |nudge| (step * TRIGGER_STEP + nudge).saturating_sub(4))
                })
                .chain(line.len().saturating_sub(4)..=line.len())
                .filter(|&at| at <= line.len() && line.is_char_boundary(at))
                .collect();
            cursors.dedup();
            for at in cursors {
                let (window, offset, start, end) = trigger_window(line, at);
                assert_eq!(window.as_ptr(), line[start..].as_ptr());
                assert_eq!((window.len(), start + offset), (end - start, at));
                if line.len() <= TRIGGER_CONTEXT {
                    assert_eq!((start, end), (0, line.len()), "a short line is whole");
                    continue;
                }
                assert!(at - start <= TRIGGER_CONTEXT, "{at}: {start}..{end}");
                assert!(end - at <= TRIGGER_CONTEXT, "{at}: {start}..{end}");
                // The first character that begins within 2 KiB before
                // the cursor is in the window, and so is the last one
                // that ends within the trigger byte and 2 KiB after it.
                let mut first = at.saturating_sub(TRIGGER_STEP);
                while !line.is_char_boundary(first) {
                    first += 1;
                }
                let mut last = (at + 1 + TRIGGER_STEP).min(line.len());
                while !line.is_char_boundary(last) {
                    last -= 1;
                }
                assert!(start <= first && end >= last, "{at}: {start}..{end}");
            }
        }
    }

    /// Every offset of sources whose characters fall across the index's
    /// blocks in every way, and past the end, counts what stands before
    /// it, from the last character boundary.
    #[test]
    fn every_offset_converts_to_the_units_before_it() {
        let block = OffsetIndex::BLOCK;
        let mut sources = vec![String::new(), "plain".repeat(40), "é".to_string()];
        for wide in ["é", "€", "😀"] {
            for shift in 0..4 {
                sources.push("a".repeat(shift) + &wide.repeat(block));
                // One wide character at and around a block's edge.
                let before = "a".repeat(block - 1 + shift);
                sources.push(before.clone() + wide + &before);
            }
        }
        for source in &sources {
            for units in [SpanUnits::Utf16, SpanUnits::Chars, SpanUnits::Bytes] {
                let index = OffsetIndex::new(source, units);
                for offset in 0..source.len() + 3 {
                    let mut at = offset.min(source.len());
                    while !source.is_char_boundary(at) {
                        at -= 1;
                    }
                    let expected = match units {
                        SpanUnits::Utf16 => source[..at].encode_utf16().count(),
                        SpanUnits::Chars => source[..at].chars().count(),
                        SpanUnits::Bytes => at,
                    };
                    assert_eq!(
                        index.convert(source, offset),
                        expected,
                        "{units:?} {offset} {source:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn an_index_answers_for_its_own_source_and_units() {
        let (one, other) = ("é one".to_string(), "é two".to_string());
        let index = OffsetIndex::new(&one, SpanUnits::Utf16);
        assert!(index.indexes(&one, SpanUnits::Utf16));
        assert!(!index.indexes(&one, SpanUnits::Chars));
        assert!(!index.indexes(&other, SpanUnits::Utf16));
        assert!(!index.indexes(&one[..3], SpanUnits::Utf16));
    }
}
