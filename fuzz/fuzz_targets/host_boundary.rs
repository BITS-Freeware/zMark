//! Fuzz target: the host extension boundary in the C ABI. The target
//! is a C host written in Rust: it mirrors the structs of `zmark.h`,
//! registers a tier-3 extension through `zmark_options_enable_host`,
//! and answers every hook from the fuzz input, so the engine meets
//! every decision a host can hand it: unknown tags, kinds it never
//! declared, column counts and inline ends past the line, attributes
//! of any type, invalid UTF-8, raw HTML, failures and declines.
//!
//! The input splits at its first NUL byte. Before it: two bytes that
//! choose the hooks present, one that chooses the incremental class,
//! a built-in set to register beside the host and a front matter
//! delimiter, then the stream the hooks read their answers from. After it: the document, parsed,
//! rendered in every format, then updated once and rendered again.
//! Nothing may panic, crash or leak past `free_ctx`.

#![no_main]

use std::ffi::c_void;
use std::ptr;

use libfuzzer_sys::fuzz_target;

#[repr(C)]
#[derive(Clone, Copy)]
struct Span {
    data: *const u8,
    len: usize,
}

impl Span {
    const EMPTY: Span = Span {
        data: ptr::null(),
        len: 0,
    };

    fn of(bytes: &[u8]) -> Span {
        Span {
            data: bytes.as_ptr(),
            len: bytes.len(),
        }
    }
}

#[repr(C)]
struct KindDecl {
    kind: Span,
    container: i32,
    inline_text: i32,
    attrs: *const Span,
    attrs_len: usize,
}

#[repr(C)]
struct OptionValue {
    name: Span,
    tag: i32,
    string: Span,
    boolean: i32,
    number: f64,
}

#[repr(C)]
struct Attr {
    name: Span,
    tag: i32,
    number: i64,
    text: Span,
}

#[repr(C)]
struct StartDecision {
    tag: i32,
    kind: Span,
    attrs: *const Attr,
    attrs_len: usize,
    columns: u32,
}

#[repr(C)]
struct ContinueDecision {
    tag: i32,
    columns: u32,
}

#[repr(C)]
struct Rendered {
    tag: i32,
    html: Span,
}

#[repr(C)]
struct Child {
    kind: Span,
    html: Span,
}

#[repr(C)]
struct InlineDecision {
    tag: i32,
    kind: Span,
    end: u32,
    attrs: *const Attr,
    attrs_len: usize,
}

type ChildFetch = unsafe extern "C" fn(ctx: *mut c_void, index: u32, out: *mut Span) -> i32;

#[repr(C)]
struct HostVTable {
    struct_size: usize,
    ctx: *mut c_void,
    free_ctx: Option<unsafe extern "C" fn(ctx: *mut c_void)>,
    name: Span,
    kinds: *const KindDecl,
    kinds_len: usize,
    triggers: *const u8,
    triggers_len: usize,
    options: *const OptionValue,
    options_len: usize,
    incremental: i32,
    init: Option<unsafe extern "C" fn(*mut c_void, *const OptionValue, usize) -> i32>,
    block_start_look: Option<unsafe extern "C" fn(*mut c_void, *const u8, usize, i32, u32) -> i32>,
    block_start: Option<
        unsafe extern "C" fn(
            *mut c_void,
            *const u8,
            usize,
            i32,
            u32,
            *const u8,
            usize,
            *mut StartDecision,
        ) -> i32,
    >,
    block_continue: Option<
        unsafe extern "C" fn(
            *mut c_void,
            *const u8,
            usize,
            i32,
            u32,
            i32,
            *mut ContinueDecision,
        ) -> i32,
    >,
    block_close: Option<unsafe extern "C" fn(*mut c_void, *mut Rendered) -> i32>,
    inline_trigger: Option<
        unsafe extern "C" fn(*mut c_void, *const u8, usize, u32, u64, *mut InlineDecision) -> i32,
    >,
    inline_bracket:
        Option<unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut InlineDecision) -> i32>,
    post_process: Option<unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut Span) -> i32>,
    render: Option<
        unsafe extern "C" fn(
            *mut c_void,
            *const u8,
            usize,
            *const Attr,
            usize,
            *const u8,
            usize,
            *mut Rendered,
        ) -> i32,
    >,
    render_override: Option<
        unsafe extern "C" fn(
            *mut c_void,
            *const u8,
            usize,
            *const Attr,
            usize,
            u32,
            ChildFetch,
            *mut c_void,
            *mut Rendered,
        ) -> i32,
    >,
    front_matter_delimiter: Span,
    render_kinds: *const Span,
    render_kinds_len: usize,
    render_kind: Option<
        unsafe extern "C" fn(
            *mut c_void,
            *const u8,
            usize,
            *const Attr,
            usize,
            *const Child,
            usize,
            usize,
            usize,
            *mut Rendered,
        ) -> i32,
    >,
    begin_render: Option<unsafe extern "C" fn(*mut c_void) -> i32>,
    document_suffix: Option<unsafe extern "C" fn(*mut c_void, *mut Rendered) -> i32>,
    fill_slot: Option<unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut Rendered) -> i32>,
}

// The copies above must keep the layout of `zmark.h`: the engine reads
// a vtable as its own struct, so one that is shorter is read past its
// end (a field added to the header without one here did exactly that).
const _: () = {
    use std::mem::size_of;
    assert!(size_of::<Span>() == size_of::<zmark_ffi::ZMarkSpan>());
    assert!(size_of::<KindDecl>() == size_of::<zmark_ffi::ZMarkKindDecl>());
    assert!(size_of::<OptionValue>() == size_of::<zmark_ffi::ZMarkOptionValue>());
    assert!(size_of::<Attr>() == size_of::<zmark_ffi::ZMarkAttr>());
    assert!(size_of::<StartDecision>() == size_of::<zmark_ffi::ZMarkStartDecision>());
    assert!(size_of::<ContinueDecision>() == size_of::<zmark_ffi::ZMarkContinueDecision>());
    assert!(size_of::<Rendered>() == size_of::<zmark_ffi::ZMarkRendered>());
    assert!(size_of::<Child>() == size_of::<zmark_ffi::ZMarkChild>());
    assert!(size_of::<InlineDecision>() == size_of::<zmark_ffi::ZMarkInlineDecision>());
    assert!(size_of::<HostVTable>() == size_of::<zmark_ffi::ZMarkHostVTable>());
};

/// The kinds the host declares: a container, an inline kind and a leaf.
const KINDS: [&[u8]; 3] = [b"box", b"tag", b"leaf"];

/// The host: the answer stream, and the buffers the current answer's
/// spans point into, which stay alive until the next hook call.
struct Host {
    stream: Vec<u8>,
    at: usize,
    words: Vec<Vec<u8>>,
    attrs: Vec<Attr>,
    calls: usize,
}

impl Host {
    /// The next answer byte; zero once the stream runs out.
    fn byte(&mut self) -> u8 {
        let byte = self.stream.get(self.at).copied().unwrap_or(0);
        self.at += 1;
        byte
    }

    fn u32(&mut self) -> u32 {
        match self.byte() % 4 {
            0 => 0,
            1 => u32::from(self.byte() % 8),
            2 => u32::from(self.byte()),
            _ => u32::from_le_bytes([self.byte(), self.byte(), self.byte(), self.byte()]),
        }
    }

    /// A hook's result: decide (1), decline (0) or fail (-1).
    fn status(&mut self) -> i32 {
        self.calls += 1;
        self.words.clear();
        self.attrs.clear();
        match self.byte() % 8 {
            0 => -1,
            1..=3 => 0,
            _ => 1,
        }
    }

    /// A word kept alive for the current answer: usually a declared
    /// kind, sometimes any bytes at all.
    fn word(&mut self) -> Span {
        let pick = self.byte();
        let word = if pick < 192 {
            KINDS[usize::from(pick) % KINDS.len()].to_vec()
        } else {
            let len = usize::from(self.byte() % 24);
            (0..len).map(|_| self.byte()).collect()
        };
        self.words.push(word);
        Span::of(self.words.last().expect("just pushed"))
    }

    /// HTML for a rendered answer: any bytes, raw tags included.
    fn html(&mut self) -> Span {
        let len = usize::from(self.byte());
        let html: Vec<u8> = (0..len).map(|_| self.byte()).collect();
        self.words.push(html);
        Span::of(self.words.last().expect("just pushed"))
    }

    /// Attributes for the current answer, of every tag a host can send.
    fn attrs(&mut self) -> (*const Attr, usize) {
        let count = usize::from(self.byte() % 4);
        for _ in 0..count {
            let name = self.word();
            let tag = i32::from(self.byte() % 4);
            let number = i64::from_le_bytes([self.byte(), self.byte(), 0, 0, 0, 0, 0, self.byte()]);
            let text = self.word();
            self.attrs.push(Attr {
                name,
                tag,
                number,
                text,
            });
        }
        if self.attrs.is_empty() {
            (ptr::null(), 0)
        } else {
            (self.attrs.as_ptr(), self.attrs.len())
        }
    }
}

/// The host behind a hook's context pointer.
///
/// # Safety
/// `ctx` is the `Host` this target boxed and registered.
unsafe fn host<'h>(ctx: *mut c_void) -> &'h mut Host {
    unsafe { &mut *ctx.cast::<Host>() }
}

unsafe extern "C" fn free_ctx(ctx: *mut c_void) {
    drop(unsafe { Box::from_raw(ctx.cast::<Host>()) });
}

unsafe extern "C" fn init(ctx: *mut c_void, _options: *const OptionValue, _len: usize) -> i32 {
    let host = unsafe { host(ctx) };
    if host.byte() % 16 == 0 { -1 } else { 0 }
}

unsafe extern "C" fn look(
    ctx: *mut c_void,
    _line: *const u8,
    _len: usize,
    _indented: i32,
    _column: u32,
) -> i32 {
    unsafe { host(ctx) }.status()
}

unsafe extern "C" fn start(
    ctx: *mut c_void,
    _line: *const u8,
    _len: usize,
    _indented: i32,
    _column: u32,
    _container: *const u8,
    _container_len: usize,
    out: *mut StartDecision,
) -> i32 {
    let host = unsafe { host(ctx) };
    let status = host.status();
    if status == 1 {
        let tag = i32::from(host.byte() % 6) - 1;
        let kind = host.word();
        let columns = host.u32();
        let (attrs, attrs_len) = host.attrs();
        unsafe {
            out.write(StartDecision {
                tag,
                kind,
                attrs,
                attrs_len,
                columns,
            });
        }
    }
    status
}

unsafe extern "C" fn keep(
    ctx: *mut c_void,
    _line: *const u8,
    _len: usize,
    _indented: i32,
    _column: u32,
    _blank: i32,
    out: *mut ContinueDecision,
) -> i32 {
    let host = unsafe { host(ctx) };
    let status = host.status();
    if status == 1 {
        let tag = i32::from(host.byte() % 3);
        let columns = host.u32();
        unsafe { out.write(ContinueDecision { tag, columns }) };
    }
    status
}

/// Fills a rendered answer: no HTML, HTML, or an unknown tag.
unsafe fn rendered(host: &mut Host, out: *mut Rendered) {
    let tag = i32::from(host.byte() % 3);
    let html = host.html();
    unsafe { out.write(Rendered { tag, html }) };
}

unsafe extern "C" fn close(ctx: *mut c_void, out: *mut Rendered) -> i32 {
    let host = unsafe { host(ctx) };
    let status = host.status();
    if status == 1 {
        unsafe { rendered(host, out) };
    }
    status
}

/// Fills an inline answer: literal, delimiter, node, or an unknown tag.
unsafe fn inline(host: &mut Host, out: *mut InlineDecision) {
    let tag = i32::from(host.byte() % 4);
    let kind = host.word();
    let end = host.u32();
    let (attrs, attrs_len) = host.attrs();
    unsafe {
        out.write(InlineDecision {
            tag,
            kind,
            end,
            attrs,
            attrs_len,
        });
    }
}

unsafe extern "C" fn trigger(
    ctx: *mut c_void,
    _line: *const u8,
    _len: usize,
    _pos: u32,
    _line_id: u64,
    out: *mut InlineDecision,
) -> i32 {
    let host = unsafe { host(ctx) };
    let status = host.status();
    if status == 1 {
        unsafe { inline(host, out) };
    }
    status
}

unsafe extern "C" fn bracket(
    ctx: *mut c_void,
    _content: *const u8,
    _len: usize,
    out: *mut InlineDecision,
) -> i32 {
    let host = unsafe { host(ctx) };
    let status = host.status();
    if status == 1 {
        unsafe { inline(host, out) };
    }
    status
}

unsafe extern "C" fn post(ctx: *mut c_void, _text: *const u8, _len: usize, out: *mut Span) -> i32 {
    let host = unsafe { host(ctx) };
    let status = host.status();
    if status == 1 {
        let text = host.html();
        unsafe { out.write(text) };
    }
    status
}

unsafe extern "C" fn render(
    ctx: *mut c_void,
    _kind: *const u8,
    _kind_len: usize,
    _attrs: *const Attr,
    _attrs_len: usize,
    _children: *const u8,
    _children_len: usize,
    out: *mut Rendered,
) -> i32 {
    let host = unsafe { host(ctx) };
    let status = host.status();
    if status == 1 {
        unsafe { rendered(host, out) };
    }
    status
}

unsafe extern "C" fn render_override(
    ctx: *mut c_void,
    _kind: *const u8,
    _kind_len: usize,
    _attrs: *const Attr,
    _attrs_len: usize,
    n_children: u32,
    fetch: ChildFetch,
    fetch_ctx: *mut c_void,
    out: *mut Rendered,
) -> i32 {
    let host = unsafe { host(ctx) };
    let status = host.status();
    // Pull children by index, some past the last one; a fetched span
    // is readable until the hook returns.
    for _ in 0..host.byte() % 4 {
        let index = host.u32() % (n_children + 2);
        let mut child = Span::EMPTY;
        if unsafe { fetch(fetch_ctx, index, &mut child) } == 1 && !child.data.is_null() {
            let bytes = unsafe { std::slice::from_raw_parts(child.data, child.len) };
            std::hint::black_box(bytes.iter().map(|&b| usize::from(b)).sum::<usize>());
        }
    }
    if status == 1 {
        unsafe { rendered(host, out) };
    }
    status
}

unsafe extern "C" fn render_kind(
    ctx: *mut c_void,
    _kind: *const u8,
    _kind_len: usize,
    _attrs: *const Attr,
    _attrs_len: usize,
    children: *const Child,
    children_len: usize,
    source_start: usize,
    source_end: usize,
    out: *mut Rendered,
) -> i32 {
    assert!(source_start <= source_end, "a node's span ends after it starts");
    let host = unsafe { host(ctx) };
    let status = host.status();
    // Read every child the engine handed over; each span is readable
    // until the hook returns.
    if !children.is_null() {
        for child in unsafe { std::slice::from_raw_parts(children, children_len) } {
            for span in [&child.kind, &child.html] {
                if !span.data.is_null() {
                    let bytes = unsafe { std::slice::from_raw_parts(span.data, span.len) };
                    std::hint::black_box(bytes.iter().map(|&b| usize::from(b)).sum::<usize>());
                }
            }
        }
    }
    if status == 1 {
        unsafe { rendered(host, out) };
    }
    status
}

unsafe extern "C" fn begin_render(ctx: *mut c_void) -> i32 {
    let host = unsafe { host(ctx) };
    host.status().min(0)
}

unsafe extern "C" fn document_suffix(ctx: *mut c_void, out: *mut Rendered) -> i32 {
    let host = unsafe { host(ctx) };
    let status = host.status();
    if status == 1 {
        unsafe { rendered(host, out) };
    }
    status
}

unsafe extern "C" fn fill_slot(
    ctx: *mut c_void,
    key: *const u8,
    key_len: usize,
    out: *mut Rendered,
) -> i32 {
    // The key is readable until the hook returns.
    let key = unsafe { std::slice::from_raw_parts(key, key_len) };
    assert!(zmark_core::extension::is_slot_key(std::str::from_utf8(key).unwrap()));
    let host = unsafe { host(ctx) };
    let status = host.status();
    if status == 1 {
        unsafe { rendered(host, out) };
    }
    status
}

/// Renders `document` in every format and frees the strings.
unsafe fn render_all(document: *mut c_void) {
    let document = document.cast();
    for format in 0..4 {
        let mut out = zmark_ffi::ZMarkString {
            data: ptr::null_mut(),
            len: 0,
        };
        let status = unsafe {
            zmark_ffi::zmark_document_render(document, format, 0, &mut out, ptr::null_mut(), 0)
        };
        if status == zmark_ffi::Status::ZMARK_OK {
            unsafe { zmark_ffi::zmark_string_free(out) };
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let split = data.iter().position(|&b| b == 0).unwrap_or(data.len());
    let head = &data[..split];
    // The C ABI refuses text that is not UTF-8; the document is made
    // valid so every input reaches the hooks.
    let document = String::from_utf8_lossy(data.get(split + 1..).unwrap_or_default()).into_owned();
    let document = document.as_bytes();
    let [present_low, present_high, setup, stream @ ..] = head else {
        return;
    };
    let present = u16::from(*present_low) | u16::from(*present_high) << 8;
    let has = |bit: u16| present >> bit & 1 == 1;

    let host = Box::into_raw(Box::new(Host {
        stream: stream.to_vec(),
        at: 0,
        words: Vec::new(),
        attrs: Vec::new(),
        calls: 0,
    }));
    let attr_names = [Span::of(b"class"), Span::of(b"n")];
    let kinds: Vec<KindDecl> = KINDS
        .iter()
        .enumerate()
        .map(|(index, kind)| KindDecl {
            kind: Span::of(kind),
            container: i32::from(index == 0),
            inline_text: i32::from(index == 1),
            attrs: attr_names.as_ptr(),
            attrs_len: attr_names.len(),
        })
        .collect();
    let triggers = b"@^";
    // Core kinds and the host's own, for the render-kind hook.
    let render_kinds = [
        Span::of(b"paragraph"),
        Span::of(b"heading"),
        Span::of(b"text"),
        Span::of(b"link"),
        Span::of(b"blockquote"),
        Span::of(b"box"),
    ];
    // A delimiter, sometimes one the engine refuses.
    let delimiter: &[u8] = match setup / 12 % 4 {
        0 => b"",
        1 => b"---",
        2 => b"%%%",
        _ => b"\n",
    };
    let option = OptionValue {
        name: Span::of(b"mode"),
        tag: 0,
        string: Span::of(b"plain"),
        boolean: 0,
        number: 0.0,
    };
    let vtable = HostVTable {
        struct_size: std::mem::size_of::<HostVTable>(),
        ctx: host.cast(),
        free_ctx: Some(free_ctx),
        name: Span::of(b"fuzzhost"),
        kinds: kinds.as_ptr(),
        kinds_len: kinds.len(),
        triggers: triggers.as_ptr(),
        triggers_len: triggers.len(),
        options: &option,
        options_len: 1,
        incremental: i32::from(setup % 4),
        init: has(0).then_some(init as _),
        block_start_look: has(1).then_some(look as _),
        block_start: has(2).then_some(start as _),
        block_continue: has(3).then_some(keep as _),
        block_close: has(4).then_some(close as _),
        inline_trigger: has(5).then_some(trigger as _),
        inline_bracket: has(6).then_some(bracket as _),
        post_process: has(7).then_some(post as _),
        render: has(8).then_some(render as _),
        render_override: has(9).then_some(render_override as _),
        front_matter_delimiter: Span::of(delimiter),
        render_kinds: render_kinds.as_ptr(),
        render_kinds_len: if has(10) { render_kinds.len() } else { 0 },
        render_kind: has(10).then_some(render_kind as _),
        begin_render: has(11).then_some(begin_render as _),
        document_suffix: has(12).then_some(document_suffix as _),
        fill_slot: has(13).then_some(fill_slot as _),
    };

    let options = zmark_ffi::zmark_options_create();
    let builtin: &[u8] = match setup / 4 % 3 {
        0 => b"gfm",
        1 => b"all",
        _ => b"",
    };
    unsafe {
        if !builtin.is_empty() {
            zmark_ffi::zmark_options_enable_builtin(
                options,
                builtin.as_ptr().cast(),
                builtin.len(),
                ptr::null_mut(),
                0,
            );
        }
        let status = zmark_ffi::zmark_options_enable_host(
            options,
            ptr::from_ref(&vtable).cast(),
            ptr::null_mut(),
            0,
        );
        if status != zmark_ffi::Status::ZMARK_OK {
            // A refused vtable leaves the context with the host.
            drop(Box::from_raw(host));
            zmark_ffi::zmark_options_free(options);
            return;
        }
        let first = zmark_ffi::zmark_parse(
            options,
            document.as_ptr().cast(),
            document.len(),
            ptr::null_mut(),
            0,
        );
        if !first.is_null() {
            render_all(first.cast());
            // One edit: the document with its last half repeated.
            let mut edited = document.to_vec();
            edited.extend_from_slice(&document[document.len() / 2..]);
            let second = zmark_ffi::zmark_update(
                first,
                edited.as_ptr().cast(),
                edited.len(),
                ptr::null_mut(),
                0,
            );
            if !second.is_null() {
                render_all(second.cast());
                zmark_ffi::zmark_document_free(second);
            }
            zmark_ffi::zmark_document_free(first);
        }
        zmark_ffi::zmark_options_free(options);
    }
});
