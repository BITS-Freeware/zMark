//! Regression tests for C ABI soundness, input hardening, symmetric
//! conflict checks, incremental error preservation, and the 4 KiB
//! host trigger window.

use std::ffi::{c_char, c_void};
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use zmark_ffi::safe::{
    HostError, HostExtension, HostHooks, Incremental, KindDecl, Options, OwnedDocument, render_html,
};
use zmark_ffi::{
    Status, ZMARK_CONTINUE_CLOSE_LINE, ZMARK_INCREMENTAL_BLOCK_LOCAL_PASS, ZMARK_INLINE_DELIMITER,
    ZMARK_START_CLAIM, ZMarkAttr, ZMarkChildFetch, ZMarkContinueDecision, ZMarkHighlighter,
    ZMarkHostVTable, ZMarkInlineDecision, ZMarkKindDecl, ZMarkRendered, ZMarkSpan,
    ZMarkStartDecision, ZMarkString,
};

const ERR_CAP: usize = 256;

struct ErrBuf(Box<[u8]>);

impl ErrBuf {
    fn new() -> Self {
        Self(vec![0; ERR_CAP].into_boxed_slice())
    }
    fn ptr(&mut self) -> *mut c_char {
        self.0.as_mut_ptr().cast()
    }
    fn message(&self) -> String {
        let end = self.0.iter().position(|&b| b == 0).unwrap_or(ERR_CAP);
        String::from_utf8_lossy(&self.0[..end]).into_owned()
    }
}

fn span(text: &str) -> ZMarkSpan {
    ZMarkSpan {
        data: text.as_ptr(),
        len: text.len(),
    }
}

fn empty_vtable(name: &str) -> ZMarkHostVTable {
    let mut vtable = ZMarkHostVTable::default();
    vtable.name = span(name);
    vtable
}

// ---------------------------------------------------------------------------
// `zmark_string_free` must stay sound when callers mutate bytes
// (including inserting interior NULs) or change the public `len` field.
// ---------------------------------------------------------------------------

#[test]
fn string_free_survives_interior_nul_and_mutated_len() {
    let mut err = ErrBuf::new();
    for source in ["", "# hello world\n", "a paragraph with plenty of text\n"] {
        let mut out = ZMarkString {
            data: ptr::null_mut(),
            len: 0,
        };
        let status = unsafe {
            zmark_ffi::zmark_render_html(
                ptr::null(),
                source.as_ptr().cast(),
                source.len(),
                &raw mut out,
                err.ptr(),
                ERR_CAP,
            )
        };
        assert_eq!(status, Status::ZMARK_OK, "{}", err.message());
        assert!(!out.data.is_null());
        assert_eq!(unsafe { *out.data.add(out.len) }, 0);
        // Write an interior NUL at byte 0 and also tamper with the
        // public `len`: freeing must still reconstruct the original
        // allocation layout from its private prefix.
        if out.len > 0 {
            unsafe { *out.data = 0 };
        }
        out.len = 0;
        unsafe { zmark_ffi::zmark_string_free(out) };
    }
}

// ---------------------------------------------------------------------------
// C callbacks may initialize only the active fields of out-structs.
// ---------------------------------------------------------------------------

unsafe extern "C" fn partial_start_claim(
    _ctx: *mut c_void,
    line: *const u8,
    line_len: usize,
    _indented: i32,
    _column: u32,
    _container_kind: *const u8,
    _container_kind_len: usize,
    out: *mut ZMarkStartDecision,
) -> i32 {
    let slice = unsafe { std::slice::from_raw_parts(line, line_len) };
    if slice.starts_with(b"DO: ") {
        // Leave `kind`, `attrs`, `attrs_len` untouched, as the header permits.
        unsafe {
            (*out).tag = ZMARK_START_CLAIM;
            (*out).columns = 4;
        }
        1
    } else {
        0
    }
}

unsafe extern "C" fn partial_continue_close(
    _ctx: *mut c_void,
    _line: *const u8,
    _line_len: usize,
    _indented: i32,
    _column: u32,
    _blank: i32,
    out: *mut ZMarkContinueDecision,
) -> i32 {
    // Leave `columns` untouched.
    unsafe { (*out).tag = ZMARK_CONTINUE_CLOSE_LINE };
    1
}

unsafe extern "C" fn partial_inline_delim(
    _ctx: *mut c_void,
    _line: *const u8,
    _line_len: usize,
    _pos: u32,
    _line_id: u64,
    out: *mut ZMarkInlineDecision,
) -> i32 {
    // Leave `end`, `attrs`, `attrs_len` untouched.
    unsafe {
        (*out).tag = ZMARK_INLINE_DELIMITER;
        (*out).kind = span("mark");
    }
    1
}

unsafe extern "C" fn partial_highlight_empty(
    _ctx: *mut c_void,
    _code: *const u8,
    _code_len: usize,
    _lang: *const u8,
    _lang_len: usize,
    out: *mut ZMarkSpan,
) -> i32 {
    // Leave `data` untouched when `len == 0`.
    unsafe { (*out).len = 0 };
    1
}

#[test]
fn partial_c_out_structs_are_sound() {
    let mut err = ErrBuf::new();
    let options = zmark_ffi::zmark_options_create();
    let kind = ZMarkKindDecl {
        kind: span("mark"),
        container: 0,
        inline_text: 1,
        attrs: ptr::null(),
        attrs_len: 0,
    };
    let trigger = b'=';
    let mut vtable = empty_vtable("partial");
    vtable.kinds = &raw const kind;
    vtable.kinds_len = 1;
    vtable.triggers = &raw const trigger;
    vtable.triggers_len = 1;
    vtable.block_start = Some(partial_start_claim);
    vtable.block_continue = Some(partial_continue_close);
    vtable.inline_trigger = Some(partial_inline_delim);
    let status = unsafe {
        zmark_ffi::zmark_options_enable_host(options, &raw const vtable, err.ptr(), ERR_CAP)
    };
    assert_eq!(status, Status::ZMARK_OK, "{}", err.message());

    let mut hl = ZMarkHighlighter::default();
    hl.highlight = Some(partial_highlight_empty);
    let status = unsafe {
        zmark_ffi::zmark_options_set_highlighter(options, &raw const hl, err.ptr(), ERR_CAP)
    };
    assert_eq!(status, Status::ZMARK_OK, "{}", err.message());

    let src = "- DO: ==hi==\n\n```rs\nx\n```\n";
    let mut out = ZMarkString {
        data: ptr::null_mut(),
        len: 0,
    };
    let status = unsafe {
        zmark_ffi::zmark_render_html(
            options,
            src.as_ptr().cast(),
            src.len(),
            &raw mut out,
            err.ptr(),
            ERR_CAP,
        )
    };
    assert_eq!(status, Status::ZMARK_OK, "{}", err.message());
    unsafe { zmark_ffi::zmark_string_free(out) };
    unsafe { zmark_ffi::zmark_options_free(options) };
}

// ---------------------------------------------------------------------------
// Null-with-length, alignment, isize::MAX guards, fetch_children null.
// ---------------------------------------------------------------------------

#[test]
fn vtable_null_arrays_with_nonzero_length_are_rejected() {
    let mut err = ErrBuf::new();
    let options = zmark_ffi::zmark_options_create();

    // NULL kinds with kinds_len > 0
    let mut v = empty_vtable("null-kinds");
    v.kinds_len = 1;
    let status =
        unsafe { zmark_ffi::zmark_options_enable_host(options, &raw const v, err.ptr(), ERR_CAP) };
    assert_eq!(status, Status::ZMARK_ERR_INVALID, "null kinds accepted");

    // NULL triggers with triggers_len > 0
    let mut v = empty_vtable("null-triggers");
    v.triggers_len = 1;
    let status =
        unsafe { zmark_ffi::zmark_options_enable_host(options, &raw const v, err.ptr(), ERR_CAP) };
    assert_eq!(status, Status::ZMARK_ERR_INVALID, "null triggers accepted");

    // NULL options with options_len > 0
    let mut v = empty_vtable("null-options");
    v.options_len = 1;
    let status =
        unsafe { zmark_ffi::zmark_options_enable_host(options, &raw const v, err.ptr(), ERR_CAP) };
    assert_eq!(status, Status::ZMARK_ERR_INVALID, "null options accepted");

    // NULL render_kinds with render_kinds_len > 0
    let mut v = empty_vtable("null-rk");
    v.render_kinds_len = 1;
    let status =
        unsafe { zmark_ffi::zmark_options_enable_host(options, &raw const v, err.ptr(), ERR_CAP) };
    assert_eq!(
        status,
        Status::ZMARK_ERR_INVALID,
        "null render_kinds accepted"
    );

    // NULL attrs on a kind with attrs_len > 0
    let bad_kind = ZMarkKindDecl {
        kind: span("box"),
        container: 1,
        inline_text: 0,
        attrs: ptr::null(),
        attrs_len: 1,
    };
    let mut v = empty_vtable("null-attrs");
    v.kinds = &raw const bad_kind;
    v.kinds_len = 1;
    let status =
        unsafe { zmark_ffi::zmark_options_enable_host(options, &raw const v, err.ptr(), ERR_CAP) };
    assert_eq!(
        status,
        Status::ZMARK_ERR_INVALID,
        "null kind attrs accepted"
    );

    unsafe { zmark_ffi::zmark_options_free(options) };
}

#[test]
fn oversize_lengths_are_rejected_without_ub() {
    let mut err = ErrBuf::new();
    let byte: u8 = b'a';
    let options = zmark_ffi::zmark_options_create();

    // zmark_parse with len > isize::MAX
    let doc = unsafe {
        zmark_ffi::zmark_parse(
            options,
            (&raw const byte).cast(),
            usize::MAX,
            err.ptr(),
            ERR_CAP,
        )
    };
    assert!(doc.is_null(), "oversize parse should fail");

    // zmark_options_enable_builtin with len > isize::MAX
    let status = unsafe {
        zmark_ffi::zmark_options_enable_builtin(
            options,
            (&raw const byte).cast(),
            usize::MAX,
            err.ptr(),
            ERR_CAP,
        )
    };
    assert_eq!(status, Status::ZMARK_ERR_INVALID);

    // zmark_options_enable_package with len > isize::MAX
    let status = unsafe {
        zmark_ffi::zmark_options_enable_package(
            options,
            (&raw const byte).cast(),
            usize::MAX,
            (&raw const byte).cast(),
            1,
            err.ptr(),
            ERR_CAP,
        )
    };
    assert_eq!(status, Status::ZMARK_ERR_INVALID);

    // Oversize struct_size in ZMarkHostVTable
    let mut v = empty_vtable("huge-struct");
    v.struct_size = usize::MAX;
    let status =
        unsafe { zmark_ffi::zmark_options_enable_host(options, &raw const v, err.ptr(), ERR_CAP) };
    assert_eq!(status, Status::ZMARK_ERR_INVALID);

    // Oversize kinds_len (byte-size overflow for ZMarkKindDecl)
    let kind = ZMarkKindDecl {
        kind: span("box"),
        container: 1,
        inline_text: 0,
        attrs: ptr::null(),
        attrs_len: 0,
    };
    let mut v = empty_vtable("huge-kinds");
    v.kinds = &raw const kind;
    v.kinds_len = usize::MAX / std::mem::size_of::<ZMarkKindDecl>() + 1;
    let status =
        unsafe { zmark_ffi::zmark_options_enable_host(options, &raw const v, err.ptr(), ERR_CAP) };
    assert_eq!(status, Status::ZMARK_ERR_INVALID);

    // Misaligned ZMarkKindDecl pointer derived from explicitly aligned storage
    let raw_aligned = [0usize; 32];
    #[allow(clippy::cast_ptr_alignment)]
    let unaligned = unsafe { raw_aligned.as_ptr().cast::<u8>().add(1) }.cast::<ZMarkKindDecl>();
    let mut v = empty_vtable("unaligned-kinds");
    v.kinds = unaligned;
    v.kinds_len = 1;
    let status =
        unsafe { zmark_ffi::zmark_options_enable_host(options, &raw const v, err.ptr(), ERR_CAP) };
    assert_eq!(status, Status::ZMARK_ERR_INVALID);

    unsafe { zmark_ffi::zmark_options_free(options) };
}

unsafe extern "C" fn null_attrs_start(
    _ctx: *mut c_void,
    line: *const u8,
    line_len: usize,
    _indented: i32,
    _column: u32,
    _ck: *const u8,
    _ck_len: usize,
    out: *mut ZMarkStartDecision,
) -> i32 {
    let slice = unsafe { std::slice::from_raw_parts(line, line_len) };
    if slice.starts_with(b"!!!") {
        unsafe {
            (*out).tag = zmark_ffi::ZMARK_START_WHOLE_LINE;
            (*out).kind = span("box");
            (*out).attrs = ptr::null();
            (*out).attrs_len = 3;
        }
        1
    } else {
        0
    }
}

#[test]
fn hook_returning_null_attrs_with_nonzero_len_latches_error() {
    let kind = ZMarkKindDecl {
        kind: span("box"),
        container: 1,
        inline_text: 0,
        attrs: ptr::null(),
        attrs_len: 0,
    };
    let mut v = empty_vtable("bad-attrs");
    v.kinds = &raw const kind;
    v.kinds_len = 1;
    v.block_start = Some(null_attrs_start);
    let ext = unsafe { HostExtension::from_vtable(&v) }.expect("valid vtable");
    let mut options = Options::new();
    options.enable_host(Arc::new(ext)).unwrap();
    let doc = OwnedDocument::parse("!!!\n", Some(&options)).unwrap();
    assert!(
        doc.problems()
            .iter()
            .any(|p| p.message.contains("bad-attrs")),
        "expected latched error for null attrs with len>0, got {:?}",
        doc.problems()
    );
}

unsafe extern "C" fn unknown_tag_trigger(
    _ctx: *mut c_void,
    _line: *const u8,
    _line_len: usize,
    _pos: u32,
    _line_id: u64,
    out: *mut ZMarkInlineDecision,
) -> i32 {
    unsafe { (*out).tag = 99 };
    1
}

unsafe extern "C" fn unknown_tag_bracket(
    _ctx: *mut c_void,
    _content: *const u8,
    _content_len: usize,
    out: *mut ZMarkInlineDecision,
) -> i32 {
    unsafe { (*out).tag = 99 };
    1
}

#[test]
fn unknown_inline_decision_tags_latch_error() {
    let trig = b'$';
    let mut v1 = empty_vtable("bad-trig");
    v1.triggers = &raw const trig;
    v1.triggers_len = 1;
    v1.inline_trigger = Some(unknown_tag_trigger);
    let mut opts1 = Options::new();
    opts1
        .enable_host(Arc::new(
            unsafe { HostExtension::from_vtable(&v1) }.unwrap(),
        ))
        .unwrap();
    let d1 = OwnedDocument::parse("a $ b\n", Some(&opts1)).unwrap();
    assert!(
        d1.problems().iter().any(|p| p.message.contains("bad-trig")),
        "unknown trigger tag should latch error: {:?}",
        d1.problems()
    );

    let mut v2 = empty_vtable("bad-brk");
    v2.inline_bracket = Some(unknown_tag_bracket);
    let mut opts2 = Options::new();
    opts2
        .enable_host(Arc::new(
            unsafe { HostExtension::from_vtable(&v2) }.unwrap(),
        ))
        .unwrap();
    let d2 = OwnedDocument::parse("see [x] here\n", Some(&opts2)).unwrap();
    assert!(
        d2.problems().iter().any(|p| p.message.contains("bad-brk")),
        "unknown bracket tag should latch error: {:?}",
        d2.problems()
    );
}

unsafe extern "C" fn fetch_null_probe(
    ctx: *mut c_void,
    _kind: *const u8,
    _kind_len: usize,
    _attrs: *const ZMarkAttr,
    _attrs_len: usize,
    _n_children: u32,
    fetch: ZMarkChildFetch,
    fetch_ctx: *mut c_void,
    out: *mut ZMarkRendered,
) -> i32 {
    let ok = unsafe { &*(ctx as *const AtomicBool) };
    let mut span_out = ZMarkSpan {
        data: ptr::null(),
        len: 0,
    };
    let r1 = unsafe { fetch(ptr::null_mut(), 0, &raw mut span_out) };
    let r2 = unsafe { fetch(fetch_ctx, 0, ptr::null_mut()) };
    let r3 = unsafe { fetch(fetch_ctx, 0, &raw mut span_out) };
    if r1 < 0 && r2 < 0 && r3 == 0 && !span_out.data.is_null() {
        ok.store(true, Ordering::SeqCst);
    }
    unsafe {
        (*out).tag = zmark_ffi::ZMARK_OUT_HTML;
        (*out).html = span("<li>ok</li>");
    }
    1
}

#[test]
fn fetch_children_rejects_null_ctx_and_null_out() {
    let ok = AtomicBool::new(false);
    let mut v = empty_vtable("fetch-null");
    v.ctx = (&raw const ok).cast_mut().cast();
    v.block_start = Some(partial_start_claim);
    v.render_override = Some(fetch_null_probe);
    let mut opts = Options::new();
    opts.enable_host(Arc::new(unsafe { HostExtension::from_vtable(&v) }.unwrap()))
        .unwrap();
    let html = render_html("- DO: hello\n", Some(&opts)).unwrap();
    assert!(html.contains("<li>ok</li>"), "{html}");
    assert!(
        ok.load(Ordering::SeqCst),
        "fetch_children null check failed"
    );
}

// ---------------------------------------------------------------------------
// `html_once` isolates per-call errors from concurrent parses.
// ---------------------------------------------------------------------------

#[test]
fn html_once_does_not_race_with_document_error_latches() {
    let mut options = Options::new();
    let mut hooks = HostHooks::default();
    hooks.post_process = Some(Box::new(|text: &str| {
        if text.contains("fail") {
            Err("boom".to_string())
        } else {
            Ok(None)
        }
    }));
    options
        .enable_host(Arc::new(
            HostExtension::from_hooks("racer".to_string(), vec![], vec![], hooks).unwrap(),
        ))
        .unwrap();
    options.set_highlighter(Box::new(|code: &str, _| {
        if code.contains("fail") {
            Err("hl-boom".to_string())
        } else {
            Ok(None)
        }
    }));

    std::thread::scope(|scope| {
        let opts = &options;
        scope.spawn(move || {
            for _ in 0..200 {
                let _ = render_html("fail\n\n```rs\nfail\n```\n", Some(opts)).unwrap();
            }
        });
        scope.spawn(move || {
            for _ in 0..200 {
                let doc = OwnedDocument::parse("clean\n\n```rs\nclean\n```\n", Some(opts)).unwrap();
                doc.render_html().unwrap();
                assert!(
                    doc.problems().is_empty(),
                    "clean document stole error from concurrent html_once: {:?}",
                    doc.problems()
                );
            }
        });
    });
}

// ---------------------------------------------------------------------------
// Symmetric package/builtin/host conflict & kind checks, plus
// duplicate kind/attr validation in `from_hooks`, while keeping `highlight`
// package loadable alone.
// ---------------------------------------------------------------------------

const PKG_SPEC: &str = "# Spec\n\nExample.\n";

fn pkg_manifest(name: &str, conflicts: &[&str], kind: &str) -> String {
    let conflicts_line = if conflicts.is_empty() {
        String::new()
    } else {
        let items: Vec<String> = conflicts.iter().map(|c| format!("\"{c}\"")).collect();
        format!("conflicts = [{}]\n", items.join(", "))
    };
    format!(
        "[extension]\nname = \"{name}\"\nversion = \"1.0.0\"\nformat = \"1.0\"\n\
         description = \"Test extension\"\nlicense = \"MIT\"\n\
         homepage = \"https://example.com/{name}\"\n\
         hooks = [\"inline_span\", \"render\"]\n{conflicts_line}\n\
         [[kinds]]\nkind = \"{kind}\"\ncontainer = false\ninline_text = true\nattrs = []\n\n\
         [[inline_span]]\nkind = \"{kind}\"\nopen = \"@@\"\nclose = \"@@\"\n\
         html = \"<span class=\\\"{kind}\\\">{{children}}</span>\"\n"
    )
}

#[test]
fn package_conflicts_are_symmetric_in_safe_and_c_abi() {
    let pkg_a = pkg_manifest("pkg-a", &["pkg-b"], "kind-a");
    let pkg_b = pkg_manifest("pkg-b", &[], "kind-b");

    // Order B -> A (previously worked)
    let mut o1 = Options::new();
    o1.enable_package(&pkg_b, PKG_SPEC).unwrap();
    assert!(o1.enable_package(&pkg_a, PKG_SPEC).is_err());

    // Order A -> B (previously accepted!)
    let mut o2 = Options::new();
    o2.enable_package(&pkg_a, PKG_SPEC).unwrap();
    assert!(
        o2.enable_package(&pkg_b, PKG_SPEC).is_err(),
        "A -> B must also be refused when A conflicts with B"
    );

    // Package first, then conflicting built-in (including via bundle "gfm")
    let pkg_t = pkg_manifest("pkg-t", &["tables"], "kind-t");
    let mut o3 = Options::new();
    o3.enable_package(&pkg_t, PKG_SPEC).unwrap();
    assert!(
        o3.enable_builtin("tables").is_err(),
        "package conflicting with tables must refuse enable_builtin(tables)"
    );
    assert!(
        o3.enable_builtin("gfm").is_err(),
        "package conflicting with tables must refuse enable_builtin(gfm)"
    );
    // Atomic bundle check: strikethrough must NOT have been partially enabled!
    assert_eq!(
        render_html("~~still literal~~\n", Some(&o3)).unwrap(),
        "<p>~~still literal~~</p>\n"
    );

    // Same symmetric check through C ABI (`OptionsHandle` must keep conflict metadata)
    let mut err = ErrBuf::new();
    let handle = zmark_ffi::zmark_options_create();
    assert_eq!(
        unsafe {
            zmark_ffi::zmark_options_enable_package(
                handle,
                pkg_a.as_ptr().cast(),
                pkg_a.len(),
                PKG_SPEC.as_ptr().cast(),
                PKG_SPEC.len(),
                err.ptr(),
                ERR_CAP,
            )
        },
        Status::ZMARK_OK
    );
    assert_eq!(
        unsafe {
            zmark_ffi::zmark_options_enable_package(
                handle,
                pkg_b.as_ptr().cast(),
                pkg_b.len(),
                PKG_SPEC.as_ptr().cast(),
                PKG_SPEC.len(),
                err.ptr(),
                ERR_CAP,
            )
        },
        Status::ZMARK_ERR_INVALID,
        "C ABI A -> B conflict must be refused"
    );
    unsafe { zmark_ffi::zmark_options_free(handle) };
}

#[test]
fn highlight_package_loads_alone_and_conflicts_with_builtin_in_either_order() {
    let highlight_pkg = pkg_manifest("highlight", &[], "highlight");
    // Alone: must succeed (matches examples/extensions/highlight/extension.toml)
    let mut alone = Options::new();
    alone.enable_package(&highlight_pkg, PKG_SPEC).unwrap();
    // Package first, then built-in "highlight" or "all": must fail!
    assert!(alone.enable_builtin("highlight").is_err());
    assert!(alone.enable_builtin("all").is_err());
    // Atomic: other members of "all" were not enabled.
    assert_eq!(
        render_html("~~literal~~\n", Some(&alone)).unwrap(),
        "<p>~~literal~~</p>\n"
    );

    // Built-in first, then package: must fail!
    let mut reverse = Options::new();
    reverse.enable_builtin("highlight").unwrap();
    assert!(reverse.enable_package(&highlight_pkg, PKG_SPEC).is_err());
}

#[test]
fn from_hooks_rejects_duplicate_kinds_and_duplicate_attrs() {
    let dup_kind = HostExtension::from_hooks(
        "dup-k".to_string(),
        vec![
            KindDecl {
                kind: "note".to_string(),
                container: true,
                inline_text: false,
                attrs: vec![],
            },
            KindDecl {
                kind: "note".to_string(),
                container: true,
                inline_text: false,
                attrs: vec![],
            },
        ],
        vec![],
        HostHooks::default(),
    );
    assert!(matches!(dup_kind, Err(HostError::Kind { .. })));

    let dup_attr = HostExtension::from_hooks(
        "dup-a".to_string(),
        vec![KindDecl {
            kind: "note".to_string(),
            container: true,
            inline_text: false,
            attrs: vec!["id".to_string(), "id".to_string()],
        }],
        vec![],
        HostHooks::default(),
    );
    assert!(matches!(dup_attr, Err(HostError::Attr { .. })));
}

// ---------------------------------------------------------------------------
// Incremental updates preserve & reconcile latched extension errors.
// ---------------------------------------------------------------------------

fn tz_fail_options() -> Options {
    let mut hooks = HostHooks::default();
    hooks.incremental = Incremental::BlockLocalPass;
    hooks.post_process = Some(Box::new(|text: &str| {
        if text.contains("fail") {
            Err("boom".to_string())
        } else if text.contains("GMT") {
            Ok(Some(text.replace("GMT", "UTC")))
        } else {
            Ok(None)
        }
    }));
    let mut opts = Options::new();
    opts.enable_host(Arc::new(
        HostExtension::from_hooks("tz-fail".to_string(), vec![], vec![], hooks).unwrap(),
    ))
    .unwrap();
    opts
}

#[test]
fn update_and_in_place_reconcile_and_preserve_extension_errors() {
    let opts = tz_fail_options();
    let before = "GMT\n\nplain\n\nok\n";
    let after = "GMT\n\nplain\n\nfail\n";
    let fixed = "GMT\n\nplain\n\nok2\n";

    let fresh_after = OwnedDocument::parse(after, Some(&opts)).unwrap();
    let fresh_after_html = fresh_after.render_html().unwrap();
    let fresh_after_probs = fresh_after.problems();
    assert_eq!(fresh_after_probs.len(), 1);

    // 1. Copy update into failing state matches fresh parse.
    let doc = OwnedDocument::parse(before, Some(&opts)).unwrap();
    let updated = doc.update(after).unwrap();
    assert_eq!(updated.owned.render_html().unwrap(), fresh_after_html);
    assert_eq!(updated.owned.problems(), fresh_after_probs);

    // 2. Identical update on failed doc MUST preserve the parse error!
    let same = updated.owned.update(after).unwrap();
    assert_eq!(same.spans(), Vec::<(usize, usize)>::new());
    assert_eq!(same.owned.render_html().unwrap(), fresh_after_html);
    assert_eq!(same.owned.problems(), fresh_after_probs);

    // 3. Recovery edit out of failed state matches fresh parse.
    let fresh_fixed = OwnedDocument::parse(fixed, Some(&opts)).unwrap();
    let recovered = same.owned.update(fixed).unwrap();
    assert_eq!(
        recovered.owned.render_html().unwrap(),
        fresh_fixed.render_html().unwrap()
    );
    assert_eq!(recovered.owned.problems(), Vec::new());

    // 4. Same sequence for `update_in_place`.
    let mut in_place = OwnedDocument::parse(before, Some(&opts)).unwrap();
    let spans = in_place.update_in_place(after).unwrap();
    assert_eq!(spans.len(), 1);
    assert_eq!(in_place.render_html().unwrap(), fresh_after_html);
    assert_eq!(in_place.problems(), fresh_after_probs);

    let same_spans = in_place.update_in_place(after).unwrap();
    assert_eq!(same_spans, Vec::new());
    assert_eq!(in_place.problems(), fresh_after_probs);

    let _ = in_place.update_in_place(fixed).unwrap();
    assert_eq!(
        in_place.render_html().unwrap(),
        fresh_fixed.render_html().unwrap()
    );
    assert_eq!(in_place.problems(), Vec::new());

    // 5. Failed prefix block untouched while another block edits must still
    //    match a fresh parse (no dropped prefix error!).
    let p_before = "fail\n\nGMT\n";
    let p_after = "fail\n\nGMT2\n";
    let p_fresh = OwnedDocument::parse(p_after, Some(&opts)).unwrap();
    let p_doc = OwnedDocument::parse(p_before, Some(&opts)).unwrap();
    let p_upd = p_doc.update(p_after).unwrap();
    assert_eq!(
        p_upd.owned.render_html().unwrap(),
        p_fresh.render_html().unwrap()
    );
    assert_eq!(p_upd.owned.problems(), p_fresh.problems());
}

#[test]
fn identical_update_does_not_carry_stale_render_errors() {
    let mut opts = Options::new();
    opts.set_highlighter(Box::new(|_, _| Err("hl-err".to_string())));
    let doc = OwnedDocument::parse("```rs\nx\n```\n", Some(&opts)).unwrap();
    assert_eq!(doc.problems(), Vec::new());
    doc.render_html().unwrap();
    assert_eq!(doc.problems().len(), 1);

    // An identical update produces a fresh document before rendering,
    // so render-only errors from the previous handle must not bleed in.
    let updated = doc.update("```rs\nx\n```\n").unwrap();
    assert_eq!(updated.owned.problems(), Vec::new());
}

// ---------------------------------------------------------------------------
// Host `inline-trigger` enforces the 4 KiB window on each side
// and assigns stable window-specific `line_id`s.
// ---------------------------------------------------------------------------

#[test]
fn host_inline_trigger_enforces_4kib_window_each_side() {
    use std::collections::HashMap;
    use std::sync::Mutex;

    type SeenTrigger = (usize, u32, u64, u8);
    let seen: Arc<Mutex<Vec<SeenTrigger>>> = Arc::new(Mutex::new(Vec::new()));
    let by_id: Arc<Mutex<HashMap<u64, String>>> = Arc::new(Mutex::new(HashMap::new()));
    let seen_c = Arc::clone(&seen);
    let by_id_c = Arc::clone(&by_id);

    let mut hooks = HostHooks::default();
    hooks.inline_trigger = Some(Box::new(move |line: &str, pos: u32, line_id: u64| {
        assert!(
            pos as usize <= 4096,
            "bytes before cursor {pos} exceeded 4 KiB"
        );
        assert!(
            line.len() - pos as usize <= 4096,
            "bytes from cursor onward {} exceeded 4 KiB",
            line.len() - pos as usize
        );
        let byte = line.as_bytes()[pos as usize];
        seen_c
            .lock()
            .unwrap()
            .push((line.len(), pos, line_id, byte));
        let mut map = by_id_c.lock().unwrap();
        let prev = map.entry(line_id).or_insert_with(|| line.to_owned());
        assert_eq!(
            prev.as_str(),
            line,
            "line_id {line_id} aliased two different window strings!"
        );
        Ok(None)
    }));

    let mut opts = Options::new();
    opts.enable_host(Arc::new(
        HostExtension::from_hooks("win".to_string(), vec![], vec![b'$'], hooks).unwrap(),
    ))
    .unwrap();

    // 5,001-byte line: trigger at byte 5000.
    let src1 = format!("{}$\n", "a".repeat(5000));
    OwnedDocument::parse(&src1, Some(&opts)).unwrap();
    {
        let records = seen.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert!(records[0].0 <= 4096);
        assert!(records[0].1 <= 4096);
        assert_eq!(records[0].3, b'$');
    }

    // 10,001-byte line with triggers spread across multiple chunks + UTF-8 multibyte chars.
    seen.lock().unwrap().clear();
    let mut src2 = String::new();
    for i in 0..30 {
        src2.push_str(&"é".repeat(200)); // 400 UTF-8 bytes
        src2.push('$');
        if i % 3 == 0 {
            src2.push('$');
        }
    }
    src2.push('\n');
    OwnedDocument::parse(&src2, Some(&opts)).unwrap();
    let records = seen.lock().unwrap();
    assert!(!records.is_empty());
    // Must not allocate a unique line_id for every trigger when triggers share a chunk.
    let unique_ids: std::collections::HashSet<u64> =
        records.iter().map(|&(_, _, id, _)| id).collect();
    assert!(
        unique_ids.len() < records.len(),
        "expected chunk reuse of line_ids: {unique_ids:?} vs {} calls",
        records.len()
    );
}

#[test]
fn c_abi_update_in_place_preserves_extension_errors_on_identical_source() {
    unsafe extern "C" fn fail_post(
        _ctx: *mut c_void,
        text: *const u8,
        len: usize,
        _out: *mut ZMarkSpan,
    ) -> i32 {
        let s = unsafe { std::slice::from_raw_parts(text, len) };
        if s.starts_with(b"fail") { -1 } else { 0 }
    }

    let mut err = ErrBuf::new();
    let opts = zmark_ffi::zmark_options_create();
    let mut v = empty_vtable("c-fail");
    v.incremental = ZMARK_INCREMENTAL_BLOCK_LOCAL_PASS;
    v.post_process = Some(fail_post);
    assert_eq!(
        unsafe { zmark_ffi::zmark_options_enable_host(opts, &raw const v, err.ptr(), ERR_CAP) },
        Status::ZMARK_OK
    );

    let src = "ok\n\nfail\n";
    let doc =
        unsafe { zmark_ffi::zmark_parse(opts, src.as_ptr().cast(), src.len(), err.ptr(), ERR_CAP) };
    assert!(!doc.is_null());
    assert_eq!(
        unsafe {
            zmark_ffi::zmark_update_in_place(
                doc,
                src.as_ptr().cast(),
                src.len(),
                err.ptr(),
                ERR_CAP,
            )
        },
        Status::ZMARK_OK
    );
    let mut list = zmark_ffi::ZMarkProblemList {
        items: ptr::null(),
        len: 0,
    };
    assert_eq!(
        unsafe { zmark_ffi::zmark_document_problems(doc, &raw mut list, err.ptr(), ERR_CAP) },
        Status::ZMARK_OK
    );
    assert_eq!(list.len, 1, "identical C update_in_place dropped error");

    unsafe { zmark_ffi::zmark_document_free(doc) };
    unsafe { zmark_ffi::zmark_options_free(opts) };
}

#[test]
fn unknown_builtin_public_struct_shape_and_display() {
    let err = zmark_ffi::safe::UnknownBuiltin {
        name: "nope".to_string(),
    };
    let zmark_ffi::safe::UnknownBuiltin { name } = err.clone();
    assert_eq!(name, "nope");
    assert!(err.to_string().contains("unknown extension `nope`"));

    let conflict = zmark_ffi::safe::UnknownBuiltin {
        name: "tables".to_string(),
    };
    assert!(conflict.to_string().contains("conflicts"));
}

#[test]
fn update_in_place_matches_update_on_identical_source_for_full_parse_and_ref_budget() {
    // 1. Host extension declaring Incremental::FullParse (default): both
    // `update` and `update_in_place` must run the full parse on identical
    // source and report identical spans, HTML, and problems.
    let mut hooks = HostHooks::default();
    hooks.post_process = Some(Box::new(|text: &str| {
        if text.contains("err") {
            Err("parse err".to_string())
        } else {
            Ok(None)
        }
    }));
    let host =
        HostExtension::from_hooks("full-parse-host".to_string(), vec![], vec![], hooks).unwrap();
    let mut opts = Options::new();
    opts.enable_host(Arc::new(host)).unwrap();
    opts.set_highlighter(Box::new(|_, _| Err("hl-err".to_string())));

    let src = "ok\n\n```rs\nx\n```\n\nerr\n";
    let doc_copy = OwnedDocument::parse(src, Some(&opts)).unwrap();
    let mut doc_in_place = OwnedDocument::parse(src, Some(&opts)).unwrap();
    // Latch a render error on both documents before updating.
    let _ = doc_copy.render_html().unwrap();
    let _ = doc_in_place.render_html().unwrap();
    assert_eq!(doc_copy.problems().len(), 2);
    assert_eq!(doc_in_place.problems().len(), 2);

    let updated = doc_copy.update(src).unwrap();
    let spans_in_place = doc_in_place.update_in_place(src).unwrap();
    assert_eq!(spans_in_place, updated.spans);
    assert!(
        !spans_in_place.is_empty(),
        "FullParse extension must not short-circuit identical update_in_place"
    );
    assert_eq!(doc_in_place.problems(), updated.owned.problems());
    assert_eq!(
        doc_in_place.render_html().unwrap(),
        updated.owned.render_html().unwrap()
    );

    // 2. Exhausted reference expansion budget: identical source must produce
    // the exact same spans and HTML in `update` and `update_in_place`.
    // 20 KiB def expanded 12 times exceeds the 100 KiB expansion budget in
    // just 6 resolutions so this stays fast under Miri too.
    let big_def = format!("[a]: {}\n\n{}", "x".repeat(20_000), "[a] ".repeat(12));
    let plain = Options::new();
    let ref_copy = OwnedDocument::parse(&big_def, Some(&plain)).unwrap();
    let mut ref_in_place = OwnedDocument::parse(&big_def, Some(&plain)).unwrap();
    let ref_updated = ref_copy.update(&big_def).unwrap();
    let ref_spans = ref_in_place.update_in_place(&big_def).unwrap();
    assert_eq!(ref_spans, ref_updated.spans);
    assert_eq!(
        ref_in_place.render_html().unwrap(),
        ref_updated.owned.render_html().unwrap()
    );
}

#[test]
fn trigger_window_handles_multibyte_utf8_transitions() {
    use std::sync::Mutex;

    let seen: Arc<Mutex<Vec<(usize, u32, u64)>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_hook = Arc::clone(&seen);
    let mut hooks = HostHooks::default();
    hooks.inline_trigger = Some(Box::new(move |window: &str, pos: u32, line_id: u64| {
        assert_eq!(
            window.as_bytes().get(pos as usize),
            Some(&b'$'),
            "cursor offset must land on trigger byte in valid UTF-8 window"
        );
        seen_hook.lock().unwrap().push((window.len(), pos, line_id));
        Ok(None)
    }));
    let host =
        HostExtension::from_hooks("utf8-win".to_string(), vec![], vec![b'$'], hooks).unwrap();
    let mut opts = Options::new();
    opts.enable_host(Arc::new(host)).unwrap();

    // > 12 KiB line packed with 3-byte (中) and 4-byte (😀) UTF-8 characters
    // interspersed with `$` triggers crossing stepped 2 KiB / 4 KiB window boundaries.
    let mut line = String::new();
    for i in 0..2200 {
        line.push(if i % 2 == 0 { '中' } else { '😀' });
        if i % 40 == 0 {
            line.push('$');
        }
    }
    line.push('\n');
    let doc = OwnedDocument::parse(&line, Some(&opts)).unwrap();
    let html = doc.render_html().unwrap();
    assert!(html.contains('😀') && html.contains('中'));

    let records = seen.lock().unwrap();
    assert!(records.len() > 40);
    for &(wlen, pos, _) in records.iter() {
        assert!(wlen <= 10 * 1024, "window length must stay bounded: {wlen}");
        assert!((pos as usize) < wlen);
    }
    let unique_ids: std::collections::HashSet<u64> = records.iter().map(|&(_, _, id)| id).collect();
    assert!(
        unique_ids.len() >= 2 && unique_ids.len() < records.len(),
        "expected stepped window transitions with reuse: {unique_ids:?} across {} calls",
        records.len()
    );
}

// ---------------------------------------------------------------------------
// Strictly additive `zmark_incremental_*` C ABI Miri soundness suite:
// covers create, eager/lazy byte & UTF-16 edits, borrowed splice iteration &
// invalidation, EditError atomic rollback, foreign snapshot rejection,
// snapshot/restore monotonic revisions, null/error handling, and free.
// ---------------------------------------------------------------------------

#[test]
#[allow(clippy::too_many_lines)]
fn incremental_c_abi_eager_lazy_utf16_snapshot_restore_and_rollback() {
    let mut err = ErrBuf::new();
    let opts = zmark_ffi::zmark_options_create();
    for ext in ["gfm", "footnotes", "heading_identifiers"] {
        assert_eq!(
            unsafe {
                zmark_ffi::zmark_options_enable_builtin(
                    opts,
                    ext.as_ptr().cast(),
                    ext.len(),
                    err.ptr(),
                    ERR_CAP,
                )
            },
            Status::ZMARK_OK,
            "{}",
            err.message()
        );
    }

    let initial = "# Title\n\nHi 😀 [link][r] and note[^1].\n\n[r]: https://example.com/1\n\n[^1]: Footnote one.\n";
    let doc = unsafe {
        zmark_ffi::zmark_incremental_create(
            opts,
            initial.as_ptr().cast(),
            initial.len(),
            err.ptr(),
            ERR_CAP,
        )
    };
    assert!(!doc.is_null(), "{}", err.message());

    // Initial revision == 0 and initial html materialization.
    let mut rev: u64 = 99;
    assert_eq!(
        unsafe { zmark_ffi::zmark_incremental_revision(doc, &raw mut rev, err.ptr(), ERR_CAP) },
        Status::ZMARK_OK
    );
    assert_eq!(rev, 0);

    let mut html_out = ZMarkString {
        data: ptr::null_mut(),
        len: 0,
    };
    assert_eq!(
        unsafe { zmark_ffi::zmark_incremental_html(doc, &raw mut html_out, err.ptr(), ERR_CAP) },
        Status::ZMARK_OK,
        "{}",
        err.message()
    );
    let mut running_html = unsafe {
        std::str::from_utf8(std::slice::from_raw_parts(
            html_out.data.cast::<u8>(),
            html_out.len,
        ))
    }
    .unwrap()
    .to_owned();
    unsafe { zmark_ffi::zmark_string_free(html_out) };

    // Take an O(1) snapshot at rev 0.
    let snap0 = unsafe { zmark_ffi::zmark_incremental_snapshot(doc, err.ptr(), ERR_CAP) };
    assert!(!snap0.is_null(), "{}", err.message());
    let mut snap_rev: u64 = 99;
    assert_eq!(
        unsafe {
            zmark_ffi::zmark_incremental_snapshot_revision(
                snap0,
                &raw mut snap_rev,
                err.ptr(),
                ERR_CAP,
            )
        },
        Status::ZMARK_OK
    );
    assert_eq!(snap_rev, 0);

    // Helper to apply C ZMarkEagerEditReport to a running HTML string.
    let apply_c_report = |html: &mut String, report: &zmark_ffi::ZMarkEagerEditReport| {
        if report.has_footer_patch != 0 {
            let fp = report.footer_patch;
            let repl = if fp.new_html_len == 0 {
                ""
            } else {
                unsafe {
                    std::str::from_utf8(std::slice::from_raw_parts(
                        fp.new_html.cast::<u8>(),
                        fp.new_html_len,
                    ))
                }
                .unwrap()
            };
            html.replace_range(fp.old_html_start..fp.old_html_end, repl);
        }
        if report.patches_len > 0 {
            let slice = unsafe { std::slice::from_raw_parts(report.patches, report.patches_len) };
            for sp in slice.iter().rev() {
                let repl = if sp.new_html_len == 0 {
                    ""
                } else {
                    unsafe {
                        std::str::from_utf8(std::slice::from_raw_parts(
                            sp.new_html.cast::<u8>(),
                            sp.new_html_len,
                        ))
                    }
                    .unwrap()
                };
                html.replace_range(sp.old_html_start..sp.old_html_end, repl);
            }
        }
    };

    // 1. Eager UTF-16 edit replacing astral emoji 😀 (2 UTF-16 units) after "# Title\n\nHi " (12 units).
    let mut report = std::mem::MaybeUninit::new(zmark_ffi::ZMarkEagerEditReport::default());
    let repl = "🚀!";
    let st = unsafe {
        zmark_ffi::zmark_incremental_apply_edit_utf16(
            doc,
            12,
            14,
            repl.as_ptr().cast(),
            repl.len(),
            report.as_mut_ptr(),
            err.ptr(),
            ERR_CAP,
        )
    };
    assert_eq!(st, Status::ZMARK_OK, "{}", err.message());
    let report_val = unsafe { report.assume_init() };
    assert_eq!(report_val.base_revision, 0);
    assert_eq!(report_val.new_revision, 1);
    apply_c_report(&mut running_html, &report_val);

    let mut full_out = ZMarkString {
        data: ptr::null_mut(),
        len: 0,
    };
    assert_eq!(
        unsafe { zmark_ffi::zmark_incremental_html(doc, &raw mut full_out, err.ptr(), ERR_CAP) },
        Status::ZMARK_OK
    );
    let actual_html = unsafe {
        std::str::from_utf8(std::slice::from_raw_parts(
            full_out.data.cast::<u8>(),
            full_out.len,
        ))
    }
    .unwrap()
    .to_owned();
    unsafe { zmark_ffi::zmark_string_free(full_out) };
    assert_eq!(running_html, actual_html);
    assert!(actual_html.contains("🚀!"));

    // 2. Surrogate-pair split error (offset 13 splits 🚀) -> ZMARK_ERR_INVALID + atomic rollback.
    let mut bad_report = std::mem::MaybeUninit::new(zmark_ffi::ZMarkEagerEditReport::default());
    let st_bad = unsafe {
        zmark_ffi::zmark_incremental_apply_edit_utf16(
            doc,
            13,
            14,
            b"x".as_ptr().cast(),
            1,
            bad_report.as_mut_ptr(),
            err.ptr(),
            ERR_CAP,
        )
    };
    assert_eq!(st_bad, Status::ZMARK_ERR_INVALID);
    assert!(err.message().contains("surrogate"));
    assert_eq!(
        unsafe { zmark_ffi::zmark_incremental_revision(doc, &raw mut rev, err.ptr(), ERR_CAP) },
        Status::ZMARK_OK
    );
    assert_eq!(rev, 1, "revision must not change on atomic rollback");

    // 3. Invalid UTF-8 byte boundary (byte inside 🚀) -> ZMARK_ERR_INVALID + atomic rollback.
    let st_utf8_bd = unsafe {
        zmark_ffi::zmark_incremental_apply_edit(
            doc,
            13,
            14,
            b"y".as_ptr().cast(),
            1,
            bad_report.as_mut_ptr(),
            err.ptr(),
            ERR_CAP,
        )
    };
    assert_eq!(st_utf8_bd, Status::ZMARK_ERR_INVALID);
    assert!(err.message().contains("UTF-8"));

    // 4. Eager UTF-8 byte edit updating link def + footnote text (triggers footer patch).
    let cur_src = initial.replace("😀", "🚀!");
    let fn_off = cur_src.find("Footnote one.").unwrap();
    let new_fn = "Footnote updated.";
    let st2 = unsafe {
        zmark_ffi::zmark_incremental_apply_edit(
            doc,
            fn_off,
            fn_off + "Footnote one.".len(),
            new_fn.as_ptr().cast(),
            new_fn.len(),
            report.as_mut_ptr(),
            err.ptr(),
            ERR_CAP,
        )
    };
    assert_eq!(st2, Status::ZMARK_OK, "{}", err.message());
    let report_val2 = unsafe { report.assume_init() };
    assert_eq!(report_val2.base_revision, 1);
    assert_eq!(report_val2.new_revision, 2);
    assert_ne!(report_val2.has_footer_patch, 0);
    apply_c_report(&mut running_html, &report_val2);

    let mut full_out2 = ZMarkString {
        data: ptr::null_mut(),
        len: 0,
    };
    assert_eq!(
        unsafe { zmark_ffi::zmark_incremental_html(doc, &raw mut full_out2, err.ptr(), ERR_CAP) },
        Status::ZMARK_OK
    );
    let actual_html2 = unsafe {
        std::str::from_utf8(std::slice::from_raw_parts(
            full_out2.data.cast::<u8>(),
            full_out2.len,
        ))
    }
    .unwrap()
    .to_owned();
    unsafe { zmark_ffi::zmark_string_free(full_out2) };
    assert_eq!(running_html, actual_html2);

    // 5. Lazy byte & UTF-16 edits + render_block_range + problems.
    let mut lazy = std::mem::MaybeUninit::new(zmark_ffi::ZMarkLazyInvalidation::default());
    let broken = " [missing][nope]";
    let cur_src2 = cur_src.replace("Footnote one.", new_fn);
    let title_end = "# Title".len();
    assert_eq!(
        unsafe {
            zmark_ffi::zmark_incremental_apply_edit_lazy(
                doc,
                title_end,
                title_end,
                broken.as_ptr().cast(),
                broken.len(),
                lazy.as_mut_ptr(),
                err.ptr(),
                ERR_CAP,
            )
        },
        Status::ZMARK_OK,
        "{}",
        err.message()
    );
    let lazy_val = unsafe { lazy.assume_init() };
    assert_eq!(lazy_val.base_revision, 2);
    assert_eq!(lazy_val.new_revision, 3);
    if lazy_val.dirty_block_ranges_len > 0 {
        let dirty = unsafe {
            std::slice::from_raw_parts(lazy_val.dirty_block_ranges, lazy_val.dirty_block_ranges_len)
        };
        assert!(dirty[0].start < dirty[0].end);
    }

    let mut range_out = ZMarkString {
        data: ptr::null_mut(),
        len: 0,
    };
    assert_eq!(
        unsafe {
            zmark_ffi::zmark_incremental_render_block_range(
                doc,
                0,
                1,
                &raw mut range_out,
                err.ptr(),
                ERR_CAP,
            )
        },
        Status::ZMARK_OK,
        "{}",
        err.message()
    );
    let range_html = unsafe {
        std::str::from_utf8(std::slice::from_raw_parts(
            range_out.data.cast::<u8>(),
            range_out.len,
        ))
    }
    .unwrap()
    .to_owned();
    unsafe { zmark_ffi::zmark_string_free(range_out) };
    assert!(range_html.contains("Title [missing][nope]"));

    let mut probs = zmark_ffi::ZMarkProblemList {
        items: ptr::null(),
        len: 0,
    };
    assert_eq!(
        unsafe { zmark_ffi::zmark_incremental_problems(doc, &raw mut probs, err.ptr(), ERR_CAP) },
        Status::ZMARK_OK
    );
    assert_eq!(probs.len, 1);
    let first_prob = unsafe { &*probs.items };
    let prob_msg = unsafe {
        std::str::from_utf8(std::slice::from_raw_parts(
            first_prob.message.cast::<u8>(),
            first_prob.message_len,
        ))
    }
    .unwrap();
    assert!(prob_msg.contains("nope"), "unexpected problem: {prob_msg}");

    // Lazy UTF-16 edit deleting the broken ref back out.
    let _ = cur_src2;
    assert_eq!(
        unsafe {
            zmark_ffi::zmark_incremental_apply_edit_utf16_lazy(
                doc,
                title_end,
                title_end + broken.len(),
                ptr::null(),
                0,
                lazy.as_mut_ptr(),
                err.ptr(),
                ERR_CAP,
            )
        },
        Status::ZMARK_OK,
        "{}",
        err.message()
    );
    assert_eq!(
        unsafe { zmark_ffi::zmark_incremental_problems(doc, &raw mut probs, err.ptr(), ERR_CAP) },
        Status::ZMARK_OK
    );
    assert_eq!(probs.len, 0);

    // 6. Foreign snapshot rejection without mutating either document.
    let other = unsafe {
        zmark_ffi::zmark_incremental_create(opts, b"other\n".as_ptr().cast(), 6, err.ptr(), ERR_CAP)
    };
    assert!(!other.is_null());
    let foreign_snap = unsafe { zmark_ffi::zmark_incremental_snapshot(other, err.ptr(), ERR_CAP) };
    assert!(!foreign_snap.is_null());
    assert_eq!(
        unsafe { zmark_ffi::zmark_incremental_restore(doc, foreign_snap, err.ptr(), ERR_CAP) },
        Status::ZMARK_ERR_INVALID
    );
    assert_eq!(
        unsafe { zmark_ffi::zmark_incremental_revision(doc, &raw mut rev, err.ptr(), ERR_CAP) },
        Status::ZMARK_OK
    );
    assert_eq!(rev, 4);

    // 7. Valid restore advances revision monotonically (4 -> 5) and restores rev-0 HTML.
    assert_eq!(
        unsafe { zmark_ffi::zmark_incremental_restore(doc, snap0, err.ptr(), ERR_CAP) },
        Status::ZMARK_OK,
        "{}",
        err.message()
    );
    assert_eq!(
        unsafe { zmark_ffi::zmark_incremental_revision(doc, &raw mut rev, err.ptr(), ERR_CAP) },
        Status::ZMARK_OK
    );
    assert_eq!(rev, 5);
    let mut full_out3 = ZMarkString {
        data: ptr::null_mut(),
        len: 0,
    };
    assert_eq!(
        unsafe { zmark_ffi::zmark_incremental_html(doc, &raw mut full_out3, err.ptr(), ERR_CAP) },
        Status::ZMARK_OK
    );
    let restored_html = unsafe {
        std::str::from_utf8(std::slice::from_raw_parts(
            full_out3.data.cast::<u8>(),
            full_out3.len,
        ))
    }
    .unwrap()
    .to_owned();
    unsafe { zmark_ffi::zmark_string_free(full_out3) };
    assert!(restored_html.contains("😀"));
    assert!(restored_html.contains("Footnote one."));

    // 8. Null / invalid-UTF-8 / too-large input checks + null frees.
    assert_eq!(
        unsafe {
            zmark_ffi::zmark_incremental_revision(ptr::null(), &raw mut rev, err.ptr(), ERR_CAP)
        },
        Status::ZMARK_ERR_NULL
    );
    assert_eq!(
        unsafe { zmark_ffi::zmark_incremental_revision(doc, ptr::null_mut(), err.ptr(), ERR_CAP) },
        Status::ZMARK_ERR_NULL
    );
    assert_eq!(
        unsafe {
            zmark_ffi::zmark_incremental_apply_edit(
                doc,
                0,
                0,
                b"\xff".as_ptr().cast(),
                1,
                report.as_mut_ptr(),
                err.ptr(),
                ERR_CAP,
            )
        },
        Status::ZMARK_ERR_UTF8
    );
    assert_eq!(
        unsafe {
            zmark_ffi::zmark_incremental_render_block_range(
                doc,
                0,
                1,
                ptr::null_mut(),
                err.ptr(),
                ERR_CAP,
            )
        },
        Status::ZMARK_ERR_NULL
    );
    assert_eq!(
        unsafe { zmark_ffi::zmark_incremental_restore(doc, ptr::null(), err.ptr(), ERR_CAP) },
        Status::ZMARK_ERR_NULL
    );
    assert!(
        unsafe { zmark_ffi::zmark_incremental_snapshot(ptr::null(), err.ptr(), ERR_CAP) }.is_null()
    );
    assert_eq!(
        unsafe {
            zmark_ffi::zmark_incremental_snapshot_revision(
                ptr::null(),
                &raw mut snap_rev,
                err.ptr(),
                ERR_CAP,
            )
        },
        Status::ZMARK_ERR_NULL
    );

    unsafe {
        zmark_ffi::zmark_incremental_snapshot_free(foreign_snap);
        zmark_ffi::zmark_incremental_snapshot_free(snap0);
        zmark_ffi::zmark_incremental_snapshot_free(ptr::null_mut());
        zmark_ffi::zmark_incremental_free(other);
        zmark_ffi::zmark_incremental_free(doc);
        zmark_ffi::zmark_incremental_free(ptr::null_mut());
        zmark_ffi::zmark_options_free(opts);
    }
}

#[test]
fn incremental_doc_drains_and_isolates_host_extension_and_highlighter_errors() {
    // 1. Safe IncrementalDoc + throwing highlighter + shared Options isolation.
    let mut hl_opts = Options::new();
    hl_opts.set_highlighter(Box::new(|code, lang| {
        if lang == "boom" {
            Err("hl-boom".to_string())
        } else if lang == "ok" {
            Ok(Some(format!("<b>{code}</b>")))
        } else {
            Ok(None)
        }
    }));

    let mut failing =
        zmark_ffi::safe::IncrementalDoc::parse("```boom\nx\n```\n", Some(&hl_opts)).expect("parse");
    // Lazy open: highlighter has not run yet.
    assert_eq!(failing.problems().unwrap(), Vec::new());
    let html = failing.html().unwrap();
    assert_eq!(
        html,
        "<pre><code class=\"language-boom\">x\n</code></pre>\n"
    );
    let probs = failing.problems().unwrap();
    assert_eq!(probs.len(), 1);
    assert!(probs[0].message.contains("highlighter: hl-boom"));

    // Snapshot taken after html() remembers cached render error on restore.
    let snap_after_hl = failing.snapshot();

    // Sibling doc sharing the exact same Options stays completely clean.
    let mut clean = zmark_ffi::safe::IncrementalDoc::parse("```ok\ny\n```\n", Some(&hl_opts))
        .expect("clean parse");
    assert_eq!(
        clean.html().unwrap(),
        "<pre><code class=\"language-ok\"><b>y\n</b></code></pre>\n"
    );
    assert_eq!(clean.problems().unwrap(), Vec::new());

    // Eager edit removing the failing code fence clears the latched error.
    let len = failing.source_bytes();
    let _ = failing.apply_edit_eager(0..len, "plain text\n").unwrap();
    assert_eq!(failing.problems().unwrap(), Vec::new());

    // Restoring snap_after_hl restores the cached error, and re-introducing boom latches again.
    failing.restore(&snap_after_hl).unwrap();
    assert_eq!(failing.problems().unwrap().len(), 1);

    // Lazy edit + render_block_range latches highlighter error on viewport render.
    let len2 = failing.source_bytes();
    let _ = failing
        .apply_edit_lazy(0..len2, "```boom\nz\n```\n")
        .unwrap();
    assert_eq!(failing.problems().unwrap(), Vec::new());
    let _ = failing.render_block_range(0..1).unwrap();
    let vp_probs = failing.problems().unwrap();
    assert_eq!(vp_probs.len(), 1);
    assert!(vp_probs[0].message.contains("highlighter: hl-boom"));

    // Lazy-open with throwing highlighter -> direct eager edit clearing fence
    // does NOT inherit stale error from pre-materializing the old revision.
    let mut lazy_clear =
        zmark_ffi::safe::IncrementalDoc::parse("```boom\nx\n```\n", Some(&hl_opts)).expect("parse");
    let lazy_len = lazy_clear.source_bytes();
    let _ = lazy_clear.apply_edit_eager(0..lazy_len, "clean\n").unwrap();
    assert_eq!(lazy_clear.problems().unwrap(), Vec::new());

    // 2. Safe IncrementalDoc + failing HostExtension + snapshot/restore + isolation.
    let ext_opts = tz_fail_options();
    let mut ext_doc = zmark_ffi::safe::IncrementalDoc::parse("GMT\n\nfail\n", Some(&ext_opts))
        .expect("ext parse");
    let ext_probs = ext_doc.problems().unwrap();
    assert_eq!(ext_probs.len(), 1);
    assert!(ext_probs[0].message.contains("extension 'tz-fail'"));
    let ext_snap = ext_doc.snapshot();

    // Sibling doc sharing the exact same HostExtension Options stays clean.
    let mut ext_clean =
        zmark_ffi::safe::IncrementalDoc::parse("GMT\n\nok\n", Some(&ext_opts)).expect("clean ext");
    assert_eq!(ext_clean.html().unwrap(), "<p>UTC</p>\n<p>ok</p>\n");
    assert_eq!(ext_clean.problems().unwrap(), Vec::new());

    // Recovery edit clears the extension error; restore brings it back.
    let ext_len = ext_doc.source_bytes();
    let _ = ext_doc.apply_edit_eager(0..ext_len, "GMT\n\nok\n").unwrap();
    assert_eq!(ext_doc.problems().unwrap(), Vec::new());
    ext_doc.restore(&ext_snap).unwrap();
    assert_eq!(ext_doc.problems().unwrap().len(), 1);
}

#[test]
fn incremental_doc_rejected_edit_and_snapshot_restore_preserve_highlighter_errors() {
    // Lazy-open with throwing highlighter -> invalid UTF-8 byte & UTF-16
    // surrogate-split edits must reject before materializing (0 highlighter
    // calls), and snapshot -> restore -> html() must still invoke the
    // highlighter once and report the failure identically.
    let src_emoji = "a😀\n\n```boom\nx\n```\n";
    let expected_emoji_html = "<p>a😀</p>\n<pre><code class=\"language-boom\">x\n</code></pre>\n";
    for is_utf16 in [false, true] {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls_ref = std::sync::Arc::clone(&calls);
        let mut counted_opts = zmark_ffi::safe::Options::new();
        counted_opts.set_highlighter(Box::new(move |_code, lang| {
            calls_ref.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if lang == "boom" {
                Err(String::from("hl-boom"))
            } else {
                Ok(None)
            }
        }));

        let mut doc_direct =
            zmark_ffi::safe::IncrementalDoc::parse(src_emoji, Some(&counted_opts)).expect("parse");
        let res_direct = if is_utf16 {
            doc_direct.apply_edit_utf16_eager(2..3, "x")
        } else {
            doc_direct.apply_edit_eager(2..3, "x")
        };
        assert!(res_direct.is_err());
        assert_eq!(doc_direct.revision(), 0);
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::Relaxed),
            0,
            "rejected edit must not materialize HTML or invoke highlighter"
        );
        assert_eq!(doc_direct.problems().unwrap(), Vec::new());
        assert_eq!(doc_direct.html().unwrap(), expected_emoji_html);
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert_eq!(doc_direct.problems().unwrap().len(), 1);

        calls.store(0, std::sync::atomic::Ordering::Relaxed);
        let mut doc_snap =
            zmark_ffi::safe::IncrementalDoc::parse(src_emoji, Some(&counted_opts)).expect("parse");
        let res_snap = if is_utf16 {
            doc_snap.apply_edit_utf16_eager(2..3, "x")
        } else {
            doc_snap.apply_edit_eager(2..3, "x")
        };
        assert!(res_snap.is_err());
        assert_eq!(doc_snap.revision(), 0);
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 0);
        let snap = doc_snap.snapshot();
        doc_snap.restore(&snap).unwrap();
        assert_eq!(doc_snap.problems().unwrap(), Vec::new());
        assert_eq!(doc_snap.html().unwrap(), expected_emoji_html);
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1);
        let probs = doc_snap.problems().unwrap();
        assert_eq!(probs.len(), 1);
        assert!(probs[0].message.contains("highlighter: hl-boom"));
    }

    // No-op eager edit on unmaterialized doc materializes base and records the
    // highlighter error persistently across snapshot -> restore -> html().
    let mut hl_opts = Options::new();
    hl_opts.set_highlighter(Box::new(|_code, lang| {
        if lang == "boom" {
            Err("hl-boom".to_string())
        } else {
            Ok(None)
        }
    }));
    let mut noop_doc =
        zmark_ffi::safe::IncrementalDoc::parse(src_emoji, Some(&hl_opts)).expect("parse");
    let rep = noop_doc.apply_edit_eager(0..0, "").unwrap();
    assert_eq!(rep.new_revision, rep.base_revision);
    assert_eq!(noop_doc.problems().unwrap().len(), 1);
    let snap = noop_doc.snapshot();
    noop_doc.restore(&snap).unwrap();
    assert_eq!(noop_doc.html().unwrap(), expected_emoji_html);
    assert_eq!(noop_doc.problems().unwrap().len(), 1);
}

#[test]
#[allow(clippy::too_many_lines)]
fn c_abi_incremental_problems_refreshes_after_highlighter_error() {
    unsafe extern "C" fn c_hl(
        _ctx: *mut c_void,
        _code: *const u8,
        _code_len: usize,
        language: *const u8,
        language_len: usize,
        _out: *mut ZMarkSpan,
    ) -> i32 {
        let lang = unsafe { std::slice::from_raw_parts(language, language_len) };
        if lang == b"boom" { -1 } else { 0 }
    }

    let mut err = ErrBuf::new();
    let c_opts = zmark_ffi::zmark_options_create();
    let mut hl = zmark_ffi::ZMarkHighlighter::default();
    hl.highlight = Some(c_hl);
    assert_eq!(
        unsafe {
            zmark_ffi::zmark_options_set_highlighter(c_opts, &raw const hl, err.ptr(), ERR_CAP)
        },
        Status::ZMARK_OK,
        "{}",
        err.message()
    );

    let bad_src = "```boom\nx\n```\n";
    let c_doc = unsafe {
        zmark_ffi::zmark_incremental_create(
            c_opts,
            bad_src.as_ptr().cast(),
            bad_src.len(),
            err.ptr(),
            ERR_CAP,
        )
    };
    assert!(!c_doc.is_null());

    // Call problems() BEFORE html(): caches 0 entries.
    let mut before_list = zmark_ffi::ZMarkProblemList {
        items: ptr::null(),
        len: 0,
    };
    assert_eq!(
        unsafe {
            zmark_ffi::zmark_incremental_problems(c_doc, &raw mut before_list, err.ptr(), ERR_CAP)
        },
        Status::ZMARK_OK
    );
    assert_eq!(before_list.len, 0);

    // Render html(): latches highlighter error.
    let mut out_html = ZMarkString {
        data: ptr::null_mut(),
        len: 0,
    };
    assert_eq!(
        unsafe { zmark_ffi::zmark_incremental_html(c_doc, &raw mut out_html, err.ptr(), ERR_CAP) },
        Status::ZMARK_OK
    );
    unsafe { zmark_ffi::zmark_string_free(out_html) };

    // Call problems() AFTER html(): must refresh and report the highlighter error!
    let mut after_list = zmark_ffi::ZMarkProblemList {
        items: ptr::null(),
        len: 0,
    };
    assert_eq!(
        unsafe {
            zmark_ffi::zmark_incremental_problems(c_doc, &raw mut after_list, err.ptr(), ERR_CAP)
        },
        Status::ZMARK_OK
    );
    assert_eq!(after_list.len, 1);
    let item = unsafe { &*after_list.items };
    let msg = unsafe {
        std::str::from_utf8(std::slice::from_raw_parts(
            item.message.cast::<u8>(),
            item.message_len,
        ))
    }
    .unwrap();
    assert!(msg.contains("highlighter"), "unexpected message: {msg}");

    // Sibling C incremental doc sharing c_opts stays clean.
    let ok_src = "```txt\nx\n```\n";
    let c_clean = unsafe {
        zmark_ffi::zmark_incremental_create(
            c_opts,
            ok_src.as_ptr().cast(),
            ok_src.len(),
            err.ptr(),
            ERR_CAP,
        )
    };
    assert!(!c_clean.is_null());
    let mut ok_html = ZMarkString {
        data: ptr::null_mut(),
        len: 0,
    };
    assert_eq!(
        unsafe { zmark_ffi::zmark_incremental_html(c_clean, &raw mut ok_html, err.ptr(), ERR_CAP) },
        Status::ZMARK_OK
    );
    unsafe { zmark_ffi::zmark_string_free(ok_html) };
    let mut ok_probs = zmark_ffi::ZMarkProblemList {
        items: ptr::null(),
        len: 0,
    };
    assert_eq!(
        unsafe {
            zmark_ffi::zmark_incremental_problems(c_clean, &raw mut ok_probs, err.ptr(), ERR_CAP)
        },
        Status::ZMARK_OK
    );
    assert_eq!(ok_probs.len, 0);

    unsafe {
        zmark_ffi::zmark_incremental_free(c_clean);
        zmark_ffi::zmark_incremental_free(c_doc);
        zmark_ffi::zmark_options_free(c_opts);
    }
}

#[test]
fn incremental_doc_noop_byte_and_utf16_edits_keep_revision_unchanged() {
    // Regression for fuzz/fuzz_targets/incremental_doc.rs seed [0x03, 0xff, 0x00]:
    // a zero-length no-op edit keeps `new_revision == base_revision`.
    let mut doc = zmark_ffi::safe::IncrementalDoc::parse("", None).unwrap();
    let rep_b = doc.apply_edit_eager(0..0, "").unwrap();
    assert_eq!(rep_b.base_revision, 0);
    assert_eq!(rep_b.new_revision, 0);
    assert_eq!(doc.revision(), 0);

    let rep_u16 = doc.apply_edit_utf16_eager(0..0, "").unwrap();
    assert_eq!(rep_u16.base_revision, 0);
    assert_eq!(rep_u16.new_revision, 0);
    assert_eq!(doc.revision(), 0);
}
