//! Standalone `wasm32+simd128` end-of-linear-memory page-boundary cliff
//! harness for `zmark-simd`.
//!
//! Exercises both read-side and write-side linear-memory cliffs against the
//! exact upper `WebAssembly.Memory` page boundary (`memory_size(0) * 65536`):
//! - Read-side: places test slices of every length `0..=257` at every alignment
//!   `0..16` (`4,128` pairs) right against `mem_end`, with exact-cliff placement
//!   (`start = mem_end - len`), 128-byte pre-poison guards below `start`, and
//!   poison trigger bytes in any alignment padding (`0..15` bytes).
//! - Write-side: issues destination `String` buffers at `mem_end - cap` through
//!   a sound `#[global_allocator]` (`CliffAlloc`) wrapping `std::alloc::System`,
//!   with 128-byte pre-poison guards below `mem_end - cap`, covering 0-byte-slack
//!   tail/multi-block writes and mid-loop/pre-tail UTF-8-safe reallocations.
//! - Mask-output truncation and sentinel preservation across all 64-byte
//!   classifiers, plus full `from` sweeps and targeted 64-byte-multiple
//!   `escape_html_into` branch checks.

#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]

#[cfg(not(all(
    target_arch = "wasm32",
    target_feature = "simd128",
    target_endian = "little"
)))]
compile_error!(
    "zmark-wasm-simd-cliff must be compiled for wasm32-unknown-unknown with -C target-feature=+simd128"
);

use core::arch::wasm32::{memory_grow, memory_size};
use core::sync::atomic::{AtomicUsize, Ordering};
use std::alloc::{GlobalAlloc, Layout, System};

use zmark_simd::{
    ByteSet, TileBuf, TileMaskMode, TileMasksMut, classify_line_and_stop, classify_tile_64,
    escape_html_into, find_gfm_autolink_bigram, find_html_special, find_line_end,
    find_table_cell_end, find_table_pipe, html_special_masks, table_pipe_masks,
};

const PAGE_BYTES: usize = 65_536;
const MAX_LEN: usize = 257;
const ALIGNMENTS: usize = 16;
const PRE_POISON: usize = 128;
const DST_REGION_OFFSET: usize = 32_768;
const MAX_DST_CLIFF_CAP: usize = PAGE_BYTES - DST_REGION_OFFSET - PRE_POISON;
const DST_PRE_POISON_BYTE: u8 = 0x5A;

const SENTINEL_L: u64 = 0xA5A5_5A5A_1111_2222;
const SENTINEL_S: u64 = 0x5A5A_A5A5_3333_4444;
const SENTINEL_H: u64 = 0xDEAD_BEEF_CAFE_BABE;
const SENTINEL_G: u64 = 0xFEED_FACE_1234_5678;

static CLIFF_PAGES: AtomicUsize = AtomicUsize::new(0);
static CLIFF_ARMED_CAP: AtomicUsize = AtomicUsize::new(0);
static CLIFF_ACTIVE_PTR: AtomicUsize = AtomicUsize::new(0);
static CLIFF_ACTIVE_CAP: AtomicUsize = AtomicUsize::new(0);
static CLIFF_REALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);

static LAST_PAIRS: AtomicUsize = AtomicUsize::new(0);
static LAST_EXACT_CLIFF: AtomicUsize = AtomicUsize::new(0);
static LAST_CHECKS: AtomicUsize = AtomicUsize::new(0);

struct CliffAlloc;

#[global_allocator]
static GLOBAL_ALLOC: CliffAlloc = CliffAlloc;

// SAFETY: `CliffAlloc` delegates ordinary allocations to `std::alloc::System`
// and, only when explicitly armed for a single `align == 1` buffer, issues a
// disjoint region `[mem_end - cap .. mem_end)` inside the dedicated top cliff
// page that is never handed to `System`, never aliased while active, and
// properly migrated to `System` on `realloc` or released on `dealloc`.
unsafe impl GlobalAlloc for CliffAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let armed = CLIFF_ARMED_CAP.load(Ordering::Acquire);
        if armed != 0
            && layout.align() == 1
            && layout.size() == armed
            && CLIFF_ACTIVE_PTR.load(Ordering::Acquire) == 0
        {
            let pages = CLIFF_PAGES.load(Ordering::Acquire);
            if pages > 0 && memory_size(0) == pages {
                let mem_end = pages * PAGE_BYTES;
                let dst_region_min = (mem_end - PAGE_BYTES) + DST_REGION_OFFSET + PRE_POISON;
                if armed <= mem_end {
                    let ptr = mem_end - armed;
                    if ptr >= dst_region_min {
                        CLIFF_ARMED_CAP.store(0, Ordering::Release);
                        CLIFF_ACTIVE_PTR.store(ptr, Ordering::Release);
                        CLIFF_ACTIVE_CAP.store(armed, Ordering::Release);
                        return ptr as *mut u8;
                    }
                }
            }
        }
        // SAFETY: forwarding non-cliff allocation to `System` with caller's layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let active = CLIFF_ACTIVE_PTR.load(Ordering::Acquire);
        if active != 0 && ptr as usize == active {
            CLIFF_ACTIVE_PTR.store(0, Ordering::Release);
            CLIFF_ACTIVE_CAP.store(0, Ordering::Release);
            return;
        }
        // SAFETY: `ptr` is not the active cliff allocation, so it originated from `System`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let active = CLIFF_ACTIVE_PTR.load(Ordering::Acquire);
        if active != 0 && ptr as usize == active {
            let Ok(new_layout) = Layout::from_size_align(new_size, layout.align()) else {
                return core::ptr::null_mut();
            };
            // SAFETY: `GlobalAlloc::realloc` requires `new_size > 0` and valid alignment.
            let new_ptr = unsafe { System.alloc(new_layout) };
            if new_ptr.is_null() {
                // Leave the cliff allocation active as `GlobalAlloc::realloc` requires on failure.
                return core::ptr::null_mut();
            }
            let copy_len = layout.size().min(new_size);
            // SAFETY: `ptr` is valid for `layout.size()` bytes on the dedicated cliff page
            // and `new_ptr` is a freshly allocated, non-overlapping `System` buffer of `new_size`.
            unsafe {
                core::ptr::copy_nonoverlapping(ptr, new_ptr, copy_len);
            }
            CLIFF_ACTIVE_PTR.store(0, Ordering::Release);
            CLIFF_ACTIVE_CAP.store(0, Ordering::Release);
            CLIFF_REALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            return new_ptr;
        }
        // SAFETY: `ptr` is not the active cliff allocation, so it originated from `System`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[inline]
fn assert_cliff_intact(pages: usize) {
    assert!(pages > 0, "init_cliff() must be called first");
    assert_eq!(
        memory_size(0),
        pages,
        "WebAssembly.Memory grew during cliff test; cliff page is no longer at top"
    );
}

/// Initializes a dedicated 64 KiB page at the exact upper boundary of linear
/// memory, after pre-warming the heap allocator so subsequent `String`
/// growth inside `escape_html_into` never calls `memory.grow`.
#[unsafe(no_mangle)]
pub extern "C" fn init_cliff() -> u32 {
    const {
        assert!(
            zmark_simd::VECTORS,
            "zmark_simd::VECTORS must be true under wasm32+simd128"
        );
    }
    let existing = CLIFF_PAGES.load(Ordering::Relaxed);
    if existing != 0 {
        assert_cliff_intact(existing);
        return existing as u32;
    }

    // Warm dlmalloc with reusable free chunks across repeated sizes so
    // reallocations from the write cliff and scratch buffers never call
    // `memory.grow`.
    let mut warm_vecs: Vec<Vec<u8>> = Vec::with_capacity(64);
    for _ in 0..4 {
        for size in [
            64usize, 128, 256, 400, 512, 1024, 2048, 4096, 8192, 16_384, 32_768, 65_536,
        ] {
            let mut v = Vec::with_capacity(size);
            v.resize(size, 0xA5);
            warm_vecs.push(v);
        }
    }
    let mut big = Vec::with_capacity(131_072);
    big.resize(131_072, 0x5A);
    warm_vecs.push(big);
    drop(warm_vecs);

    let prev = memory_grow(0, 1);
    assert_ne!(prev, usize::MAX, "memory.grow failed for cliff page");
    let pages = prev + 1;
    assert_eq!(memory_size(0), pages);
    CLIFF_PAGES.store(pages, Ordering::Release);
    pages as u32
}

/// Backwards-compatible accessor returning the armed cliff page count
/// (`pages * 65536` is the exact upper linear-memory boundary used by the
/// isolated Wasm-level out-of-bounds read/write probe module in `run.mjs`).
#[unsafe(no_mangle)]
pub extern "C" fn cliff_pages() -> u32 {
    CLIFF_PAGES.load(Ordering::Relaxed) as u32
}

#[unsafe(no_mangle)]
pub extern "C" fn last_pairs() -> u32 {
    LAST_PAIRS.load(Ordering::Relaxed) as u32
}

#[unsafe(no_mangle)]
pub extern "C" fn last_exact_cliff() -> u32 {
    LAST_EXACT_CLIFF.load(Ordering::Relaxed) as u32
}

#[unsafe(no_mangle)]
pub extern "C" fn last_checks() -> u32 {
    LAST_CHECKS.load(Ordering::Relaxed) as u32
}

#[unsafe(no_mangle)]
pub extern "C" fn last_cliff_reallocs() -> u32 {
    CLIFF_REALLOC_COUNT.load(Ordering::Relaxed) as u32
}

/// Copies `data` into the dedicated top page so that `start % 16 == align`
/// and `start + data.len() + pad == mem_end` with `0 <= pad < 16`.
/// Writes `PRE_POISON` (128) bytes of `poison` immediately below `start` and
/// fills any trailing `pad` bytes up to `mem_end` with `poison`.
fn place_at_cliff<'a>(pages: usize, data: &[u8], align: usize, poison: u8) -> (&'a [u8], usize) {
    assert_cliff_intact(pages);
    assert_eq!(
        CLIFF_ARMED_CAP.load(Ordering::Relaxed),
        0,
        "read-cliff placement cannot overlap armed write-cliff"
    );
    assert_eq!(
        CLIFF_ACTIVE_PTR.load(Ordering::Relaxed),
        0,
        "read-cliff placement cannot overlap active write-cliff"
    );
    let mem_end = pages * PAGE_BYTES;
    let page_start = mem_end - PAGE_BYTES;
    let len = data.len();
    assert!(len + ALIGNMENTS + PRE_POISON <= PAGE_BYTES);
    let pad = ((mem_end - len).wrapping_sub(align)) & 15;
    let start = mem_end - len - pad;
    assert_eq!(start & 15, align & 15);
    assert_eq!(start + len + pad, mem_end);
    assert!(start >= page_start + PRE_POISON);

    let pre_start = start - PRE_POISON;
    // SAFETY: `[page_start..mem_end]` is our dedicated top linear-memory page,
    // disjoint from Rust's stack, static data, and dlmalloc heap while no
    // write-cliff allocation is active.
    unsafe {
        core::ptr::write_bytes(pre_start as *mut u8, poison, PRE_POISON);
        if len > 0 {
            core::ptr::copy_nonoverlapping(data.as_ptr(), start as *mut u8, len);
        }
        if pad > 0 {
            core::ptr::write_bytes((start + len) as *mut u8, poison, pad);
        }
        (core::slice::from_raw_parts(start as *const u8, len), pad)
    }
}

/// Allocates a `String` whose backing buffer is genuinely issued by
/// `CliffAlloc` at `mem_end - cap`, with `PRE_POISON` (128) sentinel bytes
/// immediately below `mem_end - cap`, and appends `prefix`.
fn new_cliff_string(pages: usize, cap: usize, prefix: &str) -> String {
    assert_cliff_intact(pages);
    assert_eq!(CLIFF_ARMED_CAP.load(Ordering::Relaxed), 0);
    assert_eq!(CLIFF_ACTIVE_PTR.load(Ordering::Relaxed), 0);
    assert!(
        prefix.len() <= cap,
        "prefix len {} exceeds cliff cap {cap}",
        prefix.len()
    );
    if cap == 0 {
        assert!(prefix.is_empty());
        return String::new();
    }
    assert!(
        cap <= MAX_DST_CLIFF_CAP,
        "cliff destination cap {cap} exceeds limit {MAX_DST_CLIFF_CAP}"
    );
    let mem_end = pages * PAGE_BYTES;
    let dst_start = mem_end - cap;
    let pre_start = dst_start - PRE_POISON;
    assert!(pre_start >= (mem_end - PAGE_BYTES) + DST_REGION_OFFSET);
    // SAFETY: `[pre_start..dst_start]` is inside the dedicated top cliff page's
    // destination guard zone, disjoint from all live Rust allocations.
    unsafe {
        core::ptr::write_bytes(pre_start as *mut u8, DST_PRE_POISON_BYTE, PRE_POISON);
    }

    CLIFF_ARMED_CAP.store(cap, Ordering::Release);
    let mut s = String::with_capacity(cap);
    assert_eq!(
        CLIFF_ARMED_CAP.load(Ordering::Acquire),
        0,
        "CliffAlloc did not issue the armed destination buffer (cap={cap})"
    );
    assert_eq!(s.as_ptr() as usize, dst_start);
    assert_eq!(s.capacity(), cap);
    assert_eq!(CLIFF_ACTIVE_PTR.load(Ordering::Acquire), dst_start);
    assert_eq!(CLIFF_ACTIVE_CAP.load(Ordering::Acquire), cap);
    if !prefix.is_empty() {
        s.push_str(prefix);
        assert_eq!(s.as_ptr() as usize, dst_start);
        assert_eq!(s.capacity(), cap);
    }
    s
}

fn assert_dst_pre_poison_intact(pages: usize, cap: usize, label: &str) {
    if cap == 0 {
        return;
    }
    let mem_end = pages * PAGE_BYTES;
    let pre_start = mem_end - cap - PRE_POISON;
    // SAFETY: `[pre_start..pre_start + PRE_POISON]` lies in the dedicated top
    // cliff page's guard zone directly below the destination buffer.
    let guard = unsafe { core::slice::from_raw_parts(pre_start as *const u8, PRE_POISON) };
    assert!(
        guard.iter().all(|&b| b == DST_PRE_POISON_BYTE),
        "destination pre-poison corrupted below mem_end - {cap} ({label})"
    );
}

fn run_write_cliff_non_growing(
    pages: usize,
    src: &str,
    prefix: &str,
    cap: usize,
    exp_html: &mut String,
    label: &str,
) {
    let mem_end = pages * PAGE_BYTES;
    exp_html.clear();
    exp_html.push_str(prefix);
    naive_escape_html(src, exp_html);

    let reallocs_before = CLIFF_REALLOC_COUNT.load(Ordering::Relaxed);
    let mut dst = new_cliff_string(pages, cap, prefix);
    escape_html_into(src, &mut dst);

    assert_eq!(
        CLIFF_REALLOC_COUNT.load(Ordering::Relaxed),
        reallocs_before,
        "unexpected reallocation in non-growing write-cliff case ({label}, cap={cap})"
    );
    if cap > 0 {
        assert_eq!(
            dst.as_ptr() as usize,
            mem_end - cap,
            "dst moved off cliff in non-growing case ({label}, cap={cap})"
        );
        assert_eq!(dst.capacity(), cap, "dst capacity changed ({label})");
        assert_eq!(CLIFF_ACTIVE_PTR.load(Ordering::Acquire), mem_end - cap);
    } else {
        assert_eq!(dst.capacity(), 0);
    }
    assert_dst_pre_poison_intact(pages, cap, label);
    assert_eq!(dst.as_str(), exp_html.as_str(), "output mismatch ({label})");
    drop(dst);
    assert_eq!(CLIFF_ACTIVE_PTR.load(Ordering::Acquire), 0);
    assert_cliff_intact(pages);
}

fn run_write_cliff_growing(
    pages: usize,
    src: &str,
    prefix: &str,
    cap: usize,
    exp_html: &mut String,
    label: &str,
) {
    assert!(
        cap > 0,
        "growing-from-cliff test requires cap > 0 ({label})"
    );
    let mem_end = pages * PAGE_BYTES;
    exp_html.clear();
    exp_html.push_str(prefix);
    naive_escape_html(src, exp_html);

    let reallocs_before = CLIFF_REALLOC_COUNT.load(Ordering::Relaxed);
    let mut dst = new_cliff_string(pages, cap, prefix);
    escape_html_into(src, &mut dst);

    assert_eq!(
        CLIFF_REALLOC_COUNT.load(Ordering::Relaxed),
        reallocs_before + 1,
        "expected reallocation off write cliff ({label}, cap={cap})"
    );
    assert_eq!(CLIFF_ACTIVE_PTR.load(Ordering::Acquire), 0);
    assert_ne!(
        dst.as_ptr() as usize,
        mem_end - cap,
        "dst unexpectedly remained at cliff pointer after realloc ({label})"
    );
    assert_dst_pre_poison_intact(pages, cap, label);
    assert_eq!(dst.as_str(), exp_html.as_str(), "output mismatch ({label})");
    drop(dst);
    assert_eq!(CLIFF_ACTIVE_PTR.load(Ordering::Acquire), 0);
    assert_cliff_intact(pages);
}

fn byte_table(bytes: &[u8]) -> [bool; 256] {
    let mut table = [false; 256];
    for &b in bytes {
        table[usize::from(b)] = true;
    }
    table
}

fn naive_find(bytes: &[u8], from: usize, hit: impl Fn(u8) -> bool) -> usize {
    if from >= bytes.len() {
        return bytes.len();
    }
    for (i, &b) in bytes[from..].iter().enumerate() {
        if hit(b) {
            return from + i;
        }
    }
    bytes.len()
}

fn naive_gfm_bigram(bytes: &[u8], from: usize) -> usize {
    if from >= bytes.len() || bytes.len() - from < 2 {
        return bytes.len();
    }
    for i in from..bytes.len() - 1 {
        if (bytes[i] == b'w' && bytes[i + 1] == b'w') || (bytes[i] == b':' && bytes[i + 1] == b'/')
        {
            return i;
        }
    }
    bytes.len()
}

fn naive_table_pipe(bytes: &[u8], from: usize) -> usize {
    if from >= bytes.len() {
        return bytes.len();
    }
    let mut prev_bs = false;
    for (off, &b) in bytes[from..].iter().enumerate() {
        if b == b'|' {
            if !prev_bs {
                return from + off;
            }
            prev_bs = false;
        } else {
            prev_bs = b == b'\\';
        }
    }
    bytes.len()
}

fn naive_table_cell_end(bytes: &[u8], from: usize) -> (usize, bool) {
    if from >= bytes.len() {
        return (bytes.len(), false);
    }
    let mut prev_bs = false;
    let mut saw_escaped = false;
    for (off, &b) in bytes[from..].iter().enumerate() {
        if b == b'|' {
            if prev_bs {
                saw_escaped = true;
            } else {
                return (from + off, saw_escaped);
            }
            prev_bs = false;
        } else if b == b'\n' {
            return (from + off, saw_escaped);
        } else {
            prev_bs = b == b'\\';
        }
    }
    (bytes.len(), saw_escaped)
}

fn naive_classify_four(
    bytes: &[u8],
    out_line: &mut [u64],
    out_stop: &mut [u64],
    out_html: &mut [u64],
    out_gfm: &mut [u64],
    gfm: bool,
) -> usize {
    let blocks = bytes
        .len()
        .div_ceil(64)
        .min(out_line.len())
        .min(out_stop.len())
        .min(out_html.len())
        .min(out_gfm.len());
    for b in 0..blocks {
        let base = b * 64;
        let end = (base + 64).min(bytes.len());
        let mut l = 0u64;
        let mut s = 0u64;
        let mut h = 0u64;
        let mut g = 0u64;
        for (k, &byte) in bytes[base..end].iter().enumerate() {
            let bit = 1u64 << k;
            if matches!(byte, b'\n' | b'\r' | 0) {
                l |= bit;
            }
            if matches!(
                byte,
                b'\n' | b'\r' | b'!' | b'&' | b'*' | b'<' | b'[' | b'\\' | b']' | b'_' | b'`'
            ) {
                s |= bit;
            }
            if matches!(byte, b'&' | b'<' | b'>' | b'"') {
                h |= bit;
            }
            if gfm {
                let is_gfm = matches!(byte, b'@' | b'~')
                    || (base + k + 1 < bytes.len()
                        && ((byte == b'w' && bytes[base + k + 1] == b'w')
                            || (byte == b':' && bytes[base + k + 1] == b'/')));
                if is_gfm {
                    g |= bit;
                }
            }
        }
        out_line[b] = l;
        out_stop[b] = s;
        out_html[b] = h;
        out_gfm[b] = g;
    }
    blocks
}

fn naive_html_masks(bytes: &[u8], out: &mut [u64]) -> usize {
    let blocks = bytes.len().div_ceil(64).min(out.len());
    for (b, slot) in out.iter_mut().take(blocks).enumerate() {
        let base = b * 64;
        let end = (base + 64).min(bytes.len());
        let mut m = 0u64;
        for (k, &byte) in bytes[base..end].iter().enumerate() {
            if matches!(byte, b'&' | b'<' | b'>' | b'"') {
                m |= 1u64 << k;
            }
        }
        *slot = m;
    }
    blocks
}

fn naive_table_pipe_masks(bytes: &[u8], out: &mut [u64], has_escaped: &mut bool) -> usize {
    let blocks = bytes.len().div_ceil(64).min(out.len());
    let mut prev_bs = false;
    let mut saw_escaped = false;
    for (b, slot) in out.iter_mut().take(blocks).enumerate() {
        let base = b * 64;
        let end = (base + 64).min(bytes.len());
        let mut m = 0u64;
        for (k, &byte) in bytes[base..end].iter().enumerate() {
            if byte == b'|' {
                if prev_bs {
                    saw_escaped = true;
                } else {
                    m |= 1u64 << k;
                }
                prev_bs = false;
            } else {
                prev_bs = byte == b'\\';
            }
        }
        *slot = m;
    }
    *has_escaped = saw_escaped;
    blocks
}

fn naive_escape_html(src: &str, out: &mut String) {
    for &b in src.as_bytes() {
        match b {
            b'&' => out.push_str("&amp;"),
            b'<' => out.push_str("&lt;"),
            b'>' => out.push_str("&gt;"),
            b'"' => out.push_str("&quot;"),
            _ => {
                // SAFETY: `src` is valid UTF-8 and we only replace ASCII bytes.
                unsafe { out.as_mut_vec().push(b) };
            }
        }
    }
}

fn exact_tail_need(src: &str) -> usize {
    let specials = src
        .bytes()
        .filter(|b| matches!(b, b'&' | b'<' | b'>' | b'"'))
        .count();
    src.len() + specials * 5
}

struct XorShift64(u64);

impl XorShift64 {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

fn fill_rich_bytes(buf: &mut [u8], seed: u64) {
    const ALPHABET: &[u8] =
        b"abcde\n\r\0!&*<>[\\]_`\"|@~w:/w:|\x7f\x80\xc3\xa9\xe2\x9c\x93\xf0\x9f\x98\x80";
    let mut rng = XorShift64(seed ^ 0x9E37_79B9_7F4A_7C15);
    for slot in buf.iter_mut() {
        let v = rng.next_u64() as usize;
        *slot = ALPHABET[v % ALPHABET.len()];
    }
}

fn fill_pipe_bs_nl_bytes(buf: &mut [u8], seed: u64) {
    const ALPHABET: &[u8] = b"||\\\\\\\n\r\0abw:/<&>\"\\|";
    let mut rng = XorShift64(seed ^ 0x517C_C1B7_2722_0A95);
    for slot in buf.iter_mut() {
        let v = rng.next_u64() as usize;
        *slot = ALPHABET[v % ALPHABET.len()];
    }
}

fn build_utf8_exact_len(len: usize, seed: u64, out: &mut Vec<u8>) {
    out.clear();
    let mut rng = XorShift64(seed ^ 0xD1B5_4A32_D192_ED03);
    const TOKENS: &[&str] = &[
        "a", "b", "&", "<", ">", "\"", " ", "\n", "é", "Ω", "中", "✓", "😀", "🚀",
    ];
    while out.len() < len {
        let rem = len - out.len();
        let tok = TOKENS[(rng.next_u64() as usize) % TOKENS.len()];
        if tok.len() <= rem {
            out.extend_from_slice(tok.as_bytes());
        } else {
            let fallback = match rem {
                1 => match (rng.next_u64() as usize) % 5 {
                    0 => "&",
                    1 => "<",
                    2 => ">",
                    3 => "\"",
                    _ => "x",
                },
                2 => "é",
                3 => "中",
                _ => "😀",
            };
            out.extend_from_slice(fallback.as_bytes());
        }
    }
    assert_eq!(out.len(), len);
    assert!(core::str::from_utf8(out).is_ok());
}

/// Builds a valid UTF-8 string of exact byte length `len` mixing `&`, `<`, `>`,
/// `"`, ASCII, and multi-byte UTF-8, guaranteeing `actual_len < tail_need` for
/// every `len >= 1` by placing `<` or `&` when `len >= 1`.
fn build_mixed_utf8_with_short_entity(len: usize, seed: u64, out: &mut Vec<u8>) {
    out.clear();
    if len == 0 {
        return;
    }
    out.push(if seed & 1 == 0 { b'<' } else { b'&' });
    if len > 1 {
        let mut tail = Vec::with_capacity(len - 1);
        build_utf8_exact_len(len - 1, seed ^ 0xA24B_AED4_963E_E407, &mut tail);
        out.extend_from_slice(&tail);
    }
    assert_eq!(out.len(), len);
    assert!(core::str::from_utf8(out).is_ok());
}

struct MaskScratch {
    out_l: [u64; 8],
    out_s: [u64; 8],
    out_h: [u64; 8],
    out_g: [u64; 8],
    exp_l: [u64; 8],
    exp_s: [u64; 8],
    exp_h: [u64; 8],
    exp_g: [u64; 8],
    tile_buf: TileBuf,
}

impl MaskScratch {
    fn new() -> Self {
        Self {
            out_l: [0; 8],
            out_s: [0; 8],
            out_h: [0; 8],
            out_g: [0; 8],
            exp_l: [0; 8],
            exp_s: [0; 8],
            exp_h: [0; 8],
            exp_g: [0; 8],
            tile_buf: TileBuf::default(),
        }
    }

    fn fill_sentinels(&mut self) {
        self.out_l.fill(SENTINEL_L);
        self.out_s.fill(SENTINEL_S);
        self.out_h.fill(SENTINEL_H);
        self.out_g.fill(SENTINEL_G);
    }
}

fn assert_sentinels_from(arr: &[u64; 8], start: usize, sentinel: u64, label: &str) {
    for (idx, &val) in arr.iter().enumerate().skip(start) {
        assert_eq!(
            val, sentinel,
            "sentinel clobbered at slot {idx} (start={start}, {label})"
        );
    }
}

fn check_all_byte_fns(
    slice: &[u8],
    sets: &[([bool; 256], ByteSet)],
    buf: &mut MaskScratch,
) -> usize {
    let len = slice.len();
    let mut checks = 0usize;

    // 1. classify_tile_64 (TwoMaskCm, FourMaskCm, FourMaskGfm) + classify_line_and_stop
    let blocks_want = len.div_ceil(64);
    assert!(blocks_want <= 8);

    // TwoMaskCm via classify_tile_64 (two_mask view)
    buf.fill_sentinels();
    let mut view2 =
        TileMasksMut::two_mask(&mut buf.out_l[..blocks_want], &mut buf.out_s[..blocks_want]);
    let w2 = classify_tile_64(slice, &mut view2, TileMaskMode::TwoMaskCm);
    let ew = naive_classify_four(
        slice,
        &mut buf.exp_l[..blocks_want],
        &mut buf.exp_s[..blocks_want],
        &mut buf.exp_h[..blocks_want],
        &mut buf.exp_g[..blocks_want],
        false,
    );
    assert_eq!(w2, ew);
    for b in 0..w2 {
        assert_eq!(buf.out_l[b], buf.exp_l[b], "TwoMaskCm line len={len} b={b}");
        assert_eq!(
            buf.out_s[b],
            buf.exp_s[b] | buf.exp_h[b],
            "TwoMaskCm stop len={len} b={b}"
        );
    }
    assert_sentinels_from(&buf.out_l, w2, SENTINEL_L, "TwoMaskCm line");
    assert_sentinels_from(&buf.out_s, w2, SENTINEL_S, "TwoMaskCm stop");
    assert_sentinels_from(&buf.out_h, 0, SENTINEL_H, "TwoMaskCm html");
    assert_sentinels_from(&buf.out_g, 0, SENTINEL_G, "TwoMaskCm gfm");
    checks += 1;

    // classify_line_and_stop directly
    buf.fill_sentinels();
    let w_ls = classify_line_and_stop(
        slice,
        &mut buf.out_l[..blocks_want],
        &mut buf.out_s[..blocks_want],
    );
    assert_eq!(w_ls, ew);
    for b in 0..w_ls {
        assert_eq!(
            buf.out_l[b], buf.exp_l[b],
            "classify_line_and_stop line len={len}"
        );
        assert_eq!(
            buf.out_s[b],
            buf.exp_s[b] | buf.exp_h[b],
            "classify_line_and_stop stop len={len}"
        );
    }
    assert_sentinels_from(&buf.out_l, w_ls, SENTINEL_L, "classify_line_and_stop line");
    assert_sentinels_from(&buf.out_s, w_ls, SENTINEL_S, "classify_line_and_stop stop");
    checks += 1;

    // FourMaskCm
    buf.fill_sentinels();
    let mut view4cm = TileMasksMut::four_mask(
        &mut buf.out_l[..blocks_want],
        &mut buf.out_s[..blocks_want],
        &mut buf.out_h[..blocks_want],
        &mut buf.out_g[..blocks_want],
    );
    let w4cm = classify_tile_64(slice, &mut view4cm, TileMaskMode::FourMaskCm);
    assert_eq!(w4cm, ew);
    assert_eq!(&buf.out_l[..w4cm], &buf.exp_l[..w4cm]);
    assert_eq!(&buf.out_s[..w4cm], &buf.exp_s[..w4cm]);
    assert_eq!(&buf.out_h[..w4cm], &buf.exp_h[..w4cm]);
    assert_eq!(&buf.out_g[..w4cm], &buf.exp_g[..w4cm]);
    assert_sentinels_from(&buf.out_l, w4cm, SENTINEL_L, "FourMaskCm line");
    assert_sentinels_from(&buf.out_s, w4cm, SENTINEL_S, "FourMaskCm stop");
    assert_sentinels_from(&buf.out_h, w4cm, SENTINEL_H, "FourMaskCm html");
    assert_sentinels_from(&buf.out_g, w4cm, SENTINEL_G, "FourMaskCm gfm");
    checks += 1;

    // FourMaskGfm
    buf.fill_sentinels();
    let ew_gfm = naive_classify_four(
        slice,
        &mut buf.exp_l[..blocks_want],
        &mut buf.exp_s[..blocks_want],
        &mut buf.exp_h[..blocks_want],
        &mut buf.exp_g[..blocks_want],
        true,
    );
    let mut view4gfm = TileMasksMut::four_mask(
        &mut buf.out_l[..blocks_want],
        &mut buf.out_s[..blocks_want],
        &mut buf.out_h[..blocks_want],
        &mut buf.out_g[..blocks_want],
    );
    let w4gfm = classify_tile_64(slice, &mut view4gfm, TileMaskMode::FourMaskGfm);
    assert_eq!(w4gfm, ew_gfm);
    assert_eq!(&buf.out_l[..w4gfm], &buf.exp_l[..w4gfm]);
    assert_eq!(&buf.out_s[..w4gfm], &buf.exp_s[..w4gfm]);
    assert_eq!(&buf.out_h[..w4gfm], &buf.exp_h[..w4gfm]);
    assert_eq!(&buf.out_g[..w4gfm], &buf.exp_g[..w4gfm]);
    assert_sentinels_from(&buf.out_l, w4gfm, SENTINEL_L, "FourMaskGfm line");
    assert_sentinels_from(&buf.out_s, w4gfm, SENTINEL_S, "FourMaskGfm stop");
    assert_sentinels_from(&buf.out_h, w4gfm, SENTINEL_H, "FourMaskGfm html");
    assert_sentinels_from(&buf.out_g, w4gfm, SENTINEL_G, "FourMaskGfm gfm");
    checks += 1;

    // TileBuf validity tracking
    assert_eq!(
        buf.tile_buf.classify(slice, TileMaskMode::FourMaskGfm),
        ew_gfm
    );
    assert_eq!(buf.tile_buf.gfm(), Some(&buf.exp_g[..ew_gfm]));
    assert_eq!(buf.tile_buf.classify(slice, TileMaskMode::TwoMaskCm), ew);
    assert_eq!(buf.tile_buf.html(), None);
    assert_eq!(buf.tile_buf.gfm(), None);
    checks += 1;

    // 2. html_special_masks
    buf.out_h.fill(SENTINEL_H);
    buf.exp_h.fill(0);
    let wh = html_special_masks(slice, &mut buf.out_h[..blocks_want]);
    let ewh = naive_html_masks(slice, &mut buf.exp_h[..blocks_want]);
    assert_eq!(wh, ewh);
    assert_eq!(&buf.out_h[..wh], &buf.exp_h[..wh]);
    assert_sentinels_from(&buf.out_h, wh, SENTINEL_H, "html_special_masks");
    checks += 1;

    // 3. table_pipe_masks
    buf.out_g.fill(SENTINEL_G);
    buf.exp_g.fill(0);
    let mut got_esc = true;
    let mut exp_esc = true;
    let wp = table_pipe_masks(slice, &mut buf.out_g[..blocks_want], &mut got_esc);
    let ewp = naive_table_pipe_masks(slice, &mut buf.exp_g[..blocks_want], &mut exp_esc);
    assert_eq!(wp, ewp);
    assert_eq!(got_esc, exp_esc);
    assert_eq!(&buf.out_g[..wp], &buf.exp_g[..wp]);
    assert_sentinels_from(&buf.out_g, wp, SENTINEL_G, "table_pipe_masks");
    checks += 1;

    // 4..8. Search functions across critical `from` offsets near start and tail
    let froms = [
        0usize,
        1.min(len),
        len.saturating_sub(17),
        len.saturating_sub(16),
        len.saturating_sub(15),
        len.saturating_sub(2),
        len.saturating_sub(1),
        len,
        len.saturating_add(1),
    ];
    for from in froms {
        checks += check_search_fns_at(slice, from, sets);
    }

    checks
}

#[inline]
fn check_search_fns_at(slice: &[u8], from: usize, sets: &[([bool; 256], ByteSet)]) -> usize {
    let len = slice.len();
    assert_eq!(
        find_line_end(slice, from),
        naive_find(slice, from, |b| matches!(b, b'\n' | b'\r' | 0)),
        "find_line_end len={len} from={from}"
    );
    assert_eq!(
        find_html_special(slice, from),
        naive_find(slice, from, |b| matches!(b, b'&' | b'<' | b'>' | b'"')),
        "find_html_special len={len} from={from}"
    );
    for (tbl, set) in sets {
        assert_eq!(
            set.find(slice, from),
            naive_find(slice, from, |b| tbl[usize::from(b)]),
            "find_in_set len={len} from={from}"
        );
    }
    assert_eq!(
        find_gfm_autolink_bigram(slice, from),
        naive_gfm_bigram(slice, from),
        "find_gfm_autolink_bigram len={len} from={from}"
    );
    assert_eq!(
        find_table_pipe(slice, from),
        naive_table_pipe(slice, from),
        "find_table_pipe len={len} from={from}"
    );
    assert_eq!(
        find_table_cell_end(slice, from),
        naive_table_cell_end(slice, from),
        "find_table_cell_end len={len} from={from}"
    );
    6
}

/// Checks every mask classifier against truncated, exact, over-provisioned, and
/// asymmetric output slice lengths while asserting sentinel preservation across
/// all unwritten slots (including `out_h`/`out_g` under `TwoMaskCm` passed via
/// `TileMasksMut::four_mask`).
fn check_mask_truncation_and_sentinels(slice: &[u8], buf: &mut MaskScratch) -> usize {
    let len = slice.len();
    let bw = len.div_ceil(64);
    assert!(bw <= 7);
    let short = bw.saturating_sub(1);
    let over = (bw + 1).min(8);

    // Precompute full reference masks once for this slice.
    let mut ref_cm_l = [0u64; 8];
    let mut ref_cm_s = [0u64; 8];
    let mut ref_cm_h = [0u64; 8];
    let mut ref_cm_g = [0u64; 8];
    let full_cm = naive_classify_four(
        slice,
        &mut ref_cm_l[..bw],
        &mut ref_cm_s[..bw],
        &mut ref_cm_h[..bw],
        &mut ref_cm_g[..bw],
        false,
    );
    assert_eq!(full_cm, bw);

    let mut ref_gfm_l = [0u64; 8];
    let mut ref_gfm_s = [0u64; 8];
    let mut ref_gfm_h = [0u64; 8];
    let mut ref_gfm_g = [0u64; 8];
    let full_gfm = naive_classify_four(
        slice,
        &mut ref_gfm_l[..bw],
        &mut ref_gfm_s[..bw],
        &mut ref_gfm_h[..bw],
        &mut ref_gfm_g[..bw],
        true,
    );
    assert_eq!(full_gfm, bw);

    let mut checks = 0usize;

    // Symmetric limits: 0, bw - 1, bw, bw + 1
    let sym_lims = [0usize, short, bw, over];
    for lim in sym_lims {
        // html_special_masks
        buf.out_h.fill(SENTINEL_H);
        buf.exp_h.fill(0);
        let got = html_special_masks(slice, &mut buf.out_h[..lim]);
        let exp = naive_html_masks(slice, &mut buf.exp_h[..lim]);
        assert_eq!(got, exp, "html_special_masks trunc len={len} lim={lim}");
        assert_eq!(&buf.out_h[..got], &buf.exp_h[..got]);
        assert_sentinels_from(&buf.out_h, got, SENTINEL_H, "html_special_masks trunc");
        checks += 1;

        // table_pipe_masks
        buf.out_g.fill(SENTINEL_G);
        buf.exp_g.fill(0);
        let mut got_esc = true;
        let mut exp_esc = true;
        let got = table_pipe_masks(slice, &mut buf.out_g[..lim], &mut got_esc);
        let exp = naive_table_pipe_masks(slice, &mut buf.exp_g[..lim], &mut exp_esc);
        assert_eq!(got, exp, "table_pipe_masks trunc len={len} lim={lim}");
        assert_eq!(got_esc, exp_esc, "table_pipe_masks esc len={len} lim={lim}");
        assert_eq!(&buf.out_g[..got], &buf.exp_g[..got]);
        assert_sentinels_from(&buf.out_g, got, SENTINEL_G, "table_pipe_masks trunc");
        checks += 1;
    }

    // Symmetric + asymmetric 4-tuple limits across all classify_tile_64 modes
    // and classify_line_and_stop.
    let tuple_lims = [
        (0, 0, 0, 0),
        (short, short, short, short),
        (bw, bw, bw, bw),
        (over, over, over, over),
        (short, over, over, over),
        (over, short, over, over),
        (over, over, short, over),
        (over, over, over, short),
        (0, over, over, over),
        (over, 0, over, over),
        (over, over, 0, over),
        (over, over, over, 0),
        (short, bw, over, short),
        (bw, short, short, over),
    ];

    for (lim_l, lim_s, lim_h, lim_g) in tuple_lims {
        let exp_two = bw.min(lim_l).min(lim_s);
        let exp_four = bw.min(lim_l).min(lim_s).min(lim_h).min(lim_g);

        // TwoMaskCm via TileMasksMut::two_mask
        buf.fill_sentinels();
        let mut view_two = TileMasksMut::two_mask(&mut buf.out_l[..lim_l], &mut buf.out_s[..lim_s]);
        let w = classify_tile_64(slice, &mut view_two, TileMaskMode::TwoMaskCm);
        assert_eq!(
            w, exp_two,
            "TwoMaskCm(two_mask) len={len} lim=({lim_l},{lim_s})"
        );
        for b in 0..w {
            assert_eq!(buf.out_l[b], ref_cm_l[b]);
            assert_eq!(buf.out_s[b], ref_cm_s[b] | ref_cm_h[b]);
        }
        assert_sentinels_from(&buf.out_l, w, SENTINEL_L, "TwoMaskCm(two) line");
        assert_sentinels_from(&buf.out_s, w, SENTINEL_S, "TwoMaskCm(two) stop");
        assert_sentinels_from(&buf.out_h, 0, SENTINEL_H, "TwoMaskCm(two) html");
        assert_sentinels_from(&buf.out_g, 0, SENTINEL_G, "TwoMaskCm(two) gfm");
        checks += 1;

        // TwoMaskCm via TileMasksMut::four_mask: html and gfm MUST remain untouched!
        buf.fill_sentinels();
        let mut view_two_four = TileMasksMut::four_mask(
            &mut buf.out_l[..lim_l],
            &mut buf.out_s[..lim_s],
            &mut buf.out_h[..lim_h],
            &mut buf.out_g[..lim_g],
        );
        let w = classify_tile_64(slice, &mut view_two_four, TileMaskMode::TwoMaskCm);
        assert_eq!(
            w, exp_two,
            "TwoMaskCm(four_mask) len={len} lim=({lim_l},{lim_s},{lim_h},{lim_g})"
        );
        for b in 0..w {
            assert_eq!(buf.out_l[b], ref_cm_l[b]);
            assert_eq!(buf.out_s[b], ref_cm_s[b] | ref_cm_h[b]);
        }
        assert_sentinels_from(&buf.out_l, w, SENTINEL_L, "TwoMaskCm(four) line");
        assert_sentinels_from(&buf.out_s, w, SENTINEL_S, "TwoMaskCm(four) stop");
        assert_sentinels_from(&buf.out_h, 0, SENTINEL_H, "TwoMaskCm(four) html untouched");
        assert_sentinels_from(&buf.out_g, 0, SENTINEL_G, "TwoMaskCm(four) gfm untouched");
        checks += 1;

        // classify_line_and_stop directly
        buf.fill_sentinels();
        let w = classify_line_and_stop(slice, &mut buf.out_l[..lim_l], &mut buf.out_s[..lim_s]);
        assert_eq!(
            w, exp_two,
            "classify_line_and_stop len={len} lim=({lim_l},{lim_s})"
        );
        for b in 0..w {
            assert_eq!(buf.out_l[b], ref_cm_l[b]);
            assert_eq!(buf.out_s[b], ref_cm_s[b] | ref_cm_h[b]);
        }
        assert_sentinels_from(&buf.out_l, w, SENTINEL_L, "classify_line_and_stop line");
        assert_sentinels_from(&buf.out_s, w, SENTINEL_S, "classify_line_and_stop stop");
        checks += 1;

        // FourMaskCm
        buf.fill_sentinels();
        let mut view_4cm = TileMasksMut::four_mask(
            &mut buf.out_l[..lim_l],
            &mut buf.out_s[..lim_s],
            &mut buf.out_h[..lim_h],
            &mut buf.out_g[..lim_g],
        );
        let w = classify_tile_64(slice, &mut view_4cm, TileMaskMode::FourMaskCm);
        assert_eq!(
            w, exp_four,
            "FourMaskCm len={len} lim=({lim_l},{lim_s},{lim_h},{lim_g})"
        );
        assert_eq!(&buf.out_l[..w], &ref_cm_l[..w]);
        assert_eq!(&buf.out_s[..w], &ref_cm_s[..w]);
        assert_eq!(&buf.out_h[..w], &ref_cm_h[..w]);
        assert_eq!(&buf.out_g[..w], &ref_cm_g[..w]);
        assert_sentinels_from(&buf.out_l, w, SENTINEL_L, "FourMaskCm trunc line");
        assert_sentinels_from(&buf.out_s, w, SENTINEL_S, "FourMaskCm trunc stop");
        assert_sentinels_from(&buf.out_h, w, SENTINEL_H, "FourMaskCm trunc html");
        assert_sentinels_from(&buf.out_g, w, SENTINEL_G, "FourMaskCm trunc gfm");
        checks += 1;

        // FourMaskGfm
        buf.fill_sentinels();
        let mut view_4gfm = TileMasksMut::four_mask(
            &mut buf.out_l[..lim_l],
            &mut buf.out_s[..lim_s],
            &mut buf.out_h[..lim_h],
            &mut buf.out_g[..lim_g],
        );
        let w = classify_tile_64(slice, &mut view_4gfm, TileMaskMode::FourMaskGfm);
        assert_eq!(
            w, exp_four,
            "FourMaskGfm len={len} lim=({lim_l},{lim_s},{lim_h},{lim_g})"
        );
        assert_eq!(&buf.out_l[..w], &ref_gfm_l[..w]);
        assert_eq!(&buf.out_s[..w], &ref_gfm_s[..w]);
        assert_eq!(&buf.out_h[..w], &ref_gfm_h[..w]);
        assert_eq!(&buf.out_g[..w], &ref_gfm_g[..w]);
        assert_sentinels_from(&buf.out_l, w, SENTINEL_L, "FourMaskGfm trunc line");
        assert_sentinels_from(&buf.out_s, w, SENTINEL_S, "FourMaskGfm trunc stop");
        assert_sentinels_from(&buf.out_h, w, SENTINEL_H, "FourMaskGfm trunc html");
        assert_sentinels_from(&buf.out_g, w, SENTINEL_G, "FourMaskGfm trunc gfm");
        checks += 1;
    }

    checks
}

fn run_write_cliff_suite(pages: usize, exp_html: &mut String) -> usize {
    const PREFIXES: &[&str] = &["", "p", "é", "中", "😀"];

    let mut checks = 0usize;
    let mut mixed_buf = Vec::with_capacity(256);

    // 1. Exact-0-byte-slack tail writes (`src_len = 0..=63`, non-growing) +
    //    growing-from-cliff tail cases when `actual_len < tail_need`.
    let quotes_63 = [b'"'; 63];
    let plain_63 = [b'a'; 63];
    for src_len in 0..=63 {
        let src_q = core::str::from_utf8(&quotes_63[..src_len]).unwrap();
        let src_a = core::str::from_utf8(&plain_63[..src_len]).unwrap();
        build_mixed_utf8_with_short_entity(src_len, (src_len as u64) | 0x100, &mut mixed_buf);
        let src_m = core::str::from_utf8(&mixed_buf).unwrap();

        let tail_need_q = exact_tail_need(src_q);
        let tail_need_a = exact_tail_need(src_a);
        let tail_need_m = exact_tail_need(src_m);

        exp_html.clear();
        naive_escape_html(src_m, exp_html);
        let actual_m = exp_html.len();

        for &prefix in PREFIXES {
            // All `"` -> 6x expansion, `actual_len == tail_need` -> 0 bytes slack at `mem_end`.
            run_write_cliff_non_growing(
                pages,
                src_q,
                prefix,
                prefix.len() + tail_need_q,
                exp_html,
                "tail_all_quote_0slack",
            );
            checks += 1;

            // All `a` -> 1x expansion -> 0 bytes slack at `mem_end`.
            run_write_cliff_non_growing(
                pages,
                src_a,
                prefix,
                prefix.len() + tail_need_a,
                exp_html,
                "tail_all_plain_0slack",
            );
            checks += 1;

            // Mixed `& < > "` + UTF-8 at exact `tail_need` (non-growing).
            run_write_cliff_non_growing(
                pages,
                src_m,
                prefix,
                prefix.len() + tail_need_m,
                exp_html,
                "tail_mixed_exact_need",
            );
            checks += 1;

            // Mixed `& < > "` + UTF-8 at `prefix.len() + actual_m` (< `prefix.len() + tail_need_m`)
            // triggers pre-tail `grow_utf8_safe` directly off the write cliff!
            if actual_m < tail_need_m && prefix.len() + actual_m > 0 {
                run_write_cliff_growing(
                    pages,
                    src_m,
                    prefix,
                    prefix.len() + actual_m,
                    exp_html,
                    "tail_mixed_actual_len_grow",
                );
                checks += 1;
            }
        }
    }

    // 2. Exact-0-byte-slack multi-block + tail writes (non-growing at `mem_end`).
    let mut s_64q_3q = String::with_capacity(67);
    s_64q_3q.extend(core::iter::repeat_n('"', 67));

    let mut s_64a_56q = String::with_capacity(120);
    s_64a_56q.extend(core::iter::repeat_n('a', 64));
    s_64a_56q.extend(core::iter::repeat_n('"', 56));

    let mut s_64q_16a = String::with_capacity(80);
    s_64q_16a.extend(core::iter::repeat_n('"', 64));
    s_64q_16a.extend(core::iter::repeat_n('a', 16));

    let mut s_128q_3q = String::with_capacity(131);
    s_128q_3q.extend(core::iter::repeat_n('"', 131));

    let mut s_64q = String::with_capacity(64);
    s_64q.extend(core::iter::repeat_n('"', 64));

    let mut s_64_special = String::with_capacity(64);
    for _ in 0..16 {
        s_64_special.push_str("\"&<>");
    }

    let mut s_64a = String::with_capacity(64);
    s_64a.extend(core::iter::repeat_n('a', 64));

    let non_growing_block_cases: &[(&str, usize, &str)] = &[
        (&s_64q_3q, 402, "64q+3q_0slack"),
        (&s_64a_56q, 400, "64a+56q_0slack"),
        (&s_64q_16a, 400, "64q+16a_0slack"),
        (&s_128q_3q, 786, "128q+3q_0slack"),
        (&s_64q, 400, "64q_block_slack_exact"),
        (&s_64_special, 400, "64special_block_slack_exact"),
        (&s_64a, 400, "64a_block_slack_exact"),
    ];

    for &(src, base_cap, label) in non_growing_block_cases {
        for &prefix in PREFIXES {
            run_write_cliff_non_growing(
                pages,
                src,
                prefix,
                prefix.len() + base_cap,
                exp_html,
                label,
            );
            checks += 1;
        }
    }

    // 3. Growing-from-cliff cases with non-empty prefixes (`out_len > 0` ending
    //    in ASCII `"p"`, 2-byte `"é"`, 3-byte `"中"`, 4-byte `"😀"`).
    let mut s_128q = String::with_capacity(128);
    s_128q.extend(core::iter::repeat_n('"', 128));

    let mut s_64a_64q = String::with_capacity(128);
    s_64a_64q.extend(core::iter::repeat_n('a', 64));
    s_64a_64q.extend(core::iter::repeat_n('"', 64));

    let mut s_64a_57q = String::with_capacity(121);
    s_64a_57q.extend(core::iter::repeat_n('a', 64));
    s_64a_57q.extend(core::iter::repeat_n('"', 57));

    // Split 4-byte UTF-8 scalar straddling byte 64 right before pre-tail `grow_utf8_safe`.
    let mut s_seam_pretail = String::with_capacity(123);
    s_seam_pretail.extend(core::iter::repeat_n('a', 62));
    s_seam_pretail.push('😀');
    s_seam_pretail.extend(core::iter::repeat_n('"', 57));

    let growing_cases: &[(&str, usize, &str)] = &[
        // Initial `reserve` with `out_len > 0` (`src_len >= 64 && cap - out_len < src_len`).
        (&s_64a, 16, "initial_reserve_64a_cap16"),
        (&s_64a, 63, "initial_reserve_64a_cap63"),
        (&s_64q, 16, "initial_reserve_64q_cap16"),
        (&s_64q, 63, "initial_reserve_64q_cap63"),
        (&s_64q_3q, 66, "initial_reserve_67q_cap66"),
        // Mid-loop `grow_utf8_safe` with `out_len > 0` (`cap - out_len >= src_len`
        // skips initial reserve, then `< BLOCK_SLACK` triggers `grow_utf8_safe`).
        (&s_64a, 64, "midloop_grow_block0_64a_cap64"),
        (&s_128q, 400, "midloop_grow_128q_cap400"),
        (&s_64a_64q, 400, "midloop_grow_64a_64q_cap400"),
        // Pre-tail `grow_utf8_safe` with `out_len > 0` after block 0 writes right against `mem_end`.
        (&s_64q_3q, 400, "pretail_grow_67q_cap400"),
        (&s_64q_3q, 401, "pretail_grow_67q_cap401"),
        (&s_64a_57q, 400, "pretail_grow_64a_57q_cap400"),
        (&s_seam_pretail, 400, "pretail_grow_utf8_seam_cap400"),
    ];

    for &(src, extra_cap, label) in growing_cases {
        for &prefix in PREFIXES {
            run_write_cliff_growing(
                pages,
                src,
                prefix,
                prefix.len() + extra_cap,
                exp_html,
                label,
            );
            checks += 1;
        }
    }

    // Mid-loop `grow_utf8_safe` with multi-byte UTF-8 straddling the 64-byte seam
    // across empty and non-empty prefixes ending in ASCII/2/3/4-byte scalars.
    for multibyte in ["é", "中", "😀"] {
        for pad_len in 61..=63 {
            for special_prefix in [false, true] {
                mixed_buf.clear();
                for i in 0..pad_len {
                    mixed_buf.push(if special_prefix && i % 4 == 0 {
                        b'"'
                    } else {
                        b'a'
                    });
                }
                mixed_buf.extend_from_slice(multibyte.as_bytes());
                mixed_buf.extend(core::iter::repeat_n(b'"', 70));
                let src_seam = core::str::from_utf8(&mixed_buf).unwrap();
                for &prefix in PREFIXES {
                    run_write_cliff_growing(
                        pages,
                        src_seam,
                        prefix,
                        prefix.len() + 400,
                        exp_html,
                        "midloop_grow_utf8_seam_prefix",
                    );
                    checks += 1;
                }
            }
        }
    }

    checks
}

/// Exercises targeted `escape_html_into` thin branches at exact 64-byte multiples
/// (`64, 128, 192, 256`) across all 16 alignments, including the
/// `src_pos + consumed + 8 <= src_len` false branch inside `drain_block_64`.
fn run_escape_block_boundary_suite(
    pages: usize,
    got_html: &mut String,
    exp_html: &mut String,
) -> usize {
    let mut checks = 0usize;
    let mut buf = Vec::with_capacity(256);

    for &len in &[64usize, 128, 192, 256] {
        // 1. All-special patterns: `"&<>` repeated, all `"`, all `&`.
        let pattern_kinds = [0u8, 1, 2];
        for kind in pattern_kinds {
            buf.clear();
            match kind {
                0 => {
                    for _ in 0..(len / 4) {
                        buf.extend_from_slice(b"\"&<>");
                    }
                }
                1 => buf.resize(len, b'"'),
                _ => buf.resize(len, b'&'),
            }
            exp_html.clear();
            naive_escape_html(core::str::from_utf8(&buf).unwrap(), exp_html);
            for align in 0..ALIGNMENTS {
                let (slice, _) = place_at_cliff(pages, &buf, align, b'"');
                let src = core::str::from_utf8(slice).unwrap();
                got_html.clear();
                escape_html_into(src, got_html);
                assert_eq!(
                    got_html.as_str(),
                    exp_html.as_str(),
                    "all-special cliff len={len} kind={kind} align={align}"
                );
                assert_cliff_intact(pages);
                checks += 1;
            }
        }

        // 2. Single special at `len - back` for `back = 1..=8` (byte 63 of the
        //    last block down to byte 56, hitting the post-loop `rem <= 8` false
        //    branch of `src_pos + consumed + 8 <= src_len` at the exact cliff).
        let specials = *b"\"&<>";
        for back in 1..=8 {
            buf.clear();
            buf.resize(len, b'a');
            buf[len - back] = specials[back % specials.len()];
            exp_html.clear();
            naive_escape_html(core::str::from_utf8(&buf).unwrap(), exp_html);
            for align in 0..ALIGNMENTS {
                let (slice, _) = place_at_cliff(pages, &buf, align, b'<');
                let src = core::str::from_utf8(slice).unwrap();
                got_html.clear();
                escape_html_into(src, got_html);
                assert_eq!(
                    got_html.as_str(),
                    exp_html.as_str(),
                    "tail-special cliff len={len} back={back} align={align}"
                );
                assert_cliff_intact(pages);
                checks += 1;
            }
        }

        // 3. Pair of specials at `len - 8` and `len - back` (`back = 1..=7`),
        //    forcing `consumed = 57` and `run_len <= 6` inside `drain_block_64`'s
        //    `while mask != 0` loop so `src_pos + consumed + 8 <= src_len` is
        //    false in-loop at the exact cliff.
        for back in 1..=7 {
            buf.clear();
            buf.resize(len, b'a');
            buf[len - 8] = b'"';
            buf[len - back] = specials[back % specials.len()];
            exp_html.clear();
            naive_escape_html(core::str::from_utf8(&buf).unwrap(), exp_html);
            for align in 0..ALIGNMENTS {
                let (slice, _) = place_at_cliff(pages, &buf, align, b'&');
                let src = core::str::from_utf8(slice).unwrap();
                got_html.clear();
                escape_html_into(src, got_html);
                assert_eq!(
                    got_html.as_str(),
                    exp_html.as_str(),
                    "pair-tail-special cliff len={len} back={back} align={align}"
                );
                assert_cliff_intact(pages);
                checks += 1;
            }
        }
    }

    checks
}

/// Runs a full `from` sweep (`0..=len` plus `len + 1`) across all search
/// functions for representative cliff lengths at exact-cliff (`pad == 0`) and
/// misaligned placements with rich, pipe/backslash/newline, and plain patterns.
fn run_full_from_sweep(pages: usize, sets: &[([bool; 256], ByteSet)]) -> usize {
    const FROM_SWEEP_LENS: &[usize] = &[
        0, 1, 2, 7, 8, 15, 16, 17, 31, 32, 63, 64, 65, 80, 127, 128, 129, 192, 257,
    ];
    let mem_end = pages * PAGE_BYTES;
    let mut scratch = vec![0u8; MAX_LEN];
    let plain = vec![b'a'; MAX_LEN];
    let mut checks = 0usize;

    for &len in FROM_SWEEP_LENS {
        let exact_align = (mem_end - len) & 15;
        // Exact cliff (`pad == 0`) plus three misaligned placements (`pad == 1, 7, 15`).
        let aligns = [
            exact_align,
            exact_align.wrapping_sub(1) & 15,
            exact_align.wrapping_sub(7) & 15,
            exact_align.wrapping_sub(15) & 15,
        ];
        for (slot, &align) in aligns.iter().enumerate() {
            // Pattern 1: rich mix
            fill_rich_bytes(
                &mut scratch[..len],
                ((len as u64) << 16) | ((slot as u64) << 4) | 3,
            );
            let (slice_rich, pad) = place_at_cliff(pages, &scratch[..len], align, b'|');
            if slot == 0 {
                assert_eq!(pad, 0);
            }
            for from in 0..=len.saturating_add(1) {
                checks += check_search_fns_at(slice_rich, from, sets);
            }

            // Pattern 2: dense pipe / backslash / newline / bigram mix
            fill_pipe_bs_nl_bytes(
                &mut scratch[..len],
                ((len as u64) << 16) | ((slot as u64) << 4) | 9,
            );
            let (slice_pipe, _) = place_at_cliff(pages, &scratch[..len], align, b'\\');
            for from in 0..=len.saturating_add(1) {
                checks += check_search_fns_at(slice_pipe, from, sets);
            }

            // Pattern 3: all plain 'a' (every `from` scans all the way to `mem_end`)
            let (slice_plain, _) = place_at_cliff(pages, &plain[..len], align, b'\n');
            for from in 0..=len.saturating_add(1) {
                checks += check_search_fns_at(slice_plain, from, sets);
            }
        }
    }

    checks
}

/// Runs mask-output truncation and sentinel preservation checks across
/// representative cliff lengths and alignments.
fn run_mask_truncation_suite(pages: usize, masks: &mut MaskScratch) -> usize {
    const TRUNC_LENS: &[usize] = &[
        0, 1, 15, 16, 17, 63, 64, 65, 80, 127, 128, 129, 192, 255, 256, 257,
    ];
    let mem_end = pages * PAGE_BYTES;
    let mut scratch = vec![0u8; MAX_LEN];
    let mut checks = 0usize;

    for &len in TRUNC_LENS {
        let exact_align = (mem_end - len) & 15;
        let aligns = [
            exact_align,
            exact_align.wrapping_sub(1) & 15,
            exact_align.wrapping_sub(7) & 15,
            exact_align.wrapping_sub(15) & 15,
        ];
        for (slot, &align) in aligns.iter().enumerate() {
            fill_rich_bytes(
                &mut scratch[..len],
                ((len as u64) << 20) | ((slot as u64) << 3) | 5,
            );
            let (slice, pad) = place_at_cliff(pages, &scratch[..len], align, b'|');
            if slot == 0 {
                assert_eq!(pad, 0);
            }
            checks += check_mask_truncation_and_sentinels(slice, masks);
        }
    }

    checks
}

/// Runs the full `0..=257` × `0..16` (`4,128`-pair) read-cliff matrix,
/// mask-output truncation & sentinel checks, full `from` sweeps, targeted
/// 64-byte-multiple `escape_html_into` branch checks, and the sound write-cliff
/// destination matrix (`CliffAlloc`).
#[unsafe(no_mangle)]
pub extern "C" fn run_cliff_suite() -> u32 {
    let pages = CLIFF_PAGES.load(Ordering::Relaxed);
    assert_cliff_intact(pages);

    let set_tables = [
        byte_table(b"\n\r!&*<[\\]_`"),
        byte_table(b"\n\r!&*<[\\]_`~w:@\"'"),
        byte_table(&[0x00, 0x7F, 0x80, 0xFF]),
    ];
    let sets: Vec<([bool; 256], ByteSet)> = set_tables
        .into_iter()
        .map(|t| (t, ByteSet::new(&t)))
        .collect();

    let poisons: [u8; 8] = *b"\n<|w/\\@~";

    let mut scratch = vec![0u8; MAX_LEN];
    let plain = vec![b'a'; MAX_LEN];
    let mut utf8_buf = Vec::with_capacity(MAX_LEN);
    let mut masks = MaskScratch::new();
    let mut got_html = String::with_capacity(4096);
    let mut exp_html = String::with_capacity(4096);

    let mut pairs = 0usize;
    let mut exact_cliff = 0usize;
    let mut checks = 0usize;

    for len in 0..=MAX_LEN {
        for align in 0..ALIGNMENTS {
            pairs += 1;
            let poison = poisons[(len + align) % poisons.len()];

            // Pattern A: all plain 'a' bytes (forces full scan to the exact
            // cliff tail) with poison trigger bytes immediately after `len`.
            let (slice_plain, pad) = place_at_cliff(pages, &plain[..len], align, poison);
            if pad == 0 {
                exact_cliff += 1;
            }
            checks += check_all_byte_fns(slice_plain, &sets, &mut masks);

            // Pattern B: rich deterministic mix of Markdown/GFM/HTML/NUL/UTF-8.
            fill_rich_bytes(
                &mut scratch[..len],
                ((len as u64) << 8) | (align as u64) | 1,
            );
            let (slice_rich, _) = place_at_cliff(pages, &scratch[..len], align, poison);
            checks += check_all_byte_fns(slice_rich, &sets, &mut masks);

            // Pattern C: cliff-edge lookahead traps (`w`, `:`, `\`, `|` at
            // `len - 1`, with matching trigger poison immediately after `len`).
            if len > 0 {
                for &(tail_byte, trap_poison) in
                    &[(b'w', b'w'), (b':', b'/'), (b'\\', b'|'), (b'|', b'\\')]
                {
                    scratch[..len].fill(b'a');
                    scratch[len - 1] = tail_byte;
                    if len >= 2 {
                        scratch[len - 2] = b'\\';
                    }
                    let (slice_edge, _) =
                        place_at_cliff(pages, &scratch[..len], align, trap_poison);
                    checks += check_all_byte_fns(slice_edge, &sets, &mut masks);
                }
            }

            // Pattern D: `escape_html_into` over valid UTF-8 (ASCII specials +
            // 2/3/4-byte UTF-8) at exact cliff and every alignment.
            build_utf8_exact_len(
                len,
                ((len as u64) << 12) | (align as u64) | 7,
                &mut utf8_buf,
            );
            let (slice_utf8, _) = place_at_cliff(pages, &utf8_buf, align, b'<');
            let src = core::str::from_utf8(slice_utf8).expect("valid UTF-8");
            got_html.clear();
            exp_html.clear();
            escape_html_into(src, &mut got_html);
            naive_escape_html(src, &mut exp_html);
            assert_eq!(
                got_html, exp_html,
                "escape_html_into len={len} align={align}"
            );
            assert_cliff_intact(pages);
            checks += 1;
        }
    }

    // Explicit pre-tail capacity regression at the cliff: `67 × '"'` with
    // cap=400 and neighboring capacities, across all 16 alignments.
    let quotes_67 = [b'"'; 67];
    exp_html.clear();
    naive_escape_html(core::str::from_utf8(&quotes_67).unwrap(), &mut exp_html);
    for align in 0..ALIGNMENTS {
        let (slice_q, _) = place_at_cliff(pages, &quotes_67, align, b'"');
        let src_q = core::str::from_utf8(slice_q).unwrap();
        for cap in [0usize, 64, 67, 399, 400, 401, 402] {
            let mut dst = String::with_capacity(cap);
            escape_html_into(src_q, &mut dst);
            assert_eq!(dst, exp_html, "67x quote cliff align={align} cap={cap}");
            assert_cliff_intact(pages);
            checks += 1;
        }
    }

    // Explicit multi-byte UTF-8 straddling the 64-byte seam with mid-loop
    // reallocation (`grow_utf8_safe`) at the cliff across all 16 alignments.
    for multibyte in ["é", "中", "😀"] {
        for prefix_len in 60..=66 {
            for special_prefix in [false, true] {
                utf8_buf.clear();
                for i in 0..prefix_len {
                    utf8_buf.push(if special_prefix && i % 4 == 0 {
                        b'"'
                    } else {
                        b'a'
                    });
                }
                utf8_buf.extend_from_slice(multibyte.as_bytes());
                utf8_buf.extend(core::iter::repeat_n(b'"', 70));
                for align in 0..ALIGNMENTS {
                    let (slice_seam, _) = place_at_cliff(pages, &utf8_buf, align, b'&');
                    let src_seam = core::str::from_utf8(slice_seam).unwrap();
                    exp_html.clear();
                    naive_escape_html(src_seam, &mut exp_html);
                    for cap in [0usize, 64, 128, 384, 400] {
                        let mut dst = String::with_capacity(cap);
                        escape_html_into(src_seam, &mut dst);
                        assert_eq!(
                            dst, exp_html,
                            "utf8 seam cliff prefix={prefix_len} align={align} cap={cap}"
                        );
                        assert_cliff_intact(pages);
                        checks += 1;
                    }
                }
            }
        }
    }

    // Targeted 64-byte-multiple `escape_html_into` branch checks.
    checks += run_escape_block_boundary_suite(pages, &mut got_html, &mut exp_html);

    // Mask-output truncation and sentinel preservation checks.
    checks += run_mask_truncation_suite(pages, &mut masks);

    // Full `from` sweep (`0..=len+1`) on all search functions.
    checks += run_full_from_sweep(pages, &sets);

    // Sound write-side destination cliff matrix (`CliffAlloc`).
    checks += run_write_cliff_suite(pages, &mut exp_html);

    assert_eq!(pairs, (MAX_LEN + 1) * ALIGNMENTS);
    assert_eq!(exact_cliff, MAX_LEN + 1);
    assert_cliff_intact(pages);
    LAST_PAIRS.store(pairs, Ordering::Relaxed);
    LAST_EXACT_CLIFF.store(exact_cliff, Ordering::Relaxed);
    LAST_CHECKS.store(checks, Ordering::Relaxed);
    checks as u32
}
