//! Tests for the WebAssembly sandbox in `zmark_ext_loader::sandbox`.
//!
//! Two kinds of tests run here: error-path tests that need no
//! component, and round-trip tests against `fixtures/minimal.wasm`, a
//! real tier-2 component whose hooks are deterministic probes (see the
//! guest source note in `docs/extensions/format.md`'s tier-2 section
//! and the module docs of `src/sandbox.rs`). The fixture is a component
//! built from a guest crate outside this repository: `init` accepts
//! exactly the kind `note`, `block-start-look` answers for `$$:` lines
//! and loops forever on `BURN` (the fuel probe), `inline-trigger`
//! returns a delimiter run for `*` and grows memory on `!` (the memory
//! probe), `inline-bracket` claims the group `hello`, `post-process`
//! rewrites `foo` to `bar`, and `render` wraps children in `<b>`.
//!
//! `fixtures/nohooks.wasm` is a valid component that exports nothing,
//! so loading it fails for lack of the hooks interface.
//! `fixtures/pollution.wasm` is a component that exports the hooks but
//! also imports a function, so instantiating it under the sandbox's
//! empty linker fails.
#![cfg(feature = "sandbox")]

use std::path::{Path, PathBuf};

use zmark_ext_loader::sandbox::{
    Consume, ContinueDecision, InlineAction, RenderedBlock, SandboxExtension,
};
use zmark_ext_loader::types::{KindEntry, OptionValue};

/// The loader's fuel cap: the most the sandbox ever grants per call.
const FUEL_CAP: u64 = 1_000_000_000;

/// The loader's memory cap, in WebAssembly pages.
const MEMORY_PAGES_CAP: u32 = 256;

/// The fixture component: a real tier-2 extension with probe hooks.
const MINIMAL: &[u8] = include_bytes!("fixtures/minimal.wasm");

/// A valid component that exports nothing.
const NO_HOOKS: &[u8] = include_bytes!("fixtures/nohooks.wasm");

/// A component that exports the hooks but also imports a function; the
/// sandbox's empty linker must refuse it.
const POLLUTED: &[u8] = include_bytes!("fixtures/pollution.wasm");

/// Writes `bytes` to a fresh file under the system temp directory and
/// returns its path; the caller removes it. The name is unique per
/// call, so tests running in parallel do not overwrite one another.
fn temp_file(name: &str, bytes: &[u8]) -> PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zmark-sbx-{}-{}-{name}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&path, bytes).expect("write temp file");
    path
}

/// Removes a temp file made by `temp_file`, ignoring absence.
fn remove(path: &Path) {
    let _ = std::fs::remove_file(path);
}

/// Loads `bytes` with the given limits from a temp file, standing in
/// for a component on disk.
fn load_fixture(bytes: &[u8], fuel: Option<u64>, memory_pages: Option<u32>) -> SandboxExtension {
    let name = if bytes.len() == MINIMAL.len() {
        "minimal.wasm"
    } else if bytes.len() == NO_HOOKS.len() {
        "nohooks.wasm"
    } else {
        "pollution.wasm"
    };
    let path = temp_file(name, bytes);
    let result = SandboxExtension::load(&path, fuel, memory_pages);
    remove(&path);
    result.expect("fixture component loads")
}

/// The `note` kind the fixture component's `init` accepts.
fn note_kind() -> KindEntry {
    KindEntry {
        kind: "note".to_owned(),
        container: true,
        inline_text: false,
        attrs: vec!["class".to_owned()],
    }
}

/// One kind entry with a name the fixture component rejects.
fn other_kind() -> KindEntry {
    KindEntry {
        kind: "other".to_owned(),
        container: false,
        inline_text: false,
        attrs: vec![],
    }
}

/// Options exercising every `option-value` variant.
fn all_options() -> Vec<(String, OptionValue)> {
    vec![
        ("label".to_owned(), OptionValue::String("hi".to_owned())),
        ("strict".to_owned(), OptionValue::Bool(true)),
        ("ratio".to_owned(), OptionValue::Number(0.5)),
    ]
}

#[test]
fn load_rejects_a_missing_file() {
    let missing = std::env::temp_dir().join(format!(
        "zmark-sbx-{}-no-such-component.wasm",
        std::process::id()
    ));
    let err = match SandboxExtension::load(&missing, None, None) {
        Err(err) => err,
        Ok(_) => panic!("a missing file must not load"),
    };
    assert_eq!(err.hook, "load");
    assert!(err.message.contains("cannot read"), "{err}");
}

#[test]
fn load_rejects_a_non_wasm_file() {
    let path = temp_file("not-wasm.wasm", b"this is not WebAssembly at all");
    let err = match SandboxExtension::load(&path, None, None) {
        Err(err) => err,
        Ok(_) => panic!("a non-wasm file must not load"),
    };
    remove(&path);
    assert_eq!(err.hook, "load");
    assert!(err.message.contains("invalid component"), "{err}");
}

#[test]
fn load_rejects_a_core_module() {
    // A valid core WebAssembly module (an empty one): the sandbox
    // accepts only components, so this is an invalid-component error,
    // not a successful load.
    let path = temp_file("core-module.wasm", b"\0asm\x01\0\0\0");
    let err = match SandboxExtension::load(&path, None, None) {
        Err(err) => err,
        Ok(_) => panic!("a core module must not load"),
    };
    remove(&path);
    assert_eq!(err.hook, "load");
    assert!(err.message.contains("invalid component"), "{err}");
}

#[test]
fn fixture_loads_and_checks() {
    let extension = load_fixture(MINIMAL, None, None);
    extension.check().expect("check passes");
    assert_eq!(extension.fuel(), FUEL_CAP);
    assert_eq!(extension.memory_pages(), MEMORY_PAGES_CAP);
}

#[test]
fn limits_are_clamped_to_the_loader_caps() {
    let extension = load_fixture(MINIMAL, Some(u64::MAX), Some(u32::MAX));
    assert_eq!(extension.fuel(), FUEL_CAP);
    assert_eq!(extension.memory_pages(), MEMORY_PAGES_CAP);
}

#[test]
fn init_receives_kinds_and_options() {
    let extension = load_fixture(MINIMAL, None, None);
    let mut instance = extension.instantiate().expect("instantiate");
    instance
        .init(&[note_kind()], &all_options())
        .expect("init accepts the declared kind");
    let err = instance.init(&[other_kind()], &[]).unwrap_err();
    assert_eq!(err.hook, "init");
    assert_eq!(err.message, "unexpected kind: other");
}

#[test]
fn block_hooks_round_trip() {
    let extension = load_fixture(MINIMAL, None, None);
    let mut instance = extension.instantiate().expect("instantiate");
    instance.init(&[note_kind()], &all_options()).expect("init");

    assert!(
        instance
            .block_start_look("$$: note", false, 0)
            .expect("look")
    );
    assert!(
        !instance
            .block_start_look("plain text", false, 0)
            .expect("look")
    );

    let start = instance
        .block_start("$$: note", false, 4, None)
        .expect("block-start call");
    let start = start.expect("the hook opens a block");
    assert_eq!(start.kind, "note");
    assert_eq!(start.attrs, vec![("class".to_owned(), "note".to_owned())]);
    assert_eq!(start.consume, Consume::Rest);
    assert_eq!(
        instance
            .block_start("plain text", false, 0, None)
            .expect("call"),
        None
    );

    let decision = instance
        .block_continue("more text", false, 0, false)
        .expect("block-continue call");
    assert_eq!(decision, Some(ContinueDecision::Keep(Consume::Rest)));
    assert_eq!(
        instance.block_continue("", false, 0, true).expect("call"),
        None
    );

    assert_eq!(instance.block_close().expect("call"), None::<RenderedBlock>);

    let html = instance
        .render("badge", &[], "<em>hi</em>")
        .expect("render call");
    assert_eq!(html, "<b><em>hi</em></b>");
    let err = instance.render("nope", &[], "").unwrap_err();
    assert_eq!(err.hook, "render");
    assert_eq!(err.message, "unknown kind");
}

#[test]
fn inline_hooks_round_trip() {
    let extension = load_fixture(MINIMAL, None, None);
    let mut instance = extension.instantiate().expect("instantiate");
    instance.init(&[note_kind()], &all_options()).expect("init");

    let action = instance.inline_trigger("*x", 0).expect("call");
    match action {
        Some(InlineAction::Delimiter { kind, end }) => {
            assert_eq!(kind, "em");
            assert_eq!(end, 1);
        }
        other => panic!("expected a delimiter decision, got {other:?}"),
    }
    assert_eq!(
        instance.inline_trigger("plain", 0).expect("call"),
        None::<InlineAction>
    );

    let action = instance.inline_bracket("hello").expect("call");
    match action {
        Some(InlineAction::Node { kind, attrs, end }) => {
            assert_eq!(kind, "badge");
            assert!(attrs.is_empty());
            assert_eq!(end, 5);
        }
        other => panic!("expected a node decision, got {other:?}"),
    }
    assert_eq!(
        instance.inline_bracket("bye").expect("call"),
        None::<InlineAction>
    );

    assert_eq!(
        instance.post_process("foo and foo").expect("call"),
        "bar and bar"
    );
}

#[test]
fn fuel_exhaustion_is_a_defined_error() {
    // Component-boundary calls cost thousands of fuel units through the
    // canonical ABI even for trivial work, so the budget that `init`
    // completes under is generous; the `BURN` probe loops forever and
    // exhausts any budget.
    let extension = load_fixture(MINIMAL, Some(100_000), None);
    let mut instance = extension.instantiate().expect("instantiate");
    instance
        .init(&[note_kind()], &all_options())
        .expect("init fits in the fuel");
    let err = instance.block_start_look("BURN", false, 0).unwrap_err();
    assert_eq!(err.hook, "block-start-look");
    assert_eq!(err.message, "fuel exhausted");
    // An error spends the instance: wasmtime refuses to re-enter a
    // component instance after a trap, so the engine abandons the parse
    // and drops the instance, and the next document starts from a
    // fresh instance of the same extension.
    drop(instance);
    let mut fresh = extension.instantiate().expect("instantiate");
    fresh.init(&[note_kind()], &all_options()).expect("init");
    assert!(!fresh.block_start_look("plain", false, 0).expect("call"));
}

#[test]
fn memory_limit_stops_growth() {
    // The fixture's initial memory is 17 pages, so 20 grants it; the
    // `!` trigger grows by the current size plus 64 pages, which is
    // past every limit at least as large as the initial memory.
    let extension = load_fixture(MINIMAL, None, Some(20));
    let mut instance = extension.instantiate().expect("instantiate");
    instance.init(&[note_kind()], &all_options()).expect("init");
    let err = instance.inline_trigger("!x", 0).unwrap_err();
    assert_eq!(err.hook, "inline-trigger");
    assert!(err.message.contains("memory limit exceeded"), "{err}");
}

#[test]
fn a_component_without_the_hooks_interface_fails_to_load() {
    let err = match SandboxExtension::from_bytes(NO_HOOKS, None, None) {
        Err(err) => err,
        Ok(_) => panic!("a component without the hooks must not load"),
    };
    assert_eq!(err.hook, "load");
    assert!(
        err.message
            .contains("does not export the `zmark:extension/hooks@1.0.0` interface"),
        "{err}"
    );
}

#[test]
fn a_component_with_imports_fails_to_instantiate() {
    let extension = match SandboxExtension::from_bytes(POLLUTED, None, None) {
        Ok(extension) => extension,
        Err(err) => panic!("the polluted component loads, but must not instantiate: {err}"),
    };
    let err = extension.check().unwrap_err();
    assert_eq!(err.hook, "instantiate");
}

/// A component whose nine hooks are all one function, written as
/// WebAssembly text: `core` is the body of its core module, and `lift`
/// the hook's type and how it is lifted. The sandbox checks a hook's
/// type only when it calls it, so the tests call the one they need.
fn text_component(core: &str, lift: &str) -> Vec<u8> {
    text_component_with("", "", core, lift)
}

/// [`text_component`] with `outside`, definitions beside its core module,
/// and `named`, the exports that name the types among them.
fn text_component_with(outside: &str, named: &str, core: &str, lift: &str) -> Vec<u8> {
    let exports: String = [
        "init",
        "block-start-look",
        "block-start",
        "block-continue",
        "block-close",
        "inline-trigger",
        "inline-bracket",
        "post-process",
        "render",
    ]
    .iter()
    .map(|name| format!("(export \"{name}\" (func $hook))"))
    .collect();
    let text = format!(
        r#"(component
            {outside}
            (core module $m
                (memory (export "mem") 1)
                (func (export "realloc") (param i32 i32 i32 i32) (result i32)
                    (i32.const 1024))
                {core})
            (core instance $i (instantiate $m))
            (func $hook {lift}
                (canon lift (core func $i "hook")
                    (memory (core memory $i "mem")) (realloc (core func $i "realloc"))))
            (instance $hooks {named} {exports})
            (export "zmark:extension/hooks@1.0.0" (instance $hooks)))"#
    );
    wat::parse_str(&text).expect("the test component is valid text")
}

/// The type of `post-process`: a string to a string.
const STRING_TO_STRING: &str = r#"(param "text" string) (result string)"#;

/// Calls `post-process` once on a fresh instance of `component` under
/// `pages` pages and returns the error it must end with.
fn post_process_error(component: &[u8], pages: u32) -> String {
    let extension =
        SandboxExtension::from_bytes(component, None, Some(pages)).expect("the component loads");
    let mut instance = extension.instantiate().expect("instantiate");
    let err = instance.post_process("x").unwrap_err();
    assert_eq!(err.hook, "post-process");
    err.message
}

#[test]
fn the_memory_limit_covers_all_of_a_components_memories() {
    // The hook grows a second and a third memory by six pages each: each
    // memory stays under the limit of ten, and the three together do not.
    let component = text_component(
        r#"(memory $b 0) (memory $c 0)
        (func (export "hook") (param i32 i32) (result i32)
            (drop (memory.grow $b (i32.const 6)))
            (drop (memory.grow $c (i32.const 6)))
            (i32.const 0))"#,
        STRING_TO_STRING,
    );
    assert_eq!(
        post_process_error(&component, 10),
        "memory limit exceeded: growing a memory by 393216 bytes with 196608 left"
    );
    let extension =
        SandboxExtension::from_bytes(&component, None, Some(13)).expect("the component loads");
    let mut instance = extension.instantiate().expect("instantiate");
    assert_eq!(instance.post_process("x").expect("call"), "");
}

#[test]
fn the_memory_limit_covers_a_components_tables() {
    // A table's entries live in the host's memory: ten million of them
    // are eighty megabytes, for one instruction.
    let component = text_component(
        r#"(table $t 1 funcref)
        (func (export "hook") (param i32 i32) (result i32)
            (drop (table.grow $t (ref.null func) (i32.const 10000000)))
            (i32.const 0))"#,
        STRING_TO_STRING,
    );
    let message = post_process_error(&component, 256);
    assert!(
        message.starts_with("memory limit exceeded: growing a table by "),
        "{message}"
    );
}

#[test]
fn growth_past_a_modules_own_maximum_is_the_modules_to_handle() {
    // `memory.grow` past the maximum the module declares answers -1, as
    // WebAssembly defines, and the hook goes on.
    let component = text_component(
        r#"(memory $b 0 1)
        (func (export "hook") (param i32 i32) (result i32)
            (if (i32.ne (memory.grow $b (i32.const 2)) (i32.const -1))
                (then unreachable))
            (i32.const 0))"#,
        STRING_TO_STRING,
    );
    let extension =
        SandboxExtension::from_bytes(&component, None, Some(8)).expect("the component loads");
    let mut instance = extension.instantiate().expect("instantiate");
    assert_eq!(instance.post_process("x").expect("call"), "");
}

#[test]
fn a_component_with_many_memories_does_not_start() {
    let core = "(memory 0)".repeat(20)
        + r#"(func (export "hook") (param i32 i32) (result i32) (i32.const 0))"#;
    let component = text_component(&core, STRING_TO_STRING);
    let extension =
        SandboxExtension::from_bytes(&component, None, None).expect("the component loads");
    let err = extension.check().unwrap_err();
    assert_eq!(err.hook, "instantiate");
}

#[test]
fn one_call_returns_no_more_than_the_memory_limit() {
    // Five hundred strings, all the same thirty-two kilobytes of the
    // component's one page: sixteen megabytes once they are copied out.
    let component = text_component(
        r#"(func (export "hook") (param i32 i32) (result i32)
            (local $at i32)
            (local.set $at (i32.const 32768))
            (loop $next
                (i32.store (local.get $at) (i32.const 0))
                (i32.store offset=4 (local.get $at) (i32.const 32768))
                (local.set $at (i32.add (local.get $at) (i32.const 8)))
                (br_if $next (i32.lt_u (local.get $at) (i32.const 36768))))
            (i32.store (i32.const 40000) (i32.const 32768))
            (i32.store (i32.const 40004) (i32.const 500))
            (i32.const 40000))"#,
        r#"(param "text" string) (result (list string))"#,
    );
    assert_eq!(
        post_process_error(&component, 16),
        "memory limit exceeded: the call returned more than the component may hold"
    );
}

#[test]
fn a_documents_calls_share_a_fuel_budget() {
    // Each call uses about nine tenths of the fuel it may, on one byte
    // of text. The budget is a hundred calls' fuel, and each call adds a
    // fiftieth of a call's.
    let component = text_component(
        r#"(func (export "hook") (param i32 i32) (result i32)
            (local $left i32)
            (local.set $left (i32.const 640000))
            (loop $next
                (local.set $left (i32.sub (local.get $left) (i32.const 1)))
                (br_if $next (local.get $left)))
            (i32.const 0))"#,
        STRING_TO_STRING,
    );
    let extension = SandboxExtension::from_bytes(&component, Some(5_000_000), None)
        .expect("the component loads");
    let mut instance = extension.instantiate().expect("instantiate");
    let (calls, err) = (0..)
        .find_map(|calls| instance.post_process("x").err().map(|err| (calls, err)))
        .expect("the budget ends");
    assert!((100..200).contains(&calls), "{calls} calls");
    assert_eq!(err.message, "fuel exhausted for the whole document");
}

#[test]
fn a_documents_calls_share_an_output_budget() {
    // Each call returns most of the component's one page.
    let component = text_component(
        r#"(func (export "hook") (param i32 i32) (result i32)
            (i32.store (i32.const 0) (i32.const 64))
            (i32.store (i32.const 4) (i32.const 60000))
            (i32.const 0))"#,
        STRING_TO_STRING,
    );
    let extension =
        SandboxExtension::from_bytes(&component, None, Some(1)).expect("the component loads");
    let mut instance = extension.instantiate().expect("instantiate");
    let (calls, err) = (0..)
        .find_map(|calls| instance.post_process("x").err().map(|err| (calls, err)))
        .expect("the budget ends");
    assert!((16..24).contains(&calls), "{calls} calls");
    assert_eq!(err.message, "output exhausted for the whole document");
}

#[test]
fn the_output_budget_counts_what_a_value_holds() {
    // One string of most of the component's page, in each kind of value
    // that can hold it: the words a hook leaves at address zero, and the
    // type that reads them.
    let named = r#"(export "holder" (type $holder))"#;
    let text = [64, 60_000];
    for (outside, named, words, result) in [
        ("", "", vec![8, 1, text[0], text[1]], "(list string)"),
        ("", "", vec![text[0], text[1]], "(tuple string)"),
        ("", "", vec![1, text[0], text[1]], "(option string)"),
        ("", "", vec![0, text[0], text[1]], "(result string)"),
        ("", "", vec![1, text[0], text[1]], "(result (error string))"),
        (
            r#"(type $holder (record (field "text" string)))"#,
            named,
            vec![text[0], text[1]],
            "$holder",
        ),
        (
            r#"(type $holder (variant (case "text" string)))"#,
            named,
            vec![0, text[0], text[1]],
            "$holder",
        ),
    ] {
        let stores: String = words
            .iter()
            .enumerate()
            .map(|(at, word)| format!("(i32.store (i32.const {}) (i32.const {word}))", at * 4))
            .collect();
        let component = text_component_with(
            outside,
            named,
            &format!(
                r#"(func (export "hook") (param i32 i32) (result i32) {stores} (i32.const 0))"#
            ),
            &format!(r#"(param "text" string) (result {result})"#),
        );
        let extension =
            SandboxExtension::from_bytes(&component, None, Some(1)).expect("the component loads");
        let mut instance = extension.instantiate().expect("instantiate");
        // The hook's answer is never the string it should be, but it was
        // copied out all the same.
        let calls = (0..100)
            .find(|_| {
                let err = instance.post_process("x").expect_err("not a string");
                err.message == "output exhausted for the whole document"
            })
            .expect("the budget ends");
        assert!((16..24).contains(&calls), "{calls} calls for {result}");
    }
}

#[test]
fn a_component_may_have_several_tables_and_instances() {
    let component = text_component_with(
        "(core module $other) (core instance (instantiate $other))",
        "",
        r#"(table 1 funcref) (table 1 funcref)
        (func (export "hook") (param i32 i32) (result i32) (i32.const 0))"#,
        STRING_TO_STRING,
    );
    let extension =
        SandboxExtension::from_bytes(&component, None, None).expect("the component loads");
    let mut instance = extension.instantiate().expect("instantiate");
    assert_eq!(instance.post_process("x").expect("call"), "");
}

#[test]
fn a_result_without_the_worlds_payload_is_still_read() {
    // `init` with an ok payload the world does not have, and with an
    // error that says nothing.
    let init = |result: &str, answer: u32| {
        let component = text_component(
            &format!(
                r#"(func (export "hook") (param i32 i32 i32 i32) (result i32)
                    (i32.const {answer}))"#
            ),
            &format!(
                r#"(param "kinds" (list u32)) (param "options" (list u32)) (result {result})"#
            ),
        );
        let extension =
            SandboxExtension::from_bytes(&component, None, None).expect("the component loads");
        let mut instance = extension.instantiate().expect("instantiate");
        instance.init(&[], &[]).map_err(|err| err.message)
    };
    assert_eq!(init("(result)", 0), Ok(()));
    assert_eq!(init("(result)", 1), Err("failed".to_owned()));
    let err = init("(result string)", 0).expect_err("an ok payload");
    assert!(err.contains("a result with no ok payload"), "{err}");

    let render = |answer: u32| {
        let component = text_component(
            &format!(
                r#"(func (export "hook") (param i32 i32 i32 i32 i32 i32) (result i32)
                    (i32.const {answer}))"#
            ),
            r#"(param "kind" string) (param "attrs" (list u32)) (param "children" string)
            (result (result))"#,
        );
        let extension =
            SandboxExtension::from_bytes(&component, None, None).expect("the component loads");
        let mut instance = extension.instantiate().expect("instantiate");
        instance.render("box", &[], "in").map_err(|err| err.message)
    };
    assert_eq!(render(0), Ok(String::new()));
    assert_eq!(render(1), Err("failed".to_owned()));
}

#[test]
fn a_long_document_of_ordinary_calls_never_spends_the_budget() {
    // Twenty thousand calls under a small limit, whose fuel is far more
    // than the budget's hundred calls.
    let extension = load_fixture(MINIMAL, Some(200_000), Some(20));
    let mut instance = extension.instantiate().expect("instantiate");
    instance.init(&[note_kind()], &all_options()).expect("init");
    let line = "a line of ordinary length, as most of a document's are, foo";
    for _ in 0..20_000 {
        assert!(!instance.block_start_look(line, false, 0).expect("look"));
        assert!(instance.post_process(line).expect("call").ends_with("bar"));
    }
}

#[test]
fn children_html_cannot_bypass_the_document_output_budget() {
    // `render` returns 40,000 bytes for `inner` (ignoring children) and
    // echoes `children` verbatim for `outer`. Under 4 pages (256 KiB),
    // the document output budget is 4 MiB; passing `inner`'s output as
    // `children` to `outer` must NOT credit output budget from the
    // guest-produced `children` string.
    let component = text_component(
        r#"(memory (export "mem2") 2)
        (func (export "hook")
            (param $kind_ptr i32) (param $kind_len i32)
            (param $attrs_ptr i32) (param $attrs_len i32)
            (param $ch_ptr i32) (param $ch_len i32)
            (result i32)
            (local $i i32)
            ;; Tag 0 = Ok(string) at retptr 64
            (i32.store (i32.const 64) (i32.const 0))
            (if (i32.eq (local.get $ch_len) (i32.const 0))
                (then
                    ;; inner: fill 40,000 'x' bytes starting at 4096
                    (local.set $i (i32.const 0))
                    (loop $fill
                        (i32.store8 (i32.add (i32.const 4096) (local.get $i)) (i32.const 120))
                        (local.set $i (i32.add (local.get $i) (i32.const 1)))
                        (br_if $fill (i32.lt_u (local.get $i) (i32.const 40000))))
                    (i32.store (i32.const 68) (i32.const 4096))
                    (i32.store (i32.const 72) (i32.const 40000)))
                (else
                    ;; outer: echo children
                    (i32.store (i32.const 68) (local.get $ch_ptr))
                    (i32.store (i32.const 72) (local.get $ch_len))))
            (i32.const 64))"#,
        r#"(param "kind" string) (param "attrs" (list (tuple string string))) (param "children" string) (result (result string (error string)))"#,
    );
    let extension =
        SandboxExtension::from_bytes(&component, None, Some(4)).expect("the component loads");
    let mut instance = extension.instantiate().expect("instantiate");
    let mut total_bytes = 0usize;
    let mut exhausted = None;
    for _ in 0..200 {
        let inner = match instance.render("inner", &[], "") {
            Ok(html) => html,
            Err(err) => {
                exhausted = Some(err);
                break;
            }
        };
        total_bytes += inner.len();
        match instance.render("outer", &[], &inner) {
            Ok(html) => total_bytes += html.len(),
            Err(err) => {
                exhausted = Some(err);
                break;
            }
        }
    }
    let err = exhausted.expect("nested render calls must hit the document output budget");
    assert_eq!(err.hook, "render");
    assert_eq!(err.message, "output exhausted for the whole document");
    assert!(
        total_bytes < 6 * 1024 * 1024,
        "output must stay bounded near 4 MiB, got {total_bytes}"
    );
}

#[test]
fn instantiate_obeys_declared_fuel_and_charges_budget() {
    // A component whose `(start)` function burns ~1M fuel must fail
    // instantiation when `[wasm] fuel` is 10_000, not run under FUEL_CAP.
    let component = text_component(
        r#"(func $burn
            (local $left i32)
            (local.set $left (i32.const 200000))
            (loop $next
                (local.set $left (i32.sub (local.get $left) (i32.const 1)))
                (br_if $next (local.get $left))))
        (start $burn)
        (func (export "hook") (param i32 i32) (result i32) (i32.const 0))"#,
        STRING_TO_STRING,
    );
    let extension =
        SandboxExtension::from_bytes(&component, Some(10_000), None).expect("the component loads");
    let err = match extension.instantiate() {
        Ok(_) => panic!("startup loop must exhaust declared fuel"),
        Err(err) => err,
    };
    assert_eq!(err.hook, "instantiate");
    assert_eq!(err.message, "fuel exhausted");
}

#[test]
fn oversized_component_bytes_are_refused() {
    let huge = vec![0u8; 16 * 1024 * 1024 + 1];
    let err = match SandboxExtension::from_bytes(&huge, None, None) {
        Ok(_) => panic!("a component past the 16 MiB limit must not load"),
        Err(err) => err,
    };
    assert_eq!(err.hook, "load");
    assert!(err.message.contains("exceeds the limit"), "{err}");
}

#[test]
fn sequential_post_process_expansion_does_not_credit_component_budget() {
    use std::borrow::Cow;
    use std::sync::Arc;
    use zmark_core::extension::{Extension, Options, TreeCtx};
    use zmark_core::node::Node;
    use zmark_ext_loader::adapter::WasmExtension;

    /// Earlier extension that expands each 1-byte `"x"` text node into a
    /// 50 KiB transformed string in the shared arena.
    struct ExpandingPostProcess;

    impl Extension for ExpandingPostProcess {
        fn name(&self) -> &str {
            "expander"
        }

        fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
            let mut stack = vec![ctx.root];
            while let Some(id) = stack.pop() {
                if let Node::Text(t) = ctx.arena.kind(id) {
                    if t.as_ref() == "x" {
                        ctx.arena
                            .set_kind(id, Node::Text(Cow::Owned("a".repeat(50_000))));
                    }
                }
                stack.extend(ctx.arena.children(id).iter().copied());
            }
        }
    }

    // Component whose `init` succeeds and whose `post-process` returns
    // 60,000 bytes per call under a 1-page (64 KiB) limit (1 MiB base
    // document output budget). If the expanded 50 KiB text from
    // Extension 1 were credited as original source, 25 calls would earn
    // > 5 MiB of extra output budget and never exhaust.
    let component = wat::parse_str(
        r#"(component
            (core module $m
                (memory (export "mem") 1)
                (func (export "realloc") (param i32 i32 i32 i32) (result i32)
                    (i32.const 1024))
                (func (export "init") (param i32 i32 i32 i32) (result i32)
                    (i32.const 0))
                (func (export "block_start_look") (param i32 i32 i32 i32) (result i32)
                    (i32.const 0))
                (func (export "block_start") (param i32 i32 i32 i32 i32 i32 i32) (result i32)
                    (i32.store (i32.const 0) (i32.const 0))
                    (i32.const 0))
                (func (export "post_process") (param i32 i32) (result i32)
                    (i32.store (i32.const 0) (i32.const 64))
                    (i32.store (i32.const 4) (i32.const 60000))
                    (i32.const 0)))
            (core instance $i (instantiate $m))
            (func $init (param "kinds" (list u32)) (param "options" (list u32)) (result (result))
                (canon lift (core func $i "init")
                    (memory (core memory $i "mem")) (realloc (core func $i "realloc"))))
            (func $block_start_look (param "line" string) (param "indented" bool) (param "column" u32) (result bool)
                (canon lift (core func $i "block_start_look")
                    (memory (core memory $i "mem")) (realloc (core func $i "realloc"))))
            (func $block_start
                (param "line" string) (param "indented" bool) (param "column" u32) (param "container-kind" (option string))
                (result (option u32))
                (canon lift (core func $i "block_start")
                    (memory (core memory $i "mem")) (realloc (core func $i "realloc"))))
            (func $post_process (param "text" string) (result string)
                (canon lift (core func $i "post_process")
                    (memory (core memory $i "mem")) (realloc (core func $i "realloc"))))
            (instance $hooks
                (export "init" (func $init))
                (export "block-start-look" (func $block_start_look))
                (export "block-start" (func $block_start))
                (export "block-continue" (func $post_process))
                (export "block-close" (func $post_process))
                (export "inline-trigger" (func $post_process))
                (export "inline-bracket" (func $post_process))
                (export "post-process" (func $post_process))
                (export "render" (func $post_process)))
            (export "zmark:extension/hooks@1.0.0" (instance $hooks)))"#,
    )
    .expect("valid component");
    let sandbox = SandboxExtension::from_bytes(&component, None, Some(1)).expect("component loads");
    let manifest = zmark_ext_loader::manifest::parse(
        r#"
[extension]
name = "budget-probe"
version = "0.1.0"
format = "1.0"
description = "post-process budget probe"
license = "MIT"

[wasm]
path = "probe.wasm"
memory_pages = 1
"#,
    )
    .expect("manifest parses");
    let adapter = Arc::new(WasmExtension::new(manifest, sandbox));

    let adapter_ext: Arc<dyn Extension> = Arc::clone(&adapter) as Arc<dyn Extension>;
    let mut options = Options::new();
    options.extension(Arc::new(ExpandingPostProcess));
    options.extension(adapter_ext);

    // 25 paragraphs of 1 byte each (~75 bytes of original source).
    let src = "x\n\n".repeat(25);
    let doc = zmark_core::parser::parse_with(&src, &options);
    let err = adapter
        .take_error()
        .or_else(|| doc.problems.first().map(|p| p.message.clone()))
        .expect("transformed text from earlier extension must exhaust component budget");
    assert!(
        err.contains("output exhausted for the whole document"),
        "expected document output budget exhaustion, got: {err}"
    );
}
