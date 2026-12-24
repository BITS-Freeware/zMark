//! Code highlighters a host supplies (decision 0060): the
//! `CodeHighlighter` contract reached from every binding, so a browser
//! page or an app can highlight fenced code with its own highlighter.
//!
//! Two surfaces build one type. The closure surface
//! ([`HostHighlighter::new`]) is what the Rust-speaking bindings use;
//! the C surface ([`HostHighlighter::from_c`]) adapts a
//! [`ZMarkHighlighter`] for Swift and C hosts. A hook that fails
//! declines that block — it renders as plain code — and latches its
//! first error, which the document's problems report.

use std::ffi::c_void;
use std::sync::{Arc, Mutex};

use zmark_core::extension::CodeHighlighter;

use crate::host::ZMarkSpan;

/// The C highlight callback: highlights `code` as `language`. Writes the
/// inner HTML of the block's `<code>` element into `out` and returns
/// `1`, returns `0` to decline (the block renders as plain code), or
/// returns negative on failure (the block renders as plain code and the
/// document's problems report it). The span the hook writes is read
/// before the call returns, so it may point into a buffer the host
/// reuses.
pub type ZMarkHighlight = Option<
    unsafe extern "C" fn(
        ctx: *mut c_void,
        code: *const u8,
        code_len: usize,
        language: *const u8,
        language_len: usize,
        out: *mut ZMarkSpan,
    ) -> i32,
>;

/// A code highlighter the host supplies through the C ABI.
///
/// `highlight` is required. `free_ctx`, when set, runs once with `ctx`
/// when the engine drops its last reference to the highlighter: when
/// the options and every document parsed with them are freed, or when
/// another highlighter replaces it on those options.
///
/// A later minor release may append callbacks; `struct_size` tells the
/// engine which ones the host's header had (decision 0069). Zero every
/// field before filling it in, as `= {0}` or `memset` does in C.
#[repr(C)]
#[non_exhaustive]
pub struct ZMarkHighlighter {
    /// `sizeof(zmark_highlighter)` as the host's header declares it.
    /// The engine reads the fields that size covers and treats the
    /// rest as zero.
    pub struct_size: usize,
    /// The host's context pointer, passed to every call.
    pub ctx: *mut c_void,
    /// The highlight callback: highlights `code` as `language`. Writes
    /// the inner HTML of the block's `<code>` element into `out` and
    /// returns `1`, returns `0` to decline (the block renders as plain
    /// code), or returns negative on failure (the block renders as
    /// plain code and the document's problems report it). The span is
    /// read before the call returns.
    pub highlight: ZMarkHighlight,
    /// Releases `ctx`; may be null.
    pub free_ctx: crate::host::ZMarkFreeCtx,
}

impl Default for ZMarkHighlighter {
    /// A highlighter with `struct_size` set and everything else zero.
    fn default() -> Self {
        crate::sized::zeroed_sized()
    }
}

// SAFETY: `#[repr(C)]`, `struct_size` first, and every field a raw
// pointer or an optional function pointer, all valid when zero.
unsafe impl crate::sized::SizedStruct for ZMarkHighlighter {
    const C_NAME: &'static str = "zmark_highlighter";
    // The 1.0 struct ends with `free_ctx`.
    const MIN_SIZE: usize = std::mem::offset_of!(ZMarkHighlighter, free_ctx)
        + std::mem::size_of::<crate::host::ZMarkFreeCtx>();
}

/// The closure a binding supplies: `Ok(Some(html))` highlights,
/// `Ok(None)` declines, `Err(message)` fails the block.
pub type HighlightHook = Box<dyn Fn(&str, &str) -> Result<Option<String>, String> + Send + Sync>;

/// The host's context pointer, wrapped so the closure the C surface
/// builds is `Send` and `Sync`: the host contract for
/// `zmark_highlighter` is that the callback may be called from the
/// thread that renders, which is the host's own.
#[derive(Clone, Copy)]
struct HostCtx(*mut c_void);

// SAFETY: the pointer is only passed back to the host's own callbacks,
// under the contract the C header states.
unsafe impl Send for HostCtx {}
// SAFETY: as above.
unsafe impl Sync for HostCtx {}

impl HostCtx {
    /// Read through the wrapper so a closure captures the `HostCtx`
    /// value, whose `Send`/`Sync` impls carry the contract.
    fn ptr(self) -> *mut c_void {
        self.0
    }
}

/// A highlighter a host language supplies.
pub struct HostHighlighter {
    /// The callback, which the copies made for host calls share.
    shared: Arc<Shared>,
    /// The first failure since the last [`CodeHighlighter::take_error`].
    error: Mutex<Option<String>>,
}

/// What a highlighter and the copies made for host calls share.
struct Shared {
    hook: HighlightHook,
    /// The C surface's `free_ctx` and context, run on drop.
    cleanup: Option<(unsafe extern "C" fn(*mut c_void), HostCtx)>,
}

impl HostHighlighter {
    /// A highlighter over a closure.
    #[must_use]
    pub fn new(hook: HighlightHook) -> Self {
        Self::over(Arc::new(Shared {
            hook,
            cleanup: None,
        }))
    }

    fn over(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            error: Mutex::new(None),
        }
    }

    /// A highlighter over the C surface.
    ///
    /// # Errors
    /// A message when `highlight` is null; `free_ctx` has not run then,
    /// so the host still owns `ctx`.
    ///
    /// # Safety
    /// `highlight` and `free_ctx` must stay valid for the highlighter's
    /// lifetime, and `ctx` must stay valid until `free_ctx` runs (or for
    /// the highlighter's lifetime when `free_ctx` is null).
    pub unsafe fn from_c(highlighter: &ZMarkHighlighter) -> Result<Self, String> {
        let Some(hook) = highlighter.highlight else {
            return Err("the highlighter's highlight callback is null".to_string());
        };
        let ctx = HostCtx(highlighter.ctx);
        let call = move |code: &str, language: &str| -> Result<Option<String>, String> {
            let mut slot = std::mem::MaybeUninit::<ZMarkSpan>::zeroed();
            // SAFETY: the host contract; a return of 1 means the hook
            // wrote the span (unused fields stay zeroed).
            let status = unsafe {
                hook(
                    ctx.ptr(),
                    code.as_ptr(),
                    code.len(),
                    language.as_ptr(),
                    language.len(),
                    slot.as_mut_ptr(),
                )
            };
            if status < 0 {
                return Err(format!(
                    "the highlight callback failed with status {status}"
                ));
            }
            if status == 0 {
                return Ok(None);
            }
            // SAFETY: `slot` was zero-initialized and the hook returned 1,
            // so every field is initialized.
            let span = unsafe { slot.assume_init() };
            if span.len == 0 {
                return Ok(Some(String::new()));
            }
            if span.data.is_null() {
                return Err("a highlighted span with a length must carry a pointer".to_string());
            }
            if span.len > isize::MAX as usize {
                return Err(
                    "a highlighted span length exceeds the maximum addressable size".to_string(),
                );
            }
            // SAFETY: the contract — `len` bytes are valid reads and fit in `isize::MAX`.
            let bytes = unsafe { std::slice::from_raw_parts(span.data, span.len) };
            std::str::from_utf8(bytes)
                .map(|html| Some(html.to_owned()))
                .map_err(|_| "the highlighted HTML is not valid UTF-8".to_string())
        };
        Ok(Self::over(Arc::new(Shared {
            hook: Box::new(call),
            cleanup: highlighter.free_ctx.map(|free_ctx| (free_ctx, ctx)),
        })))
    }
}

impl CodeHighlighter for HostHighlighter {
    fn highlight(&self, code: &str, language: &str) -> Option<String> {
        match (self.shared.hook)(code, language) {
            Ok(highlighted) => highlighted,
            Err(message) => {
                // First error wins, as with extension hooks; a poisoned
                // lock still holds a consistent `Option`.
                let mut slot = self
                    .error
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                slot.get_or_insert(message);
                None
            }
        }
    }

    fn instance(&self) -> Option<Arc<dyn CodeHighlighter>> {
        Some(Arc::new(Self::over(Arc::clone(&self.shared))))
    }

    fn take_error(&self) -> Option<String> {
        self.error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        if let Some((free_ctx, ctx)) = self.cleanup.take() {
            // SAFETY: the host contract — `free_ctx` runs once, with
            // the context it was registered with.
            unsafe { free_ctx(ctx.ptr()) };
        }
    }
}
