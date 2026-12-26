//! UTF-8-safe HTML escaping helpers shared across all vector backends
//! (`alloc` feature).
//!
//! Safety invariant: `Vec::reserve` is never called while uncommitted
//! bytes sit in `spare_capacity_mut()`. Before every mid-loop or
//! pre-tail growth, [`grow_utf8_safe`] commits the longest complete
//! UTF-8 prefix, stashes any `0..=3` trailing bytes of a split
//! multi-byte UTF-8 scalar on the stack, reserves capacity, restores
//! the stashed bytes, and returns a refreshed `(ptr, cap)` pair with
//! `capacity()` read before `as_mut_ptr()`.

#[cfg(any(
    all(
        test,
        target_arch = "x86_64",
        target_feature = "sse2",
        target_endian = "little"
    ),
    not(all(
        target_endian = "little",
        any(
            all(target_arch = "x86_64", target_feature = "sse2"),
            all(target_arch = "aarch64", target_feature = "neon"),
            all(target_arch = "wasm32", target_feature = "simd128"),
        )
    ))
))]
use alloc::string::String;
#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
))]
use alloc::vec::Vec;

/// Minimum spare capacity guaranteed before processing a 64-byte SIMD block:
/// `64 * 6` (all `"&quot;"`) + `16` bytes overstore slack (`386 <= 400`).
#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
))]
pub(crate) const BLOCK_SLACK: usize = 400;

/// Little-endian packed 8-byte HTML entities indexed by
/// `((ch.wrapping_sub(b'"')) >> 2) & 3`.
#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
))]
const ENTITIES_LE: [(u64, usize); 4] = [
    (u64::from_le_bytes(*b"&quot;\0\0"), 6),
    (u64::from_le_bytes(*b"&amp;\0\0\0"), 5),
    (u64::from_le_bytes(*b"&lt;\0\0\0\0"), 4),
    (u64::from_le_bytes(*b"&gt;\0\0\0\0"), 4),
];

#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
))]
const _: () = {
    assert!(((b'"'.wrapping_sub(b'"') >> 2) & 3) == 0);
    assert!(((b'&'.wrapping_sub(b'"') >> 2) & 3) == 1);
    assert!(((b'<'.wrapping_sub(b'"') >> 2) & 3) == 2);
    assert!(((b'>'.wrapping_sub(b'"') >> 2) & 3) == 3);
};

/// Commits the longest valid UTF-8 prefix in `0..out_len`, stashes `0..=3`
/// trailing bytes of any split multi-byte UTF-8 scalar on the stack,
/// reserves at least `need + 4` bytes past `safe_len`, restores the stashed
/// bytes, and returns `(new_dst_base, new_cap)` with `new_cap >= out_len + need`.
///
/// # Safety
///
/// - `out_vec.len() <= out_len <= out_vec.capacity()`.
/// - `0..out_len` is initialized and forms a valid prefix of valid UTF-8
///   (specifically, a valid UTF-8 `String` followed by escaped bytes of a
///   valid UTF-8 `&str`, so at most 3 trailing bytes can form an incomplete
///   multi-byte scalar).
/// - Any raw pointer previously derived from `out_vec` must not be used
///   after calling this function.
#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
))]
#[cold]
#[inline(never)]
pub(crate) unsafe fn grow_utf8_safe(
    out_vec: &mut Vec<u8>,
    out_len: usize,
    need: usize,
) -> (*mut u8, usize) {
    let base = out_vec.as_mut_ptr();
    let mut safe_len = out_len;
    if safe_len > 0 {
        // SAFETY: `0..out_len` is initialized.
        let last = unsafe { *base.add(safe_len - 1) };
        if last >= 0x80 {
            let mut back = 1usize;
            while back < 4 && back < safe_len {
                // SAFETY: `safe_len - back < out_len`.
                let b = unsafe { *base.add(safe_len - back) };
                if (b & 0xC0) != 0x80 {
                    break;
                }
                back += 1;
            }
            // SAFETY: `safe_len - back < out_len`.
            let lead = unsafe { *base.add(safe_len - back) };
            let expected_width: usize = if lead < 0x80 {
                1
            } else if lead < 0xE0 {
                2
            } else if lead < 0xF0 {
                3
            } else {
                4
            };
            if back < expected_width {
                safe_len -= back;
            }
        }
    }

    let stash_len = out_len - safe_len;
    debug_assert!(stash_len <= 3);
    let mut stash = [0u8; 3];
    if stash_len > 0 {
        // SAFETY: `safe_len + stash_len == out_len <= out_vec.capacity()`
        // and `stash` does not overlap `out_vec`.
        unsafe {
            core::ptr::copy_nonoverlapping(base.add(safe_len), stash.as_mut_ptr(), stash_len);
        }
    }

    // SAFETY: `0..safe_len` is initialized and ends on a complete UTF-8
    // scalar boundary, so `out` stays valid UTF-8 if `reserve` unwinds.
    unsafe {
        out_vec.set_len(safe_len);
    }

    let add = need
        .checked_add(4)
        .expect("escape_html_into output capacity overflow");
    out_vec.reserve(add);

    // Read `capacity()` BEFORE `as_mut_ptr()` so Stacked Borrows does not
    // invalidate the returned mutable pointer.
    let new_cap = out_vec.capacity();
    let new_base = out_vec.as_mut_ptr();
    if stash_len > 0 {
        // SAFETY: `reserve(need + 4)` guarantees
        // `new_cap >= safe_len + need + 4 > safe_len + stash_len + need == out_len + need`.
        unsafe {
            core::ptr::copy_nonoverlapping(stash.as_ptr(), new_base.add(safe_len), stash_len);
        }
    }

    (new_base, new_cap)
}

/// Copies `len` (`1 <= len <= 63`) non-overlapping bytes with exact-width
/// loads/stores (zero overread, zero overstore, zero `memcpy` calls).
///
/// # Safety
///
/// `src` must have `len` readable bytes, `dst` must have `len` writable
/// bytes, the regions must not overlap, and `len <= 63`.
#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
))]
#[inline(always)]
pub(crate) unsafe fn copy_clean_run_exact(src: *const u8, dst: *mut u8, len: usize) {
    debug_assert!(len <= 63);
    // SAFETY: caller guarantees valid non-overlapping `src[..len]` and `dst[..len]`.
    unsafe {
        if len <= 8 {
            if len >= 4 {
                let lo = core::ptr::read_unaligned(src.cast::<u32>());
                let hi = core::ptr::read_unaligned(src.add(len - 4).cast::<u32>());
                core::ptr::write_unaligned(dst.cast::<u32>(), lo);
                core::ptr::write_unaligned(dst.add(len - 4).cast::<u32>(), hi);
            } else if len >= 2 {
                let lo = core::ptr::read_unaligned(src.cast::<u16>());
                let hi = *src.add(len - 1);
                core::ptr::write_unaligned(dst.cast::<u16>(), lo);
                *dst.add(len - 1) = hi;
            } else if len == 1 {
                *dst = *src;
            }
        } else if len <= 16 {
            let lo = core::ptr::read_unaligned(src.cast::<u64>());
            let hi = core::ptr::read_unaligned(src.add(len - 8).cast::<u64>());
            core::ptr::write_unaligned(dst.cast::<u64>(), lo);
            core::ptr::write_unaligned(dst.add(len - 8).cast::<u64>(), hi);
        } else if len <= 32 {
            let lo = core::ptr::read_unaligned(src.cast::<u128>());
            let hi = core::ptr::read_unaligned(src.add(len - 16).cast::<u128>());
            core::ptr::write_unaligned(dst.cast::<u128>(), lo);
            core::ptr::write_unaligned(dst.add(len - 16).cast::<u128>(), hi);
        } else {
            let a = core::ptr::read_unaligned(src.cast::<u128>());
            let b = core::ptr::read_unaligned(src.add(16).cast::<u128>());
            let c = core::ptr::read_unaligned(src.add(len - 32).cast::<u128>());
            let d = core::ptr::read_unaligned(src.add(len - 16).cast::<u128>());
            core::ptr::write_unaligned(dst.cast::<u128>(), a);
            core::ptr::write_unaligned(dst.add(16).cast::<u128>(), b);
            core::ptr::write_unaligned(dst.add(len - 32).cast::<u128>(), c);
            core::ptr::write_unaligned(dst.add(len - 16).cast::<u128>(), d);
        }
    }
}

/// Writes the exact 4-, 5-, or 6-byte HTML entity for `ch` (`&`, `<`, `>`, `"`)
/// without overstoring past the entity length.
///
/// # Safety
///
/// `dst` must have at least 4 (for `<`, `>`), 5 (for `&`), or 6 (for `"`)
/// writable bytes.
#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
))]
#[inline(always)]
unsafe fn write_entity_exact(dst: *mut u8, ch: u8) -> usize {
    // SAFETY: caller guarantees sufficient writable space at `dst`.
    unsafe {
        match ch {
            b'<' => {
                core::ptr::write_unaligned(dst.cast::<u32>(), u32::from_le_bytes(*b"&lt;"));
                4
            }
            b'>' => {
                core::ptr::write_unaligned(dst.cast::<u32>(), u32::from_le_bytes(*b"&gt;"));
                4
            }
            b'&' => {
                core::ptr::write_unaligned(dst.cast::<u32>(), u32::from_le_bytes(*b"&amp"));
                *dst.add(4) = b';';
                5
            }
            _ => {
                core::ptr::write_unaligned(dst.cast::<u32>(), u32::from_le_bytes(*b"&quo"));
                core::ptr::write_unaligned(dst.add(4).cast::<u16>(), u16::from_le_bytes(*b"t;"));
                6
            }
        }
    }
}

/// Drains a non-zero 64-byte special mask `mask` for `src_base[src_pos..src_pos + 64]`
/// into `dst_base[out_len..]`, returning the new `out_len`.
///
/// # Safety
///
/// - `src_pos + 64 <= src_len` and `src_base` has `src_len` readable bytes.
/// - `dst_base` does not overlap `src_base` and has at least `out_len + BLOCK_SLACK`
///   (`out_len + 400`) writable bytes.
/// - `mask` is non-zero and has bit `k` set iff `src_base[src_pos + k]` is `&`, `<`, `>`, or `"`.
#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
))]
#[inline(always)]
pub(crate) unsafe fn drain_block_64(
    src_base: *const u8,
    src_pos: usize,
    src_len: usize,
    dst_base: *mut u8,
    mut out_len: usize,
    mut mask: u64,
) -> usize {
    // SAFETY: `src_pos + 64 <= src_len`.
    let block_src = unsafe { src_base.add(src_pos) };
    let mut consumed = 0usize;
    while mask != 0 {
        let bit = mask.trailing_zeros() as usize;
        let run_len = bit - consumed;
        if run_len <= 8 && src_pos + consumed + 8 <= src_len {
            // SAFETY: `src_pos + consumed + 8 <= src_len`, and
            // `out_len + 8 <= block_out_start + 6 * 63 + 8 = block_out_start + 386 <= block_out_start + 400`.
            unsafe {
                let w = core::ptr::read_unaligned(block_src.add(consumed).cast::<u64>());
                core::ptr::write_unaligned(dst_base.add(out_len).cast::<u64>(), w);
            }
        } else if run_len > 0 {
            // SAFETY: `consumed + run_len == bit < 64`, and
            // `out_len + run_len <= block_out_start + 378 <= block_out_start + 400`.
            unsafe {
                copy_clean_run_exact(block_src.add(consumed), dst_base.add(out_len), run_len);
            }
        }
        out_len += run_len;

        // SAFETY: `bit < 64` and `src_pos + 64 <= src_len`.
        let ch = unsafe { *block_src.add(bit) };
        let (ent_word, ent_len) = ENTITIES_LE[((ch.wrapping_sub(b'"')) >> 2) as usize & 3];
        // SAFETY: `out_len <= block_out_start + 378`, so `out_len + 8 <= block_out_start + 386 <= block_out_start + 400`.
        unsafe {
            core::ptr::write_unaligned(dst_base.add(out_len).cast::<u64>(), ent_word);
        }
        out_len += ent_len;
        consumed = bit + 1;
        mask &= mask - 1;
    }

    let rem = 64 - consumed;
    if rem > 0 {
        if rem <= 8 && src_pos + consumed + 8 <= src_len {
            // SAFETY: `src_pos + consumed + 8 <= src_len`, and
            // `out_len + 8 <= block_out_start + 386 <= block_out_start + 400`.
            unsafe {
                let w = core::ptr::read_unaligned(block_src.add(consumed).cast::<u64>());
                core::ptr::write_unaligned(dst_base.add(out_len).cast::<u64>(), w);
            }
        } else {
            // SAFETY: `consumed + rem == 64`, and
            // `out_len + rem <= block_out_start + 384 <= block_out_start + 400`.
            unsafe {
                copy_clean_run_exact(block_src.add(consumed), dst_base.add(out_len), rem);
            }
        }
        out_len += rem;
    }
    out_len
}

/// Drains a trailing `< 64`-byte tail using exact-width copies and
/// exact-width entity writes (zero overread, zero overstore).
///
/// # Safety
///
/// - `1 <= tail_len < 64` and `tail_src` has `tail_len` readable bytes.
/// - `mask` has bits `tail_len..64` cleared and bit `k < tail_len` set iff
///   `tail_src[k]` is `&`, `<`, `>`, or `"`.
/// - `dst_base` does not overlap `tail_src` and has at least
///   `out_len + tail_len + 5 * mask.count_ones() as usize` writable bytes.
#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128"),
    )
))]
#[inline(always)]
pub(crate) unsafe fn drain_tail_exact(
    tail_src: *const u8,
    tail_len: usize,
    dst_base: *mut u8,
    mut out_len: usize,
    mut mask: u64,
) -> usize {
    debug_assert!(tail_len > 0 && tail_len < 64);
    if mask == 0 {
        // SAFETY: `tail_len` readable at `tail_src` and writable at `dst_base.add(out_len)`.
        unsafe {
            copy_clean_run_exact(tail_src, dst_base.add(out_len), tail_len);
        }
        return out_len + tail_len;
    }
    let mut consumed = 0usize;
    while mask != 0 {
        let bit = mask.trailing_zeros() as usize;
        let run_len = bit - consumed;
        if run_len > 0 {
            // SAFETY: `consumed + run_len == bit < tail_len`; space reserved.
            unsafe {
                copy_clean_run_exact(tail_src.add(consumed), dst_base.add(out_len), run_len);
            }
            out_len += run_len;
        }
        // SAFETY: `bit < tail_len`.
        let ch = unsafe { *tail_src.add(bit) };
        // SAFETY: space for the exact entity width was reserved in `tail_need`.
        out_len += unsafe { write_entity_exact(dst_base.add(out_len), ch) };
        consumed = bit + 1;
        mask &= mask - 1;
    }
    let rem = tail_len - consumed;
    if rem > 0 {
        // SAFETY: `consumed + rem == tail_len`; space reserved.
        unsafe {
            copy_clean_run_exact(tail_src.add(consumed), dst_base.add(out_len), rem);
        }
        out_len += rem;
    }
    out_len
}

/// Pure-safe, endian-independent scalar fallback and reference oracle for
/// [`crate::escape_html_into`].
#[cfg(any(
    all(
        test,
        target_arch = "x86_64",
        target_feature = "sse2",
        target_endian = "little"
    ),
    not(all(
        target_endian = "little",
        any(
            all(target_arch = "x86_64", target_feature = "sse2"),
            all(target_arch = "aarch64", target_feature = "neon"),
            all(target_arch = "wasm32", target_feature = "simd128"),
        )
    ))
))]
pub(crate) fn escape_html_into_scalar(src: &str, out: &mut String) {
    let bytes = src.as_bytes();
    out.reserve(bytes.len());
    let mut copied = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let ent = match bytes[i] {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            _ => {
                i += 1;
                continue;
            }
        };
        if i > copied {
            out.push_str(&src[copied..i]);
        }
        out.push_str(ent);
        i += 1;
        copied = i;
    }
    if copied < bytes.len() {
        out.push_str(&src[copied..]);
    }
}
