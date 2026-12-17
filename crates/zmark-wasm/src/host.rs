//! Host extensions: JavaScript callbacks at the engine's hook points,
//! the same vocabulary the tier-2 adapter exposes and the other bindings
//! share. In the full module only; the page-load module `pkg/html/`
//! renders the built-ins alone (decision 0075).

use std::sync::Arc;

use js_sys::{Array, Function, Object, Reflect};
use wasm_bindgen::prelude::*;
use zmark_ffi::safe::{
    AttrValue, BeginRenderHook, BracketClaim, BracketHook, CloseHook, ContinueConsume,
    ContinueDecision, ContinueHook, CoreNode, FillSlotHook, HostExtension as SafeHostExtension,
    HostHooks, Incremental, InitHook, KindDecl, LookHook, NodeClaim, OptionDecl, OptionValue,
    OverrideHook, PostHook, RenderKindHook, RenderNodeHook, SpanUnits, StartConsume, StartDecision,
    StartHook, SuffixHook, TriggerDecision, TriggerHook, incremental_from_name,
};

use crate::{declined, js_message, option_from_js, table_call, table_index};

/// Reads one field from a plain object; absent, `null`, or an
/// unreachable read (plain objects only) is `None`.
fn field(object: &Object, name: &str) -> Option<JsValue> {
    let value = Reflect::get(object, &JsValue::from(name)).ok()?;
    if declined(&value) { None } else { Some(value) }
}

/// Reads one required field from a plain object, naming the owner in
/// the error.
fn require_field(object: &Object, name: &str, owner: &str) -> Result<JsValue, String> {
    match field(object, name) {
        Some(value) => Ok(value),
        None => Err(format!("{owner} needs a `{name}`")),
    }
}

/// The option values as `init` receives them: a plain object from
/// option name to value.
fn options_to_js(values: &[(String, OptionValue)]) -> JsValue {
    let object = Object::new();
    for (name, value) in values {
        let value = match value {
            OptionValue::String(text) => JsValue::from(text.as_str()),
            OptionValue::Bool(flag) => JsValue::from(*flag),
            OptionValue::Number(number) => JsValue::from(*number),
        };
        // Setting a property on a fresh plain object cannot fail.
        let _ = Reflect::set(&object, &JsValue::from(name.as_str()), &value);
    }
    object.into()
}

/// Reads the declared options: an object from option name to default.
fn option_decls_from_js(value: &JsValue) -> Result<Vec<OptionDecl>, String> {
    let object = Object::try_from(value)
        .ok_or_else(|| "the extension's `options` must be an object".to_string())?;
    let mut out = Vec::new();
    for entry in Object::entries(object).iter() {
        let pair = Array::from(&entry);
        let name = pair
            .get(0)
            .as_string()
            .ok_or_else(|| "every option name must be a string".to_string())?;
        let default = option_from_js(&pair.get(1))
            .map_err(|message| format!("option `{name}`: {message}"))?;
        out.push(OptionDecl { name, default });
    }
    Ok(out)
}

/// Reads one attribute value: a boolean, an integral number, or a
/// string.
fn attr_from_js(value: &JsValue) -> Result<AttrValue, String> {
    if let Some(flag) = value.as_bool() {
        return Ok(AttrValue::Bool(flag));
    }
    if let Some(number) = value.as_f64() {
        if number.is_finite() && number.fract() == 0.0 {
            // Checked above: integral and finite, so the cast only
            // loses precision past 2^53, where a JS number cannot be
            // exact anyway.
            #[allow(clippy::cast_possible_truncation)]
            return Ok(AttrValue::Int(number as i64));
        }
        return Err("must be an integer".to_string());
    }
    if let Some(text) = value.as_string() {
        return Ok(AttrValue::Str(text));
    }
    Err("must be a string, number or boolean".to_string())
}

/// Reads a mapping of attribute names to values, in the mapping's
/// order.
fn attrs_from_js(value: &JsValue) -> Result<Vec<(zmark_ffi::safe::Name, AttrValue)>, String> {
    let mapping = Object::try_from(value)
        .ok_or_else(|| "the attributes must be a mapping from names to values".to_string())?;
    let mut attrs = Vec::new();
    for entry in Object::entries(mapping).iter() {
        let pair = entry
            .dyn_into::<Array>()
            .map_err(|_| "the attributes must be a mapping from names to values".to_string())?;
        let name = pair
            .get(0)
            .as_string()
            .ok_or_else(|| "every attribute name must be a string".to_string())?;
        let value = attr_from_js(&pair.get(1))
            .map_err(|message| format!("attribute {name:?}: {message}"))?;
        attrs.push((name.into(), value));
    }
    Ok(attrs)
}

/// Reads one column count: non-integers, negatives, and values past
/// `u32::MAX` are errors, the other bindings' strictness.
fn column_count(value: &JsValue, what: &str) -> Result<u32, String> {
    let number = value
        .as_f64()
        .ok_or_else(|| format!("the {what} count must be a number"))?;
    if !number.is_finite() || number < 0.0 || number.fract() != 0.0 || number > f64::from(u32::MAX)
    {
        return Err(format!("the {what} count must be a non-negative integer"));
    }
    // Checked above: integral, non-negative, in range.
    #[allow(clippy::cast_possible_truncation)]
    Ok(number as u32)
}

/// Reads a start consume: `"whole_line"` or `"rest"` on its own, or a
/// `["columns", n]` / `["claim", n]` pair.
fn start_consume_from_js(value: &JsValue) -> Result<StartConsume, String> {
    if let Some(text) = value.as_string() {
        return match text.as_str() {
            "whole_line" => Ok(StartConsume::WholeLine),
            "rest" => Ok(StartConsume::Rest),
            _ => Err(format!("unknown start consume `{text}`")),
        };
    }
    let array = value
        .clone()
        .dyn_into::<Array>()
        .map_err(|_| "the start consume must be a string or a [name, n] pair".to_string())?;
    let name = array
        .get(0)
        .as_string()
        .ok_or_else(|| "the start consume's first item must be `columns` or `claim`".to_string())?;
    let count = column_count(&array.get(1), &name)?;
    match name.as_str() {
        "columns" => Ok(StartConsume::Columns(count)),
        "claim" => Ok(StartConsume::Claim(count)),
        _ => Err(format!("unknown start consume `{name}`")),
    }
}

/// Reads a start decision: `{ consume, kind, attrs? }`.
fn start_from_js(answer: &JsValue) -> Result<StartDecision, String> {
    let answer = Object::try_from(answer)
        .ok_or_else(|| "the start decision must be an object".to_string())?;
    let consume = require_field(answer, "consume", "the start decision")?;
    let kind = require_field(answer, "kind", "the start decision")?
        .as_string()
        .ok_or_else(|| "the start decision's `kind` must be a string".to_string())?;
    let attrs = match field(answer, "attrs") {
        Some(value) => attrs_from_js(&value)?,
        None => Vec::new(),
    };
    Ok(StartDecision {
        consume: start_consume_from_js(&consume)?,
        kind,
        attrs,
    })
}

/// Reads a continue consume: `"whole_line"`, `"rest"`, or a
/// `["columns", n]` pair.
fn continue_consume_from_js(value: &JsValue) -> Result<ContinueConsume, String> {
    if let Some(text) = value.as_string() {
        return match text.as_str() {
            "whole_line" => Ok(ContinueConsume::WholeLine),
            "rest" => Ok(ContinueConsume::Rest),
            _ => Err(format!("unknown continue consume `{text}`")),
        };
    }
    let array = value
        .clone()
        .dyn_into::<Array>()
        .map_err(|_| "the continue consume must be a string or a [name, n] pair".to_string())?;
    let name = array
        .get(0)
        .as_string()
        .ok_or_else(|| "the continue consume's first item must be `columns`".to_string())?;
    if name != "columns" {
        return Err(format!("unknown continue consume `{name}`"));
    }
    Ok(ContinueConsume::Columns(column_count(
        &array.get(1),
        &name,
    )?))
}

/// Reads a continue decision: `{ consume }`, where the consume may be
/// `"close_line"`.
fn continue_from_js(answer: &JsValue) -> Result<ContinueDecision, String> {
    let answer = Object::try_from(answer)
        .ok_or_else(|| "the continue decision must be an object".to_string())?;
    let consume = require_field(answer, "consume", "the continue decision")?;
    if consume.as_string().as_deref() == Some("close_line") {
        return Ok(ContinueDecision::CloseLine);
    }
    Ok(ContinueDecision::Keep(continue_consume_from_js(&consume)?))
}

thread_local! {
    /// The line the last trigger hook call converted: which hook, the
    /// line's id, the JavaScript string, and the last byte offset with
    /// its UTF-16 count. Every trigger on a line reuses the string, and
    /// the count advances from the last offset, so a long line full of
    /// triggers costs one copy and one walk, not one per trigger.
    static TRIGGER_LINE: std::cell::RefCell<Option<TriggerLineCache>> = const { std::cell::RefCell::new(None) };
}

/// See `TRIGGER_LINE`.
struct TriggerLineCache {
    hook: usize,
    line_id: u64,
    text: JsValue,
    byte: usize,
    units: u32,
}

/// The JavaScript string for `text` and the UTF-16 offset of byte `at`
/// in it, reusing the cached copy while the hook and line are the same.
fn trigger_line(hook: usize, line_id: u64, text: &str, at: usize) -> (JsValue, u32) {
    TRIGGER_LINE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let fresh = !matches!(&*cache, Some(c) if c.hook == hook && c.line_id == line_id);
        if fresh {
            *cache = Some(TriggerLineCache {
                hook,
                line_id,
                text: JsValue::from(text),
                byte: 0,
                units: 0,
            });
        }
        let entry = cache.as_mut().expect("filled above");
        if at < entry.byte {
            entry.byte = 0;
            entry.units = 0;
        }
        entry.units = entry.units.saturating_add(utf16_len(&text[entry.byte..at]));
        entry.byte = at;
        (entry.text.clone(), entry.units)
    })
}

/// The length of `text` in UTF-16 code units.
fn utf16_len(text: &str) -> u32 {
    u32::try_from(text.encode_utf16().count()).unwrap_or(u32::MAX)
}

/// The byte length of the first `units` UTF-16 code units of `text`:
/// a count that ends inside a surrogate pair takes the whole
/// character, and a count past the end takes the whole text (`u32::MAX`
/// stays the "everything" a claim may ask for).
fn utf16_to_bytes(text: &str, units: u32) -> u32 {
    let mut seen = 0u32;
    for (at, ch) in text.char_indices() {
        if seen >= units {
            return u32::try_from(at).unwrap_or(u32::MAX);
        }
        seen += u32::try_from(ch.len_utf16()).unwrap_or(2);
    }
    if units == u32::MAX {
        u32::MAX
    } else {
        u32::try_from(text.len()).unwrap_or(u32::MAX)
    }
}

/// Reads a bracket claim: `{ kind, end, attrs? }`.
fn bracket_from_js(answer: &JsValue) -> Result<BracketClaim, String> {
    let answer = Object::try_from(answer)
        .ok_or_else(|| "the bracket claim must be an object".to_string())?;
    let kind = require_field(answer, "kind", "the bracket claim")?
        .as_string()
        .ok_or_else(|| "the bracket claim's `kind` must be a string".to_string())?;
    let end = require_field(answer, "end", "the bracket claim")?;
    let end = column_count(&end, "end")?;
    let attrs = match field(answer, "attrs") {
        Some(value) => attrs_from_js(&value)?,
        None => Vec::new(),
    };
    Ok(BracketClaim { kind, end, attrs })
}

/// Reads an inline-trigger answer: a kind name tags the delimiter run
/// at the cursor; `{ kind, take, attrs? }` claims `take` UTF-16 code
/// units from the cursor as one node; `{ kind, open, attrs? }` takes
/// `open` units ending with `[` as a bracket's marker, and the content
/// up to the matching `]` becomes the node's children.
fn trigger_from_js(answer: &JsValue) -> Result<TriggerDecision, String> {
    if let Some(kind) = answer.as_string() {
        return Ok(TriggerDecision::Delimiter(kind));
    }
    let answer = Object::try_from(answer).ok_or_else(|| {
        "the inline-trigger answer must be a kind name, a claim object or null".to_string()
    })?;
    let kind = require_field(answer, "kind", "the trigger claim")?
        .as_string()
        .ok_or_else(|| "the trigger claim's `kind` must be a string".to_string())?;
    let attrs = match field(answer, "attrs") {
        Some(value) => attrs_from_js(&value)?,
        None => Vec::new(),
    };
    if let Some(open) = field(answer, "open") {
        if field(answer, "take").is_some() {
            return Err("the trigger claim has both `take` and `open`".to_string());
        }
        let take = column_count(&open, "open")?;
        return Ok(TriggerDecision::Bracket(NodeClaim { kind, attrs, take }));
    }
    let take = require_field(answer, "take", "the trigger claim")?;
    let take = column_count(&take, "take")?;
    Ok(TriggerDecision::Node(NodeClaim { kind, attrs, take }))
}

/// Reads the kinds `renderKind` renders: a list of kind names.
fn render_kinds_from_js(value: &JsValue) -> Result<Vec<String>, String> {
    let list = value
        .clone()
        .dyn_into::<Array>()
        .map_err(|_| "`renderKinds` must be a list of kind names".to_string())?;
    let mut out = Vec::new();
    for item in list.iter() {
        out.push(
            item.as_string()
                .ok_or_else(|| "every render kind must be a string".to_string())?,
        );
    }
    Ok(out)
}

/// Reads a hook's boolean answer: anything but `true` or `false` is an
/// error.
fn expect_bool(answer: JsValue, hook: &str) -> Result<bool, String> {
    answer
        .as_bool()
        .ok_or_else(|| format!("the {hook} hook must return true or false"))
}

/// Reads a hook's optional string answer: `null` or `undefined` is
/// `None`.
fn optional_string(answer: JsValue, hook: &str) -> Result<Option<String>, String> {
    if declined(&answer) {
        return Ok(None);
    }
    answer
        .as_string()
        .map(Some)
        .ok_or_else(|| format!("the {hook} hook must return a string or null"))
}

/// Builds a plain JS object from attribute name/value pairs, in order.
fn attrs_object<'a>(pairs: impl Iterator<Item = (&'a str, JsValue)>) -> JsValue {
    let mapping = Object::new();
    for (name, value) in pairs {
        // A plain object cannot fail to take a property.
        let _taken = Reflect::set(&mapping, &JsValue::from(name), &value);
    }
    mapping.into()
}

/// The value a declared attribute renders as: booleans as booleans,
/// integers as numbers, strings as strings.
fn value_to_js(value: &AttrValue) -> JsValue {
    match value {
        AttrValue::Bool(flag) => JsValue::from(*flag),
        AttrValue::Int(number) => {
            // JS numbers are f64; beyond 2^53 a JS number cannot be
            // exact anyway, so the cast loses nothing representable.
            #[allow(clippy::cast_precision_loss)]
            let number = *number as f64;
            JsValue::from(number)
        }
        AttrValue::Str(text) => JsValue::from(text.as_str()),
    }
}

/// Reads the attribute names a kind accepts: from a list shape, the
/// list itself; from a mapping shape, its `attrs` field.
fn kind_attrs(shape: &Object) -> Result<Vec<String>, String> {
    if shape.is_instance_of::<Array>() {
        return attr_names(&shape.clone().into());
    }
    match field(shape, "attrs") {
        Some(value) => attr_names(&value),
        None => Ok(Vec::new()),
    }
}

/// Reads a list of attribute names.
fn attr_names(value: &JsValue) -> Result<Vec<String>, String> {
    let list = value
        .clone()
        .dyn_into::<Array>()
        .map_err(|_| "the attribute names must be a list of strings".to_string())?;
    let mut names = Vec::new();
    for item in list.iter() {
        let name = item
            .as_string()
            .ok_or_else(|| "every attribute name must be a string".to_string())?;
        names.push(name);
    }
    Ok(names)
}

/// Reads one of a kind's optional boolean flags.
fn optional_flag(shape: &Object, name: &str) -> Result<bool, String> {
    match field(shape, name) {
        Some(value) => value
            .as_bool()
            .ok_or_else(|| format!("the kind's `{name}` flag must be a boolean")),
        None => Ok(false),
    }
}

/// One kind's declared shape: a mapping with optional `attrs`
/// (attribute names), `container` and `inline_text` flags, or just a
/// list of attribute names (an inline kind).
fn kind_decl(name: &str, shape: &Object) -> Result<KindDecl, String> {
    let (container, inline_text, attrs) = if shape.is_instance_of::<Array>() {
        (false, true, kind_attrs(shape)?)
    } else {
        (
            optional_flag(shape, "container")?,
            optional_flag(shape, "inline_text")?,
            kind_attrs(shape)?,
        )
    };
    Ok(KindDecl {
        kind: name.to_string(),
        container,
        inline_text,
        attrs,
    })
}

/// Reads the declared kinds: a mapping from kind names to shapes, or a
/// list of `[name, shape]` pairs.
fn kinds_from_js(value: &JsValue) -> Result<Vec<KindDecl>, String> {
    let mut out = Vec::new();
    if let Ok(list) = value.clone().dyn_into::<Array>() {
        for entry in list.iter() {
            let pair = entry
                .dyn_into::<Array>()
                .map_err(|_| "a kind entry must be a [name, shape] pair".to_string())?;
            let name = pair
                .get(0)
                .as_string()
                .ok_or_else(|| "every kind name must be a string".to_string())?;
            let shape_value = pair.get(1);
            let shape = Object::try_from(&shape_value)
                .ok_or_else(|| "a kind's shape must be an object".to_string())?;
            out.push(kind_decl(&name, shape)?);
        }
        return Ok(out);
    }
    let mapping = Object::try_from(value)
        .ok_or_else(|| "the kinds must be a mapping from names to shapes".to_string())?;
    for entry in Object::entries(mapping).iter() {
        let pair = entry
            .dyn_into::<Array>()
            .map_err(|_| "the kinds must be a mapping from names to shapes".to_string())?;
        let name = pair
            .get(0)
            .as_string()
            .ok_or_else(|| "every kind name must be a string".to_string())?;
        let shape_value = pair.get(1);
        let shape = Object::try_from(&shape_value)
            .ok_or_else(|| "a kind's shape must be an object".to_string())?;
        out.push(kind_decl(&name, shape)?);
    }
    Ok(out)
}

/// Reads the declared inline triggers: each one byte long.
fn triggers_from_js(value: &JsValue) -> Result<Vec<u8>, String> {
    let list = value
        .clone()
        .dyn_into::<Array>()
        .map_err(|_| "the triggers must be a list of one-character strings".to_string())?;
    let mut out = Vec::new();
    for trigger in list.iter() {
        let text = trigger
            .as_string()
            .ok_or_else(|| "every trigger must be a string".to_string())?;
        if text.len() != 1 {
            return Err(format!("an inline trigger must be one byte, got {text:?}"));
        }
        out.push(text.into_bytes()[0]);
    }
    Ok(out)
}

/// The optional JavaScript callbacks, by hook.
#[derive(Default)]
struct JsHooks {
    init: Option<Function>,
    block_start_look: Option<Function>,
    block_start: Option<Function>,
    block_continue: Option<Function>,
    block_close: Option<Function>,
    inline_trigger: Option<Function>,
    inline_bracket: Option<Function>,
    post_process: Option<Function>,
    render: Option<Function>,
    render_override: Option<Function>,
    render_kind: Option<Function>,
    begin_render: Option<Function>,
    document_suffix: Option<Function>,
    fill_slot: Option<Function>,
}

impl JsHooks {
    /// Reads the callbacks from the config's `hooks` object; an absent
    /// callback declines.
    fn from_config(hooks: &JsValue, extension: &str) -> Result<Self, String> {
        let hooks = Object::try_from(hooks)
            .ok_or_else(|| format!("{extension} hooks must be an object"))?;
        let read = |js_name: &str, rust_name: &str| -> Result<Option<Function>, String> {
            match field(hooks, js_name) {
                Some(value) => value
                    .dyn_into::<Function>()
                    .map(Some)
                    .map_err(|_| format!("the {rust_name} hook must be a function")),
                None => Ok(None),
            }
        };
        Ok(Self {
            init: read("init", "init")?,
            block_start_look: read("blockStartLook", "block-start-look")?,
            block_start: read("blockStart", "block-start")?,
            block_continue: read("blockContinue", "block-continue")?,
            block_close: read("blockClose", "block-close")?,
            inline_trigger: read("inlineTrigger", "inline-trigger")?,
            inline_bracket: read("inlineBracket", "inline-bracket")?,
            post_process: read("postProcess", "post-process")?,
            render: read("render", "render")?,
            render_override: read("renderOverride", "render-override")?,
            render_kind: read("renderKind", "render-kind")?,
            begin_render: read("beginRender", "begin-render")?,
            document_suffix: read("documentSuffix", "document-suffix")?,
            fill_slot: read("fillSlot", "fill-slot")?,
        })
    }

    /// Maps the callbacks onto the shared hooks shape, the same shape
    /// the Python binding fills. Every missing hook stays absent,
    /// which declines exactly like every other binding.
    ///
    /// The callbacks live in a per-thread table; the closures capture
    /// only their table indices, which keeps them `Send` and `Sync`
    /// the way the shared hooks shape requires. Each call clones its
    /// callback out of the table before calling it, so a hook may
    /// re-enter the engine: parse and render another document, or
    /// build another extension.
    fn to_hooks(&self) -> HostHooks {
        let init = self.init.as_ref().map(table_index);
        let block_start_look = self.block_start_look.as_ref().map(table_index);
        let block_start = self.block_start.as_ref().map(table_index);
        let block_continue = self.block_continue.as_ref().map(table_index);
        let block_close = self.block_close.as_ref().map(table_index);
        let inline_trigger = self.inline_trigger.as_ref().map(table_index);
        let inline_bracket = self.inline_bracket.as_ref().map(table_index);
        let post_process = self.post_process.as_ref().map(table_index);
        let render = self.render.as_ref().map(table_index);
        let render_override = self.render_override.as_ref().map(table_index);
        let render_kind = self.render_kind.as_ref().map(table_index);
        let begin_render = self.begin_render.as_ref().map(table_index);
        let document_suffix = self.document_suffix.as_ref().map(table_index);
        let fill_slot = self.fill_slot.as_ref().map(table_index);

        {
            let mut built = HostHooks::default();
            built.options = Vec::new();
            built.incremental = Incremental::FullParse;
            built.init = init.map(|index| -> InitHook {
                Box::new(move |values: &[(String, OptionValue)]| {
                    table_call(index)
                        .call1(&JsValue::UNDEFINED, &options_to_js(values))
                        .map(|_| ())
                        .map_err(js_message)
                })
            });
            built.block_start_look = block_start_look.map(|index| -> LookHook {
                Box::new(move |line: &str, indented: bool, column: u32| {
                    let hook = table_call(index);
                    expect_bool(
                        hook.call3(
                            &JsValue::UNDEFINED,
                            &JsValue::from(line),
                            &JsValue::from(indented),
                            &JsValue::from(column),
                        )
                        .map_err(js_message)?,
                        "block-start-look",
                    )
                })
            });
            built.block_start = block_start.map(|index| -> StartHook {
                Box::new(
                    move |line: &str, indented: bool, column: u32, container: Option<&str>| {
                        let hook = table_call(index);
                        let answer = hook
                            .call4(
                                &JsValue::UNDEFINED,
                                &JsValue::from(line),
                                &JsValue::from(indented),
                                &JsValue::from(column),
                                &container.map(JsValue::from).unwrap_or(JsValue::UNDEFINED),
                            )
                            .map_err(js_message)?;
                        if declined(&answer) {
                            return Ok(None);
                        }
                        start_from_js(&answer)
                            .map(Some)
                            .map_err(|message| format!("block-start: {message}"))
                    },
                )
            });
            built.block_continue = block_continue.map(|index| -> ContinueHook {
                Box::new(
                    move |line: &str, indented: bool, column: u32, blank: bool| {
                        let hook = table_call(index);
                        let answer = hook
                            .call4(
                                &JsValue::UNDEFINED,
                                &JsValue::from(line),
                                &JsValue::from(indented),
                                &JsValue::from(column),
                                &JsValue::from(blank),
                            )
                            .map_err(js_message)?;
                        if declined(&answer) {
                            return Ok(None);
                        }
                        continue_from_js(&answer)
                            .map(Some)
                            .map_err(|message| format!("block-continue: {message}"))
                    },
                )
            });
            built.block_close = block_close.map(|index| -> CloseHook {
                Box::new(move || {
                    let hook = table_call(index);
                    optional_string(
                        hook.call0(&JsValue::UNDEFINED).map_err(js_message)?,
                        "block-close",
                    )
                })
            });
            built.inline_trigger = inline_trigger.map(|index| -> TriggerHook {
                Box::new(move |text: &str, column: u32, line_id: u64| {
                    let hook = table_call(index);
                    // The cursor and a claim's `take` cross in UTF-16
                    // code units, the units a JS string indexes by.
                    let mut at = (column as usize).min(text.len());
                    while !text.is_char_boundary(at) {
                        at -= 1;
                    }
                    let (line, units) = trigger_line(index, line_id, text, at);
                    let answer = hook
                        .call2(&JsValue::UNDEFINED, &line, &JsValue::from(units))
                        .map_err(js_message)?;
                    if declined(&answer) {
                        return Ok(None);
                    }
                    let decision = trigger_from_js(&answer)
                        .map_err(|message| format!("inline-trigger: {message}"))?;
                    Ok(Some(match decision {
                        TriggerDecision::Node(mut claim) => {
                            claim.take = utf16_to_bytes(&text[at..], claim.take);
                            TriggerDecision::Node(claim)
                        }
                        TriggerDecision::Bracket(mut claim) => {
                            claim.take = utf16_to_bytes(&text[at..], claim.take);
                            TriggerDecision::Bracket(claim)
                        }
                        delimiter @ TriggerDecision::Delimiter(_) => delimiter,
                    }))
                })
            });
            built.inline_bracket = inline_bracket.map(|index| -> BracketHook {
                Box::new(move |text: &str| {
                    let hook = table_call(index);
                    let answer = hook
                        .call1(&JsValue::UNDEFINED, &JsValue::from(text))
                        .map_err(js_message)?;
                    if declined(&answer) {
                        return Ok(None);
                    }
                    let mut claim = bracket_from_js(&answer)
                        .map_err(|message| format!("inline-bracket: {message}"))?;
                    // `end` counts UTF-16 code units, as JS strings do.
                    claim.end = utf16_to_bytes(text, claim.end);
                    Ok(Some(claim))
                })
            });
            built.post_process = post_process.map(|index| -> PostHook {
                Box::new(move |text: &str| {
                    let hook = table_call(index);
                    optional_string(
                        hook.call1(&JsValue::UNDEFINED, &JsValue::from(text))
                            .map_err(js_message)?,
                        "post-process",
                    )
                })
            });
            built.render = render.map(|index| -> RenderNodeHook {
                Box::new(
                    move |kind: &str, attrs: &[(String, String)], children: &str| {
                        let hook = table_call(index);
                        let mapping = attrs
                            .iter()
                            .map(|(name, value)| (name.as_str(), JsValue::from(value.as_str())))
                            .collect::<Vec<_>>();
                        let answer = hook
                            .call3(
                                &JsValue::UNDEFINED,
                                &JsValue::from(kind),
                                &attrs_object(mapping.into_iter()),
                                &JsValue::from(children),
                            )
                            .map_err(js_message)?;
                        if declined(&answer) {
                            return Ok(None);
                        }
                        answer
                            .as_string()
                            .map(Some)
                            .ok_or_else(|| {
                                "the render hook must return a string or null".to_string()
                            })
                            .map_err(|message| format!("render: {message}"))
                    },
                )
            });
            built.render_override = render_override.map(|index| -> OverrideHook {
                Box::new(
                    move |node: &CoreNode<'_>, children: &[String], out: &mut String| {
                        let hook = table_call(index);
                        let attrs = node
                            .attrs
                            .iter()
                            .map(|(name, value)| (name.as_str(), value_to_js(value)))
                            .collect::<Vec<_>>();
                        let list = children
                            .iter()
                            .map(|text| JsValue::from(text.as_str()))
                            .collect::<Array>();
                        let answer = hook
                            .call3(
                                &JsValue::UNDEFINED,
                                &JsValue::from(node.kind),
                                &attrs_object(attrs.into_iter()),
                                &list.into(),
                            )
                            .map_err(js_message)?;
                        if declined(&answer) {
                            return Ok(false);
                        }
                        let text = answer.as_string().ok_or_else(|| {
                            "the render-override hook must return a string or null".to_string()
                        })?;
                        out.push_str(&text);
                        Ok(true)
                    },
                )
            });
            // The declared data is set by `HostExtension::to_extension`.
            built.front_matter_delimiter = None;
            built.render_kinds = Vec::new();
            built.span_units = SpanUnits::Utf16;
            built.render_kind = render_kind.map(|index| -> RenderKindHook {
                Box::new(
                    move |node: &CoreNode<'_>,
                          span: (usize, usize),
                          children: &[(String, String)]| {
                        let hook = table_call(index);
                        let attrs = node
                            .attrs
                            .iter()
                            .map(|(name, value)| (name.as_str(), value_to_js(value)))
                            .collect::<Vec<_>>();
                        let list = children
                            .iter()
                            .map(|(kind, html)| {
                                let pair = Array::new();
                                pair.push(&JsValue::from(kind.as_str()));
                                pair.push(&JsValue::from(html.as_str()));
                                JsValue::from(pair)
                            })
                            .collect::<Array>();
                        let range = Array::new();
                        range.push(&JsValue::from(span.0 as f64));
                        range.push(&JsValue::from(span.1 as f64));
                        optional_string(
                            hook.call4(
                                &JsValue::UNDEFINED,
                                &JsValue::from(node.kind),
                                &attrs_object(attrs.into_iter()),
                                &list.into(),
                                &range.into(),
                            )
                            .map_err(js_message)?,
                            "render-kind",
                        )
                    },
                )
            });
            built.begin_render = begin_render.map(|index| -> BeginRenderHook {
                Box::new(move || {
                    table_call(index)
                        .call0(&JsValue::UNDEFINED)
                        .map(|_| ())
                        .map_err(js_message)
                })
            });
            built.document_suffix = document_suffix.map(|index| -> SuffixHook {
                Box::new(move || {
                    optional_string(
                        table_call(index)
                            .call0(&JsValue::UNDEFINED)
                            .map_err(js_message)?,
                        "document-suffix",
                    )
                })
            });
            built.fill_slot = fill_slot.map(|index| -> FillSlotHook {
                Box::new(move |key: &str| {
                    optional_string(
                        table_call(index)
                            .call1(&JsValue::UNDEFINED, &JsValue::from(key))
                            .map_err(js_message)?,
                        "fill-slot",
                    )
                })
            });
            built
        }
    }
}

/// A host extension: JavaScript callbacks the engine calls at its
/// extension points, the tier-3 counterpart of a built-in. Register
/// it on `Options` with `enableHost`.
///
/// The config is a plain object: `{ name, kinds?, triggers?, options?,
/// incremental?, hooks? }`. `options` maps an option name to its
/// default (a string, boolean or number); `Options.setExtensionOption`
/// sets a value and `init` receives them all. `incremental` is
/// `"block_local"` or `"block_local_pass"` when the hooks keep no state
/// between top-level blocks, so editor updates stay incremental; the
/// default, `"full_parse"`, is always correct.
/// `kinds` maps a kind name to a shape — a mapping with optional
/// `attrs` (attribute names), `container` and `inline_text` flags, or
/// just a list of attribute names (an inline kind) — and `triggers`
/// is a list of one-character strings. Both are validated when the
/// extension is enabled, as a manifest would be.
///
/// `frontMatter` claims a front matter delimiter such as `"---"`, and
/// `renderKinds` lists the node kinds `renderKind` renders: core kinds
/// such as `"link"`, `"paragraph"` or `"inline_html"`, or another
/// extension's kinds.
///
/// `hooks` is an object of optional functions: `init(options)`,
/// `blockStartLook(line, indented, column)`, `blockStart(line,
/// indented, column, container)`, `blockContinue(line, indented,
/// column, blank)`, `blockClose()`, `inlineTrigger(text, column)`,
/// `inlineBracket(text)`, `postProcess(text)`, `render(kind, attrs,
/// children)`, `renderOverride(kind, attrs, children)`,
/// `renderKind(kind, attrs, children, span)`, `beginRender()`,
/// `documentSuffix()` and `fillSlot(key)`. `inlineTrigger` returns a
/// kind name to tag the delimiter run at the cursor, `{ kind, take,
/// attrs? }` to claim `take` characters from the cursor as one node,
/// or `{ kind, open, attrs? }` to take `open` characters ending with
/// `[` (such as `^[`) as a bracket whose content, up to the matching
/// `]` and across lines, becomes the node's children. Its `column`, a
/// claim's `take` and `open`, and a bracket claim's `end` count UTF-16
/// code units,
/// the way JS strings index, so `text.slice(column)` is the rest of
/// the line. `renderKind` sees the
/// node's data as attributes, its children as `[kind, html]` pairs and
/// its `[start, end]` span in the source, in UTF-16 code units (so
/// `source.slice(start, end)` is the node as written), and returns the
/// node's HTML or `null` to let it render as usual. A render hook may
/// leave a slot, `"\0" + key + "\0"` (a key of 1 to 128 ASCII
/// letters, digits, `-`, `_`, `.`, `:` and `/`); once the render is
/// over, `fillSlot(key)` returns its HTML, or `null` to let the next
/// extension fill it. A hook may parse and render another document.
/// An absent hook declines; a hook that throws surfaces as a parse
/// problem.
#[wasm_bindgen]
pub struct HostExtension {
    name: String,
    kinds: Vec<KindDecl>,
    triggers: Vec<u8>,
    options: Vec<OptionDecl>,
    incremental: Incremental,
    front_matter: Option<String>,
    render_kinds: Vec<String>,
    hooks: JsHooks,
}

#[wasm_bindgen]
impl HostExtension {
    /// Builds the extension from its config object.
    #[wasm_bindgen(constructor)]
    pub fn new(config: &JsValue) -> Result<Self, JsValue> {
        let config = Object::try_from(config)
            .ok_or_else(|| JsValue::from_str("the extension config must be an object"))?;
        let name = require_field(config, "name", "the extension")
            .and_then(|value| {
                value
                    .as_string()
                    .ok_or_else(|| "the extension's `name` must be a string".to_string())
            })
            .map_err(|message| JsValue::from_str(&message))?;
        let kinds = match field(config, "kinds") {
            Some(value) => kinds_from_js(&value).map_err(|message| JsValue::from_str(&message))?,
            None => Vec::new(),
        };
        let triggers = match field(config, "triggers") {
            Some(value) => {
                triggers_from_js(&value).map_err(|message| JsValue::from_str(&message))?
            }
            None => Vec::new(),
        };
        let options = match field(config, "options") {
            Some(value) => {
                option_decls_from_js(&value).map_err(|message| JsValue::from_str(&message))?
            }
            None => Vec::new(),
        };
        let incremental = match field(config, "incremental") {
            Some(value) => value
                .as_string()
                .and_then(|name| incremental_from_name(&name))
                .ok_or_else(|| {
                    JsValue::from_str(
                        "the extension's `incremental` must be full_parse, block_local or block_local_pass",
                    )
                })?,
            None => Incremental::FullParse,
        };
        let front_matter = match field(config, "frontMatter") {
            Some(value) => Some(value.as_string().ok_or_else(|| {
                JsValue::from_str("the extension's `frontMatter` must be a string")
            })?),
            None => None,
        };
        let render_kinds = match field(config, "renderKinds") {
            Some(value) => {
                render_kinds_from_js(&value).map_err(|message| JsValue::from_str(&message))?
            }
            None => Vec::new(),
        };
        let hooks = match field(config, "hooks") {
            Some(value) => JsHooks::from_config(&value, &name)
                .map_err(|message| JsValue::from_str(&message))?,
            None => JsHooks::default(),
        };
        Ok(Self {
            name,
            kinds,
            triggers,
            options,
            incremental,
            front_matter,
            render_kinds,
            hooks,
        })
    }

    /// The extension's name.
    #[wasm_bindgen(getter)]
    pub fn name(&self) -> String {
        self.name.clone()
    }

    /// Builds the shared extension the engine loads.
    pub(crate) fn to_extension(&self) -> Result<Arc<SafeHostExtension>, String> {
        let mut hooks = self.hooks.to_hooks();
        hooks.options = self.options.clone();
        hooks.incremental = self.incremental;
        hooks.front_matter_delimiter.clone_from(&self.front_matter);
        hooks.render_kinds.clone_from(&self.render_kinds);
        SafeHostExtension::from_hooks(
            self.name.clone(),
            self.kinds.clone(),
            self.triggers.clone(),
            hooks,
        )
        .map(Arc::new)
        .map_err(|error| error.to_string())
    }
}
