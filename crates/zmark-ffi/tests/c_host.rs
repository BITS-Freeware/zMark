//! The host extension and highlighter tables of the C ABI, filled in
//! from Rust the way a C host fills them. `c-tests/test_ffi.c` drives
//! the same tables from C; here every hook is on one table, each answer
//! crosses the boundary both ways, and the context's ownership is
//! counted.

use std::ffi::{c_char, c_void};
use std::fmt::Write as _;
use std::ptr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use zmark_ffi::{
    DocumentHandle, OptionsHandle, Status, ZMARK_ATTR_BOOL, ZMARK_ATTR_INT, ZMARK_ATTR_STR,
    ZMARK_CONTINUE_KEEP, ZMARK_INCREMENTAL_BLOCK_LOCAL, ZMARK_INCREMENTAL_BLOCK_LOCAL_PASS,
    ZMARK_INCREMENTAL_FULL_PARSE, ZMARK_INLINE_NODE, ZMARK_OUT_HTML, ZMARK_START_CLAIM,
    ZMARK_START_REST, ZMarkAttr, ZMarkChangeList, ZMarkChild, ZMarkChildFetch,
    ZMarkContinueDecision, ZMarkHighlighter, ZMarkHostVTable, ZMarkInlineDecision, ZMarkKindDecl,
    ZMarkRendered, ZMarkSpan, ZMarkStartDecision, ZMarkString,
};

const ERR_CAP: usize = 256;

/// What a call wrote into its error buffer.
fn message(buffer: &[u8; ERR_CAP]) -> String {
    let end = buffer.iter().position(|&byte| byte == 0).expect("a NUL");
    String::from_utf8(buffer[..end].to_vec()).expect("UTF-8")
}

/// Runs `call` with an error buffer, and returns its answer and message.
fn with_err<T>(call: impl FnOnce(*mut c_char, usize) -> T) -> (T, String) {
    let mut buffer = [0_u8; ERR_CAP];
    let answer = call(buffer.as_mut_ptr().cast(), ERR_CAP);
    (answer, message(&buffer))
}

fn span(text: &str) -> ZMarkSpan {
    ZMarkSpan {
        data: text.as_ptr(),
        len: text.len(),
    }
}

/// # Safety
/// The span must be a valid read of UTF-8.
unsafe fn text<'a>(data: *const u8, len: usize) -> &'a str {
    if len == 0 {
        return "";
    }
    std::str::from_utf8(unsafe { std::slice::from_raw_parts(data, len) }).expect("UTF-8")
}

/// The attributes a hook is given, as `name=value` in the type each is
/// passed as.
///
/// # Safety
/// `attrs` must be a valid read of `len` entries.
unsafe fn attrs_text(attrs: *const ZMarkAttr, len: usize) -> String {
    let mut out = String::new();
    for index in 0..len {
        let attr = unsafe { &*attrs.add(index) };
        let name = unsafe { text(attr.name.data, attr.name.len) };
        match attr.tag {
            ZMARK_ATTR_STR => {
                let value = unsafe { text(attr.text.data, attr.text.len) };
                write!(out, " {name}={value:?}").unwrap();
            }
            ZMARK_ATTR_INT => write!(out, " {name}={}", attr.number).unwrap(),
            ZMARK_ATTR_BOOL => write!(out, " {name}={}", attr.number != 0).unwrap(),
            tag => panic!("the attribute tag {tag}"),
        }
    }
    out
}

/// A host's context: the text its last answer points into, and how often
/// it has been given back.
#[derive(Default)]
struct Host {
    answer: Mutex<String>,
    freed: AtomicUsize,
}

impl Host {
    /// The host behind the context pointer a hook is given.
    ///
    /// # Safety
    /// `ctx` must be a pointer to a live `Host`.
    unsafe fn at<'a>(ctx: *mut c_void) -> &'a Host {
        assert!(!ctx.is_null(), "the hook gets the context it came with");
        unsafe { &*ctx.cast::<Host>() }
    }

    fn ctx(&self) -> *mut c_void {
        ptr::from_ref(self).cast_mut().cast()
    }

    /// Answers a rendering hook with `html`, which the engine reads
    /// before the hook's caller returns.
    ///
    /// # Safety
    /// `out` must be valid to write.
    unsafe fn answer(&self, html: String, out: *mut ZMarkRendered) -> i32 {
        let mut answer = self.answer.lock().unwrap();
        *answer = html;
        unsafe {
            out.write(ZMarkRendered {
                tag: ZMARK_OUT_HTML,
                html: span(&answer),
            });
        }
        1
    }
}

unsafe extern "C" fn free_host(ctx: *mut c_void) {
    unsafe { Host::at(ctx) }
        .freed
        .fetch_add(1, Ordering::Relaxed);
}

/// The attributes a start answers with, one of each type.
static START_ATTRS: [StaticAttr; 3] = [
    StaticAttr("label", ZMARK_ATTR_STR, 0, "two words"),
    StaticAttr("rank", ZMARK_ATTR_INT, -3, ""),
    StaticAttr("open", ZMARK_ATTR_BOOL, 1, ""),
];

struct StaticAttr(&'static str, i32, i64, &'static str);

/// The C form of [`START_ATTRS`], for one call: leaked, as a C host's
/// would be static.
fn start_attrs() -> &'static [ZMarkAttr] {
    let attrs: Vec<ZMarkAttr> = START_ATTRS
        .iter()
        .map(|StaticAttr(name, tag, number, value)| ZMarkAttr {
            name: span(name),
            tag: *tag,
            number: *number,
            text: span(value),
        })
        .collect();
    Vec::leak(attrs)
}

/// `:box` opens a box over the rest of its line; `? ` claims the item it
/// stands in.
unsafe extern "C" fn block_start(
    ctx: *mut c_void,
    line: *const u8,
    line_len: usize,
    _indented: i32,
    _column: u32,
    container: *const u8,
    container_len: usize,
    out: *mut ZMarkStartDecision,
) -> i32 {
    let _ = unsafe { Host::at(ctx) };
    let line = unsafe { text(line, line_len) };
    let inside = unsafe { text(container, container_len) };
    let (tag, columns) = if line.starts_with(":box") && inside != "box" {
        (ZMARK_START_REST, 0)
    } else if line.starts_with("? ") {
        (ZMARK_START_CLAIM, 2)
    } else {
        return 0;
    };
    let attrs = start_attrs();
    unsafe {
        out.write(ZMarkStartDecision {
            tag,
            kind: span("box"),
            attrs: attrs.as_ptr(),
            attrs_len: attrs.len(),
            columns,
        });
    }
    1
}

unsafe extern "C" fn block_continue(
    ctx: *mut c_void,
    _line: *const u8,
    _line_len: usize,
    _indented: i32,
    _column: u32,
    blank: i32,
    out: *mut ZMarkContinueDecision,
) -> i32 {
    let _ = unsafe { Host::at(ctx) };
    if blank != 0 {
        return 0;
    }
    unsafe {
        out.write(ZMarkContinueDecision {
            tag: ZMARK_CONTINUE_KEEP,
            columns: 0,
        });
    }
    1
}

/// `%name` becomes a variable, with the name as its attribute.
unsafe extern "C" fn inline_trigger(
    ctx: *mut c_void,
    line: *const u8,
    line_len: usize,
    pos: u32,
    _line_id: u64,
    out: *mut ZMarkInlineDecision,
) -> i32 {
    let _ = unsafe { Host::at(ctx) };
    let rest = &unsafe { text(line, line_len) }[pos as usize + 1..];
    let end = rest
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(rest.len());
    if end == 0 {
        return 0;
    }
    let attrs = Vec::leak(vec![ZMarkAttr {
        name: span("name"),
        tag: ZMARK_ATTR_STR,
        number: 0,
        text: span(&rest[..end]),
    }]);
    unsafe {
        out.write(ZMarkInlineDecision {
            tag: ZMARK_INLINE_NODE,
            kind: span("variable"),
            end: u32::try_from(end + 1).unwrap(),
            attrs: attrs.as_ptr(),
            attrs_len: attrs.len(),
        });
    }
    1
}

unsafe extern "C" fn render(
    ctx: *mut c_void,
    kind: *const u8,
    kind_len: usize,
    attrs: *const ZMarkAttr,
    attrs_len: usize,
    children: *const u8,
    children_len: usize,
    out: *mut ZMarkRendered,
) -> i32 {
    let kind = unsafe { text(kind, kind_len) };
    let attrs = unsafe { attrs_text(attrs, attrs_len) };
    let children = unsafe { text(children, children_len) };
    let html = format!("<{kind}{attrs}>{children}</{kind}>");
    unsafe { Host::at(ctx).answer(html, out) }
}

/// The claimed item, its children fetched one by one, and one too many.
unsafe extern "C" fn render_override(
    ctx: *mut c_void,
    kind: *const u8,
    kind_len: usize,
    attrs: *const ZMarkAttr,
    attrs_len: usize,
    count: u32,
    fetch: ZMarkChildFetch,
    fetch_ctx: *mut c_void,
    out: *mut ZMarkRendered,
) -> i32 {
    let kind = unsafe { text(kind, kind_len) };
    let mut html = format!("<claimed {kind}{}>", unsafe {
        attrs_text(attrs, attrs_len)
    });
    let mut child = span("");
    for index in 0..count {
        assert_eq!(unsafe { fetch(fetch_ctx, index, &raw mut child) }, 0);
        write!(html, "[{}]", unsafe { text(child.data, child.len) }).unwrap();
    }
    assert!(unsafe { fetch(fetch_ctx, count, &raw mut child) } < 0);
    html.push_str("</claimed>");
    unsafe { Host::at(ctx).answer(html, out) }
}

/// A list, with what the engine says of it.
unsafe extern "C" fn render_kind(
    ctx: *mut c_void,
    kind: *const u8,
    kind_len: usize,
    attrs: *const ZMarkAttr,
    attrs_len: usize,
    children: *const ZMarkChild,
    children_len: usize,
    start: usize,
    end: usize,
    out: *mut ZMarkRendered,
) -> i32 {
    let kind = unsafe { text(kind, kind_len) };
    let attrs = unsafe { attrs_text(attrs, attrs_len) };
    let mut html = format!("<{kind}{attrs} at={start}..{end}>");
    for index in 0..children_len {
        let child = unsafe { &*children.add(index) };
        write!(
            html,
            "({}: {})",
            unsafe { text(child.kind.data, child.kind.len) },
            unsafe { text(child.html.data, child.html.len) }.trim_end()
        )
        .unwrap();
    }
    html.push('\n');
    unsafe { Host::at(ctx).answer(html, out) }
}

/// Calls `enable` with the table above for `host`, changed by `change`.
fn with_table<T>(
    host: &Host,
    change: impl FnOnce(&mut ZMarkHostVTable),
    enable: impl FnOnce(*const ZMarkHostVTable) -> T,
) -> T {
    let attrs = [span("label"), span("rank"), span("open")];
    let names = [span("name")];
    let kinds =
        [("box", &attrs[..]), ("variable", &names[..])].map(|(kind, attrs)| ZMarkKindDecl {
            kind: span(kind),
            container: 1,
            inline_text: 0,
            attrs: attrs.as_ptr(),
            attrs_len: attrs.len(),
        });
    let render_kinds = [span("list")];
    let mut table = ZMarkHostVTable::default();
    table.ctx = host.ctx();
    table.free_ctx = Some(free_host);
    table.name = span("host");
    table.kinds = kinds.as_ptr();
    table.kinds_len = kinds.len();
    table.triggers = b"%".as_ptr();
    table.triggers_len = 1;
    table.block_start = Some(block_start);
    table.block_continue = Some(block_continue);
    table.inline_trigger = Some(inline_trigger);
    table.render = Some(render);
    table.render_override = Some(render_override);
    table.render_kinds = render_kinds.as_ptr();
    table.render_kinds_len = render_kinds.len();
    table.render_kind = Some(render_kind);
    change(&mut table);
    enable(&raw const table)
}

fn enable(
    options: *mut OptionsHandle,
    host: &Host,
    change: impl FnOnce(&mut ZMarkHostVTable),
) -> (Status, String) {
    with_table(host, change, |table| {
        with_err(|err, cap| unsafe {
            zmark_ffi::zmark_options_enable_host(options, table, err, cap)
        })
    })
}

fn parse(options: *const OptionsHandle, source: &str) -> *mut DocumentHandle {
    let (document, error) = with_err(|err, cap| unsafe {
        zmark_ffi::zmark_parse(options, source.as_ptr().cast(), source.len(), err, cap)
    });
    assert!(!document.is_null(), "{error}");
    document
}

fn empty() -> ZMarkString {
    ZMarkString {
        data: ptr::null_mut(),
        len: 0,
    }
}

/// Copies and frees a string the library returned.
fn take(value: ZMarkString) -> String {
    let copied = unsafe { text(value.data.cast_const().cast(), value.len) }.to_owned();
    unsafe { zmark_ffi::zmark_string_free(value) };
    copied
}

fn html(document: *const DocumentHandle) -> String {
    let mut out = empty();
    let (status, error) = with_err(|err, cap| unsafe {
        zmark_ffi::zmark_document_html(document, &raw mut out, err, cap)
    });
    assert_eq!(status, Status::ZMARK_OK, "{error}");
    take(out)
}

#[test]
fn every_hook_gets_and_gives_what_the_table_says() {
    let host = Host::default();
    let options = zmark_ffi::zmark_options_create();
    assert_eq!(
        enable(options, &host, |_| ()),
        (Status::ZMARK_OK, String::new())
    );
    for (source, expected) in [
        // The declared attributes reach `render` as text.
        (
            ":box\n",
            "<box label=\"two words\" rank=\"-3\" open=\"true\"><p>:box</p>\n</box>",
        ),
        (
            "a %b1 c\n",
            "<p>a <variable name=\"b1\"></variable> c</p>\n",
        ),
        // A core node's reach `render_kind` in their own types, and a
        // claimed node's `render_override`.
        (
            "3) a\n4) b\n",
            "<list ordered=true start=3 tight=true at=0..9>(item: <li>a</li>)(item: <li>b</li>)\n",
        ),
        (
            "- ? why\n",
            "<list ordered=false start=0 tight=true at=0..7>\
             (item: <claimed item label=\"two words\" rank=-3 open=true>[why]</claimed>)\n",
        ),
    ] {
        let document = parse(options, source);
        assert_eq!(html(document), expected, "{source:?}");
        unsafe { zmark_ffi::zmark_document_free(document) };
    }
    unsafe { zmark_ffi::zmark_options_free(options) };
}

/// `free_ctx` runs once, when the options and the last document parsed
/// with them are gone, and never for a table the library refused.
#[test]
fn the_context_is_given_back_once() {
    let host = Host::default();
    let freed = || host.freed.load(Ordering::Relaxed);
    let options = zmark_ffi::zmark_options_create();
    assert_eq!(enable(options, &host, |_| ()).0, Status::ZMARK_OK);

    let refused = Host::default();
    let (status, error) = enable(options, &refused, |_| ());
    assert_eq!(status, Status::ZMARK_ERR_INVALID);
    assert_eq!(error, "host extension host is already registered");
    let (status, error) = enable(options, &refused, |table| table.name = span("Bad"));
    assert_eq!(status, Status::ZMARK_ERR_INVALID);
    assert!(error.contains("the name must match"), "{error}");

    let document = parse(options, ":box\n");
    unsafe { zmark_ffi::zmark_options_free(options) };
    assert_eq!(freed(), 0, "the document still renders with it");
    assert!(html(document).starts_with("<box"));
    unsafe { zmark_ffi::zmark_document_free(document) };
    assert_eq!(freed(), 1);
    assert_eq!(refused.freed.load(Ordering::Relaxed), 0);
}

/// The size a table declares must reach the last field of the 1.0
/// table, and may be exactly that.
#[test]
fn a_table_declares_its_size() {
    let host = Host::default();
    let options = zmark_ffi::zmark_options_create();
    let least = std::mem::offset_of!(ZMarkHostVTable, fill_slot) + size_of::<usize>();
    let (status, error) = enable(options, &host, |table| table.struct_size = least - 1);
    assert_eq!(status, Status::ZMARK_ERR_INVALID);
    assert!(
        error.contains("smaller than any zmark_host_vtable"),
        "{error}"
    );
    let (status, error) = enable(options, &host, |table| table.struct_size = least);
    assert_eq!((status, error), (Status::ZMARK_OK, String::new()));

    let least = std::mem::offset_of!(ZMarkHighlighter, free_ctx) + size_of::<usize>();
    let set = |size: usize| {
        let mut table = ZMarkHighlighter::default();
        table.struct_size = size;
        table.ctx = host.ctx();
        table.highlight = Some(highlight);
        with_err(|err, cap| unsafe {
            zmark_ffi::zmark_options_set_highlighter(options, &raw const table, err, cap)
        })
    };
    let (status, error) = set(least - 1);
    assert_eq!(status, Status::ZMARK_ERR_INVALID);
    assert!(
        error.contains("smaller than any zmark_highlighter"),
        "{error}"
    );
    assert_eq!(set(least), (Status::ZMARK_OK, String::new()));
    unsafe { zmark_ffi::zmark_options_free(options) };
}

/// The class a table declares decides how much an update parses again.
#[test]
fn the_incremental_class_reaches_the_updates() {
    let source = "# one\n\npara a\n\n# two\n\npara b\n\n# three\n\npara c\n";
    let edited = source.replace("para b", "para bb");
    for (class, whole) in [
        (ZMARK_INCREMENTAL_FULL_PARSE, true),
        (ZMARK_INCREMENTAL_BLOCK_LOCAL, false),
        (ZMARK_INCREMENTAL_BLOCK_LOCAL_PASS, false),
    ] {
        let host = Host::default();
        let options = zmark_ffi::zmark_options_create();
        let (status, error) = enable(options, &host, |table| table.incremental = class);
        assert_eq!((status, error), (Status::ZMARK_OK, String::new()));
        let document = parse(options, source);
        let (updated, error) = with_err(|err, cap| unsafe {
            zmark_ffi::zmark_update(document, edited.as_ptr().cast(), edited.len(), err, cap)
        });
        assert!(!updated.is_null(), "{error}");
        let mut changes = ZMarkChangeList {
            items: ptr::null(),
            len: 0,
        };
        let (status, error) = with_err(|err, cap| unsafe {
            zmark_ffi::zmark_document_spans(updated, &raw mut changes, err, cap)
        });
        assert_eq!((status, error), (Status::ZMARK_OK, String::new()));
        let spans = unsafe { std::slice::from_raw_parts(changes.items, changes.len) };
        let covered: usize = spans.iter().map(|change| change.end - change.start).sum();
        assert_eq!(covered == edited.len(), whole, "class {class}: {covered}");
        unsafe {
            zmark_ffi::zmark_document_free(updated);
            zmark_ffi::zmark_document_free(document);
            zmark_ffi::zmark_options_free(options);
        }
    }
    let host = Host::default();
    let options = zmark_ffi::zmark_options_create();
    for class in [-1, 3] {
        let (status, error) = enable(options, &host, |table| table.incremental = class);
        assert_eq!(status, Status::ZMARK_ERR_INVALID);
        assert_eq!(
            error,
            format!("host extension incremental class: unknown class {class}")
        );
    }
    unsafe { zmark_ffi::zmark_options_free(options) };
}

unsafe extern "C" fn highlight(
    ctx: *mut c_void,
    code: *const u8,
    code_len: usize,
    language: *const u8,
    language_len: usize,
    out: *mut ZMarkSpan,
) -> i32 {
    let mut answer = unsafe { Host::at(ctx) }.answer.lock().unwrap();
    *answer = format!(
        "<b>{}: {}</b>",
        unsafe { text(language, language_len) },
        unsafe { text(code, code_len) }.trim_end()
    );
    unsafe { out.write(span(&answer)) };
    1
}

#[test]
fn a_highlighter_gets_its_context_and_gives_it_back_once() {
    let host = Host::default();
    let freed = || host.freed.load(Ordering::Relaxed);
    let options = zmark_ffi::zmark_options_create();
    let mut table = ZMarkHighlighter::default();
    table.ctx = host.ctx();
    table.highlight = Some(highlight);
    table.free_ctx = Some(free_host);
    let (status, error) = with_err(|err, cap| unsafe {
        zmark_ffi::zmark_options_set_highlighter(options, &raw const table, err, cap)
    });
    assert_eq!((status, error), (Status::ZMARK_OK, String::new()));
    let document = parse(options, "```x\ncode\n```\n");
    unsafe { zmark_ffi::zmark_options_free(options) };
    assert_eq!(freed(), 0, "the document still renders with it");
    assert_eq!(
        html(document),
        "<pre><code class=\"language-x\"><b>x: code</b></code></pre>\n"
    );
    unsafe { zmark_ffi::zmark_document_free(document) };
    assert_eq!(freed(), 1);
}

/// The render calls take one flag and refuse any other bit.
#[test]
fn render_flags_are_checked() {
    let document = parse(ptr::null(), "a\n");
    let render = |flags: u32| {
        let mut out = empty();
        let (status, error) = with_err(|err, cap| unsafe {
            zmark_ffi::zmark_document_render(
                document,
                zmark_ffi::ZMARK_FORMAT_JSON,
                flags,
                &raw mut out,
                err,
                cap,
            )
        });
        if status == Status::ZMARK_OK {
            Ok(take(out))
        } else {
            Err((status, error))
        }
    };
    let compact = render(0).expect("no flags");
    let pretty = render(zmark_ffi::ZMARK_RENDER_PRETTY).expect("the one flag");
    assert!(!compact.trim_end().contains('\n'), "{compact}");
    assert!(pretty.trim_end().contains('\n'), "{pretty}");
    for flags in [2, 3, 0x8000_0000] {
        assert_eq!(
            render(flags),
            Err((
                Status::ZMARK_ERR_INVALID,
                format!("unknown render flags {flags:#x}")
            ))
        );
    }
    unsafe { zmark_ffi::zmark_document_free(document) };
}

/// A host that wants no message passes no buffer, or an empty one.
#[test]
fn an_error_needs_no_buffer() {
    let options = zmark_ffi::zmark_options_create();
    let mut one = [7_u8; 2];
    for (err, cap) in [
        (ptr::null_mut(), 0),
        (ptr::null_mut(), 16),
        (one.as_mut_ptr().cast::<c_char>(), 0),
    ] {
        let status = unsafe {
            zmark_ffi::zmark_options_enable_builtin(options, c"no".as_ptr(), 2, err, cap)
        };
        assert_eq!(status, Status::ZMARK_ERR_UNKNOWN_EXT);
    }
    assert_eq!(one, [7, 7], "a buffer of no bytes is not written");
    unsafe { zmark_ffi::zmark_options_free(options) };
}

/// The numbers a program checks at run time are the version's own.
#[test]
fn the_version_numbers_are_the_version_strings() {
    let version = unsafe { std::ffi::CStr::from_ptr(zmark_ffi::zmark_version()) }
        .to_str()
        .unwrap();
    let expected = format!(
        "{}.{}.",
        zmark_ffi::zmark_version_major(),
        zmark_ffi::zmark_version_minor()
    );
    assert!(version.starts_with(&expected), "{version} and {expected}");
}
