//! Portable WebAssembly `simd128` vector scans and 64-byte Stage-1
//! classifiers (guarded by `target_arch = "wasm32"`,
//! `target_feature = "simd128"`, and `target_endian = "little"`).
//!
//! Uses bounds-free pointer loops, carry-safe `i8x16_shuffle` lookahead,
//! unified 8-bit `u8x16_swizzle` classification, and zero-`memcpy`
//! overlapping tails.

#[cfg(feature = "alloc")]
use core::arch::wasm32::v128_store;
use core::arch::wasm32::{
    i8x16_shuffle, u8x16_bitmask, u8x16_eq, u8x16_shr, u8x16_splat, u8x16_swizzle, v128, v128_and,
    v128_load, v128_or,
};

use crate::{
    CM_LINE_STOP_SET, UNIFIED_HI, UNIFIED_LO, UNIFIED_MASK_HTML, UNIFIED_MASK_STOP,
    find_table_cell_end_scalar, find_table_pipe_scalar, swar,
};

/// # Safety
///
/// `ptr` must point to at least 16 readable bytes.
#[inline(always)]
unsafe fn load_ptr(ptr: *const u8) -> v128 {
    // SAFETY: caller guarantees 16 readable bytes at `ptr`; `simd128` is enabled.
    unsafe { v128_load(ptr.cast()) }
}

#[inline(always)]
fn shift_left_1(v: v128, next: v128) -> v128 {
    i8x16_shuffle::<1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16>(v, next)
}

#[inline(always)]
fn line_end_bits(v: v128, nl: v128, cr: v128, zero: v128) -> u64 {
    let m = v128_or(v128_or(u8x16_eq(v, nl), u8x16_eq(v, cr)), u8x16_eq(v, zero));
    u64::from(u8x16_bitmask(m))
}

#[inline(always)]
fn html_special_bits(
    v: v128,
    mask_qamp: v128,
    cmp_qamp: v128,
    mask_ang: v128,
    cmp_ang: v128,
) -> u64 {
    let qa = u8x16_eq(v128_and(v, mask_qamp), cmp_qamp);
    let ang = u8x16_eq(v128_and(v, mask_ang), cmp_ang);
    u64::from(u8x16_bitmask(v128_or(qa, ang)))
}

#[inline(always)]
fn set_bits(v: v128, low: v128, high: v128, nibble: v128, zero: v128) -> u64 {
    let lo = v128_and(v, nibble);
    let hi = u8x16_shr(v, 4);
    let by_lo = u8x16_swizzle(low, lo);
    let by_hi = u8x16_swizzle(high, hi);
    let miss = u8x16_eq(v128_and(by_lo, by_hi), zero);
    u64::from(!u8x16_bitmask(miss))
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn classify_3_masks_16(
    v: v128,
    u_lo: v128,
    u_hi: v128,
    nibble: v128,
    zero: v128,
    mask_stop: v128,
    mask_html: v128,
) -> (u64, u64, u64) {
    let lo = v128_and(v, nibble);
    let hi = u8x16_shr(v, 4);
    let cls = v128_and(u8x16_swizzle(u_lo, lo), u8x16_swizzle(u_hi, hi));
    let l = u64::from(u8x16_bitmask(cls));
    let s = u64::from(!u8x16_bitmask(u8x16_eq(v128_and(cls, mask_stop), zero)));
    let h = u64::from(!u8x16_bitmask(u8x16_eq(v128_and(cls, mask_html), zero)));
    (l, s, h)
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn classify_3_masks_64(
    v0: v128,
    v1: v128,
    v2: v128,
    v3: v128,
    u_lo: v128,
    u_hi: v128,
    nibble: v128,
    zero: v128,
    mask_stop: v128,
    mask_html: v128,
) -> (u64, u64, u64) {
    let (l0, s0, h0) = classify_3_masks_16(v0, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
    let (l1, s1, h1) = classify_3_masks_16(v1, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
    let (l2, s2, h2) = classify_3_masks_16(v2, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
    let (l3, s3, h3) = classify_3_masks_16(v3, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
    (
        l0 | (l1 << 16) | (l2 << 32) | (l3 << 48),
        s0 | (s1 << 16) | (s2 << 32) | (s3 << 48),
        h0 | (h1 << 16) | (h2 << 32) | (h3 << 48),
    )
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn gfm_extra_bits(
    v: v128,
    v_next: v128,
    ch_at: v128,
    ch_tilde: v128,
    ch_w: v128,
    ch_colon: v128,
    ch_slash: v128,
) -> u64 {
    let at_or_tilde = v128_or(u8x16_eq(v, ch_at), u8x16_eq(v, ch_tilde));
    let ww = v128_and(u8x16_eq(v, ch_w), u8x16_eq(v_next, ch_w));
    let cs = v128_and(u8x16_eq(v, ch_colon), u8x16_eq(v_next, ch_slash));
    u64::from(u8x16_bitmask(v128_or(at_or_tilde, v128_or(ww, cs))))
}

#[inline]
pub(crate) fn find_line_end(bytes: &[u8], from: usize) -> usize {
    let nl = u8x16_splat(b'\n');
    let cr = u8x16_splat(b'\r');
    let zero = u8x16_splat(0);
    crate::search_ptr!(bytes, from, 0, ptr => {
        // SAFETY: `search_ptr!` guarantees 16 readable bytes at `ptr`.
        let v = unsafe { load_ptr(ptr) };
        line_end_bits(v, nl, cr, zero)
    })
}

#[inline]
pub(crate) fn find_html_special(bytes: &[u8], from: usize) -> usize {
    let mask_qamp = u8x16_splat(!0x04);
    let cmp_qamp = u8x16_splat(b'"');
    let mask_ang = u8x16_splat(!0x02);
    let cmp_ang = u8x16_splat(b'<');
    crate::search_ptr!(bytes, from, 0, ptr => {
        // SAFETY: `search_ptr!` guarantees 16 readable bytes at `ptr`.
        let v = unsafe { load_ptr(ptr) };
        html_special_bits(v, mask_qamp, cmp_qamp, mask_ang, cmp_ang)
    })
}

#[inline]
pub(crate) fn find_in_set(low: &[u8; 16], high: &[u8; 16], bytes: &[u8], from: usize) -> usize {
    // SAFETY: `low` and `high` are 16 readable bytes.
    let (low_v, high_v) = unsafe { (load_ptr(low.as_ptr()), load_ptr(high.as_ptr())) };
    let nibble = u8x16_splat(0x0F);
    let zero = u8x16_splat(0);
    crate::search_ptr!(bytes, from, 0, ptr => {
        // SAFETY: `search_ptr!` guarantees 16 readable bytes at `ptr`.
        let v = unsafe { load_ptr(ptr) };
        set_bits(v, low_v, high_v, nibble, zero)
    })
}

pub(crate) fn classify_tile_64(
    bytes: &[u8],
    out_line: &mut [u64],
    out_stop: &mut [u64],
    out_html: &mut [u64],
    out_gfm: &mut [u64],
    gfm: bool,
) -> usize {
    let len = bytes.len();
    let blocks = len
        .div_ceil(64)
        .min(out_line.len())
        .min(out_stop.len())
        .min(out_html.len())
        .min(out_gfm.len());
    if blocks == 0 {
        return 0;
    }

    // SAFETY: static tables are 16 bytes long.
    let (u_lo, u_hi) = unsafe { (load_ptr(UNIFIED_LO.as_ptr()), load_ptr(UNIFIED_HI.as_ptr())) };
    let nibble = u8x16_splat(0x0F);
    let zero = u8x16_splat(0);
    let mask_stop = u8x16_splat(UNIFIED_MASK_STOP);
    let mask_html = u8x16_splat(UNIFIED_MASK_HTML);

    let full_blocks = blocks.min(len / 64);
    let src_base = bytes.as_ptr();
    let dst_line = out_line.as_mut_ptr();
    let dst_stop = out_stop.as_mut_ptr();
    let dst_html = out_html.as_mut_ptr();
    let dst_gfm = out_gfm.as_mut_ptr();

    if !gfm {
        for b in 0..full_blocks {
            // SAFETY: `b < full_blocks` guarantees `b * 64 + 64 <= len` and `b < out_*.len()`.
            unsafe {
                let p = src_base.add(b * 64);
                let (l, s, h) = classify_3_masks_64(
                    load_ptr(p),
                    load_ptr(p.add(16)),
                    load_ptr(p.add(32)),
                    load_ptr(p.add(48)),
                    u_lo,
                    u_hi,
                    nibble,
                    zero,
                    mask_stop,
                    mask_html,
                );
                *dst_line.add(b) = l;
                *dst_stop.add(b) = s;
                *dst_html.add(b) = h;
                *dst_gfm.add(b) = 0;
            }
        }
        if full_blocks < blocks {
            let rem = len - full_blocks * 64;
            let (l, s, h) = if len >= 64 {
                let shift = 64 - rem;
                // SAFETY: `len >= 64`.
                let (l, s, h) = unsafe {
                    let p = src_base.add(len - 64);
                    classify_3_masks_64(
                        load_ptr(p),
                        load_ptr(p.add(16)),
                        load_ptr(p.add(32)),
                        load_ptr(p.add(48)),
                        u_lo,
                        u_hi,
                        nibble,
                        zero,
                        mask_stop,
                        mask_html,
                    )
                };
                (l >> shift, s >> shift, h >> shift)
            } else if len >= 16 {
                let mut l = 0u64;
                let mut s = 0u64;
                let mut h = 0u64;
                let mut off = 0usize;
                while off + 16 <= len {
                    // SAFETY: `off + 16 <= len`.
                    let v = unsafe { load_ptr(src_base.add(off)) };
                    let (ll, ss, hh) =
                        classify_3_masks_16(v, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
                    l |= ll << off;
                    s |= ss << off;
                    h |= hh << off;
                    off += 16;
                }
                if off < len {
                    let shift = 16 - (len - off);
                    // SAFETY: `len >= 16`.
                    let v = unsafe { load_ptr(src_base.add(len - 16)) };
                    let (ll, ss, hh) =
                        classify_3_masks_16(v, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
                    l |= (ll >> shift) << off;
                    s |= (ss >> shift) << off;
                    h |= (hh >> shift) << off;
                }
                (l, s, h)
            } else {
                let (l, s, h, _) = swar::four_masks_short(bytes, false);
                (l, s, h)
            };
            // SAFETY: `full_blocks < blocks <= out_*.len()`.
            unsafe {
                *dst_line.add(full_blocks) = l;
                *dst_stop.add(full_blocks) = s;
                *dst_html.add(full_blocks) = h;
                *dst_gfm.add(full_blocks) = 0;
            }
        }
        return blocks;
    }

    let ch_at = u8x16_splat(b'@');
    let ch_tilde = u8x16_splat(b'~');
    let ch_w = u8x16_splat(b'w');
    let ch_colon = u8x16_splat(b':');
    let ch_slash = u8x16_splat(b'/');

    let fast_blocks = blocks.min(len.saturating_sub(16) / 64);
    if fast_blocks > 0 {
        // SAFETY: `fast_blocks > 0` implies `len >= 80 >= 16`.
        let mut v0 = unsafe { load_ptr(src_base) };
        for b in 0..fast_blocks {
            // SAFETY: `b < fast_blocks` guarantees `(b + 1) * 64 + 16 <= len` and `b < out_*.len()`.
            unsafe {
                let p = src_base.add(b * 64);
                let v1 = load_ptr(p.add(16));
                let v2 = load_ptr(p.add(32));
                let v3 = load_ptr(p.add(48));
                let v_next0 = load_ptr(p.add(64));

                let (l, s, h) = classify_3_masks_64(
                    v0, v1, v2, v3, u_lo, u_hi, nibble, zero, mask_stop, mask_html,
                );
                let g = gfm_extra_bits(
                    v0,
                    shift_left_1(v0, v1),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                ) | (gfm_extra_bits(
                    v1,
                    shift_left_1(v1, v2),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                ) << 16)
                    | (gfm_extra_bits(
                        v2,
                        shift_left_1(v2, v3),
                        ch_at,
                        ch_tilde,
                        ch_w,
                        ch_colon,
                        ch_slash,
                    ) << 32)
                    | (gfm_extra_bits(
                        v3,
                        shift_left_1(v3, v_next0),
                        ch_at,
                        ch_tilde,
                        ch_w,
                        ch_colon,
                        ch_slash,
                    ) << 48);

                *dst_line.add(b) = l;
                *dst_stop.add(b) = s;
                *dst_html.add(b) = h;
                *dst_gfm.add(b) = g;
                v0 = v_next0;
            }
        }
    }

    for b in fast_blocks..full_blocks {
        let base = b * 64;
        // SAFETY: `b < full_blocks` guarantees `base + 64 <= len` and `b < out_*.len()`.
        unsafe {
            let p = src_base.add(base);
            let v0 = load_ptr(p);
            let v1 = load_ptr(p.add(16));
            let v2 = load_ptr(p.add(32));
            let v3 = load_ptr(p.add(48));
            let next_byte = if base + 64 < len {
                *src_base.add(base + 64)
            } else {
                b'a'
            };

            let (l, s, h) = classify_3_masks_64(
                v0, v1, v2, v3, u_lo, u_hi, nibble, zero, mask_stop, mask_html,
            );
            let g = gfm_extra_bits(
                v0,
                shift_left_1(v0, v1),
                ch_at,
                ch_tilde,
                ch_w,
                ch_colon,
                ch_slash,
            ) | (gfm_extra_bits(
                v1,
                shift_left_1(v1, v2),
                ch_at,
                ch_tilde,
                ch_w,
                ch_colon,
                ch_slash,
            ) << 16)
                | (gfm_extra_bits(
                    v2,
                    shift_left_1(v2, v3),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                ) << 32)
                | (gfm_extra_bits(
                    v3,
                    shift_left_1(v3, u8x16_splat(next_byte)),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                ) << 48);

            *dst_line.add(b) = l;
            *dst_stop.add(b) = s;
            *dst_html.add(b) = h;
            *dst_gfm.add(b) = g;
        }
    }

    if full_blocks < blocks {
        let rem = len - full_blocks * 64;
        let (l, s, h, g) = if len >= 64 {
            let shift = 64 - rem;
            // SAFETY: `len >= 64`.
            unsafe {
                let p = src_base.add(len - 64);
                let v0 = load_ptr(p);
                let v1 = load_ptr(p.add(16));
                let v2 = load_ptr(p.add(32));
                let v3 = load_ptr(p.add(48));
                let (l, s, h) = classify_3_masks_64(
                    v0, v1, v2, v3, u_lo, u_hi, nibble, zero, mask_stop, mask_html,
                );
                let g = gfm_extra_bits(
                    v0,
                    shift_left_1(v0, v1),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                ) | (gfm_extra_bits(
                    v1,
                    shift_left_1(v1, v2),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                ) << 16)
                    | (gfm_extra_bits(
                        v2,
                        shift_left_1(v2, v3),
                        ch_at,
                        ch_tilde,
                        ch_w,
                        ch_colon,
                        ch_slash,
                    ) << 32)
                    | (gfm_extra_bits(
                        v3,
                        shift_left_1(v3, u8x16_splat(b'a')),
                        ch_at,
                        ch_tilde,
                        ch_w,
                        ch_colon,
                        ch_slash,
                    ) << 48);
                (l >> shift, s >> shift, h >> shift, g >> shift)
            }
        } else if len >= 16 {
            let mut l = 0u64;
            let mut s = 0u64;
            let mut h = 0u64;
            let mut g = 0u64;
            let mut off = 0usize;
            while off + 16 <= len {
                // SAFETY: `off + 16 <= len`.
                unsafe {
                    let v = load_ptr(src_base.add(off));
                    let next_byte = if off + 16 < len {
                        *src_base.add(off + 16)
                    } else {
                        b'a'
                    };
                    let (ll, ss, hh) =
                        classify_3_masks_16(v, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
                    let gg = gfm_extra_bits(
                        v,
                        shift_left_1(v, u8x16_splat(next_byte)),
                        ch_at,
                        ch_tilde,
                        ch_w,
                        ch_colon,
                        ch_slash,
                    );
                    l |= ll << off;
                    s |= ss << off;
                    h |= hh << off;
                    g |= gg << off;
                }
                off += 16;
            }
            if off < len {
                let shift = 16 - (len - off);
                // SAFETY: `len >= 16`.
                unsafe {
                    let v = load_ptr(src_base.add(len - 16));
                    let (ll, ss, hh) =
                        classify_3_masks_16(v, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
                    let gg = gfm_extra_bits(
                        v,
                        shift_left_1(v, u8x16_splat(b'a')),
                        ch_at,
                        ch_tilde,
                        ch_w,
                        ch_colon,
                        ch_slash,
                    );
                    l |= (ll >> shift) << off;
                    s |= (ss >> shift) << off;
                    h |= (hh >> shift) << off;
                    g |= (gg >> shift) << off;
                }
            }
            (l, s, h, g)
        } else {
            swar::four_masks_short(bytes, true)
        };
        // SAFETY: `full_blocks < blocks <= out_*.len()`.
        unsafe {
            *dst_line.add(full_blocks) = l;
            *dst_stop.add(full_blocks) = s;
            *dst_html.add(full_blocks) = h;
            *dst_gfm.add(full_blocks) = g;
        }
    }

    blocks
}

pub(crate) fn classify_line_and_stop(
    bytes: &[u8],
    out_line: &mut [u64],
    out_stop: &mut [u64],
) -> usize {
    let len = bytes.len();
    let blocks = len.div_ceil(64).min(out_line.len()).min(out_stop.len());
    if blocks == 0 {
        return 0;
    }
    let full_blocks = blocks.min(len / 64);

    let nl = u8x16_splat(b'\n');
    let cr = u8x16_splat(b'\r');
    let zero = u8x16_splat(0);
    let nibble = u8x16_splat(0x0F);
    // SAFETY: static tables are 16 bytes long.
    let (stop_lo, stop_hi) = unsafe {
        (
            load_ptr(CM_LINE_STOP_SET.low.as_ptr()),
            load_ptr(CM_LINE_STOP_SET.high.as_ptr()),
        )
    };

    let src_base = bytes.as_ptr();
    let dst_line = out_line.as_mut_ptr();
    let dst_stop = out_stop.as_mut_ptr();

    for b in 0..full_blocks {
        // SAFETY: `b < full_blocks` guarantees `b * 64 + 64 <= len` and `b < out_*.len()`.
        unsafe {
            let p = src_base.add(b * 64);
            let v0 = load_ptr(p);
            let v1 = load_ptr(p.add(16));
            let v2 = load_ptr(p.add(32));
            let v3 = load_ptr(p.add(48));
            *dst_line.add(b) = line_end_bits(v0, nl, cr, zero)
                | (line_end_bits(v1, nl, cr, zero) << 16)
                | (line_end_bits(v2, nl, cr, zero) << 32)
                | (line_end_bits(v3, nl, cr, zero) << 48);
            *dst_stop.add(b) = set_bits(v0, stop_lo, stop_hi, nibble, zero)
                | (set_bits(v1, stop_lo, stop_hi, nibble, zero) << 16)
                | (set_bits(v2, stop_lo, stop_hi, nibble, zero) << 32)
                | (set_bits(v3, stop_lo, stop_hi, nibble, zero) << 48);
        }
    }

    if full_blocks < blocks {
        let rem = len - full_blocks * 64;
        let (l, s) = if len >= 64 {
            let shift = 64 - rem;
            // SAFETY: `len >= 64`.
            unsafe {
                let p = src_base.add(len - 64);
                let v0 = load_ptr(p);
                let v1 = load_ptr(p.add(16));
                let v2 = load_ptr(p.add(32));
                let v3 = load_ptr(p.add(48));
                let l = line_end_bits(v0, nl, cr, zero)
                    | (line_end_bits(v1, nl, cr, zero) << 16)
                    | (line_end_bits(v2, nl, cr, zero) << 32)
                    | (line_end_bits(v3, nl, cr, zero) << 48);
                let s = set_bits(v0, stop_lo, stop_hi, nibble, zero)
                    | (set_bits(v1, stop_lo, stop_hi, nibble, zero) << 16)
                    | (set_bits(v2, stop_lo, stop_hi, nibble, zero) << 32)
                    | (set_bits(v3, stop_lo, stop_hi, nibble, zero) << 48);
                (l >> shift, s >> shift)
            }
        } else if len >= 16 {
            let mut l = 0u64;
            let mut s = 0u64;
            let mut off = 0usize;
            while off + 16 <= len {
                // SAFETY: `off + 16 <= len`.
                let v = unsafe { load_ptr(src_base.add(off)) };
                l |= line_end_bits(v, nl, cr, zero) << off;
                s |= set_bits(v, stop_lo, stop_hi, nibble, zero) << off;
                off += 16;
            }
            if off < len {
                let shift = 16 - (len - off);
                // SAFETY: `len >= 16`.
                let v = unsafe { load_ptr(src_base.add(len - 16)) };
                l |= (line_end_bits(v, nl, cr, zero) >> shift) << off;
                s |= (set_bits(v, stop_lo, stop_hi, nibble, zero) >> shift) << off;
            }
            (l, s)
        } else {
            swar::line_and_stop_masks_short(bytes)
        };
        // SAFETY: `full_blocks < blocks <= out_*.len()`.
        unsafe {
            *dst_line.add(full_blocks) = l;
            *dst_stop.add(full_blocks) = s;
        }
    }

    blocks
}

pub(crate) fn find_gfm_autolink_bigram(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    if from >= len || len - from < 2 {
        return len;
    }

    let ch_w = u8x16_splat(b'w');
    let ch_colon = u8x16_splat(b':');
    let ch_slash = u8x16_splat(b'/');
    let ch_pad = u8x16_splat(b'a');

    let src_base = bytes.as_ptr();
    let mut at = from;
    if len - at >= 16 {
        // SAFETY: `len - at >= 16`.
        let mut cur = unsafe { load_ptr(src_base.add(at)) };
        while len - at >= 32 {
            // SAFETY: `len - at >= 32`.
            let next = unsafe { load_ptr(src_base.add(at + 16)) };
            let shifted = shift_left_1(cur, next);
            let ww = v128_and(u8x16_eq(cur, ch_w), u8x16_eq(shifted, ch_w));
            let cs = v128_and(u8x16_eq(cur, ch_colon), u8x16_eq(shifted, ch_slash));
            let mask = u64::from(u8x16_bitmask(v128_or(ww, cs)));
            if mask != 0 {
                return at + mask.trailing_zeros() as usize;
            }
            cur = next;
            at += 16;
        }
        let tail_next = if at + 16 < len {
            // SAFETY: `at + 16 < len`.
            u8x16_splat(unsafe { *src_base.add(at + 16) })
        } else {
            ch_pad
        };
        let shifted = shift_left_1(cur, tail_next);
        let ww = v128_and(u8x16_eq(cur, ch_w), u8x16_eq(shifted, ch_w));
        let cs = v128_and(u8x16_eq(cur, ch_colon), u8x16_eq(shifted, ch_slash));
        let mask = u64::from(u8x16_bitmask(v128_or(ww, cs)));
        if mask != 0 {
            return at + mask.trailing_zeros() as usize;
        }
        at += 16;
    }

    if at + 1 < len {
        let tail = len - 16;
        // SAFETY: `len >= 16`.
        let v = unsafe { load_ptr(src_base.add(tail)) };
        let shifted = shift_left_1(v, ch_pad);
        let ww = v128_and(u8x16_eq(v, ch_w), u8x16_eq(shifted, ch_w));
        let cs = v128_and(u8x16_eq(v, ch_colon), u8x16_eq(shifted, ch_slash));
        let mask = u64::from(u8x16_bitmask(v128_or(ww, cs))) >> (at - tail);
        if mask != 0 {
            return at + mask.trailing_zeros() as usize;
        }
    }

    len
}

pub(crate) fn find_table_pipe(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    let ch_pipe = u8x16_splat(b'|');
    let ch_bs = u8x16_splat(b'\\');
    let src_base = bytes.as_ptr();
    let mut at = from;
    let mut carry = 0u64;

    while len - at >= 64 {
        // SAFETY: `at + 64 <= len`.
        let (pipe, bs) = unsafe {
            let p = src_base.add(at);
            let v0 = load_ptr(p);
            let v1 = load_ptr(p.add(16));
            let v2 = load_ptr(p.add(32));
            let v3 = load_ptr(p.add(48));
            let pipe = u64::from(u8x16_bitmask(u8x16_eq(v0, ch_pipe)))
                | (u64::from(u8x16_bitmask(u8x16_eq(v1, ch_pipe))) << 16)
                | (u64::from(u8x16_bitmask(u8x16_eq(v2, ch_pipe))) << 32)
                | (u64::from(u8x16_bitmask(u8x16_eq(v3, ch_pipe))) << 48);
            let bs = u64::from(u8x16_bitmask(u8x16_eq(v0, ch_bs)))
                | (u64::from(u8x16_bitmask(u8x16_eq(v1, ch_bs))) << 16)
                | (u64::from(u8x16_bitmask(u8x16_eq(v2, ch_bs))) << 32)
                | (u64::from(u8x16_bitmask(u8x16_eq(v3, ch_bs))) << 48);
            (pipe, bs)
        };
        let prev_bs = (bs << 1) | carry;
        let unescaped = pipe & !prev_bs;
        if unescaped != 0 {
            return at + unescaped.trailing_zeros() as usize;
        }
        carry = bs >> 63;
        at += 64;
    }

    while len - at >= 16 {
        // SAFETY: `at + 16 <= len`.
        let v = unsafe { load_ptr(src_base.add(at)) };
        let pipe = u64::from(u8x16_bitmask(u8x16_eq(v, ch_pipe)));
        let bs = u64::from(u8x16_bitmask(u8x16_eq(v, ch_bs)));
        let prev_bs = (bs << 1) | carry;
        let unescaped = pipe & !prev_bs;
        if unescaped != 0 {
            return at + unescaped.trailing_zeros() as usize;
        }
        carry = (bs >> 15) & 1;
        at += 16;
    }

    find_table_pipe_scalar(bytes, at, carry != 0)
}

pub(crate) fn find_table_cell_end(bytes: &[u8], from: usize) -> (usize, bool) {
    let len = bytes.len();
    let ch_pipe = u8x16_splat(b'|');
    let ch_bs = u8x16_splat(b'\\');
    let ch_nl = u8x16_splat(b'\n');
    let src_base = bytes.as_ptr();
    let mut at = from;
    let mut carry = 0u64;
    let mut saw_escaped = false;

    while len - at >= 64 {
        // SAFETY: `at + 64 <= len`.
        let (pipe, bs, nl) = unsafe {
            let p = src_base.add(at);
            let v0 = load_ptr(p);
            let v1 = load_ptr(p.add(16));
            let v2 = load_ptr(p.add(32));
            let v3 = load_ptr(p.add(48));
            let pipe = u64::from(u8x16_bitmask(u8x16_eq(v0, ch_pipe)))
                | (u64::from(u8x16_bitmask(u8x16_eq(v1, ch_pipe))) << 16)
                | (u64::from(u8x16_bitmask(u8x16_eq(v2, ch_pipe))) << 32)
                | (u64::from(u8x16_bitmask(u8x16_eq(v3, ch_pipe))) << 48);
            let bs = u64::from(u8x16_bitmask(u8x16_eq(v0, ch_bs)))
                | (u64::from(u8x16_bitmask(u8x16_eq(v1, ch_bs))) << 16)
                | (u64::from(u8x16_bitmask(u8x16_eq(v2, ch_bs))) << 32)
                | (u64::from(u8x16_bitmask(u8x16_eq(v3, ch_bs))) << 48);
            let nl = u64::from(u8x16_bitmask(u8x16_eq(v0, ch_nl)))
                | (u64::from(u8x16_bitmask(u8x16_eq(v1, ch_nl))) << 16)
                | (u64::from(u8x16_bitmask(u8x16_eq(v2, ch_nl))) << 32)
                | (u64::from(u8x16_bitmask(u8x16_eq(v3, ch_nl))) << 48);
            (pipe, bs, nl)
        };
        let prev_bs = (bs << 1) | carry;
        let escaped = prev_bs & pipe;
        let stop = nl | (pipe & !prev_bs);
        if stop != 0 {
            let before_stop = (stop & stop.wrapping_neg()) - 1;
            saw_escaped |= (escaped & before_stop) != 0;
            return (at + stop.trailing_zeros() as usize, saw_escaped);
        }
        saw_escaped |= escaped != 0;
        carry = bs >> 63;
        at += 64;
    }

    while len - at >= 16 {
        // SAFETY: `at + 16 <= len`.
        let v = unsafe { load_ptr(src_base.add(at)) };
        let pipe = u64::from(u8x16_bitmask(u8x16_eq(v, ch_pipe)));
        let bs = u64::from(u8x16_bitmask(u8x16_eq(v, ch_bs)));
        let nl = u64::from(u8x16_bitmask(u8x16_eq(v, ch_nl)));
        let prev_bs = (bs << 1) | carry;
        let escaped = prev_bs & pipe;
        let stop = nl | (pipe & !prev_bs);
        if stop != 0 {
            let before_stop = (stop & stop.wrapping_neg()) - 1;
            saw_escaped |= (escaped & before_stop) != 0;
            return (at + stop.trailing_zeros() as usize, saw_escaped);
        }
        saw_escaped |= escaped != 0;
        carry = (bs >> 15) & 1;
        at += 16;
    }

    find_table_cell_end_scalar(bytes, at, carry != 0, saw_escaped)
}

pub(crate) fn html_special_masks(bytes: &[u8], out: &mut [u64]) -> usize {
    let len = bytes.len();
    let blocks = len.div_ceil(64).min(out.len());
    if blocks == 0 {
        return 0;
    }
    let full_blocks = blocks.min(len / 64);

    let mask_qamp = u8x16_splat(!0x04);
    let cmp_qamp = u8x16_splat(b'"');
    let mask_ang = u8x16_splat(!0x02);
    let cmp_ang = u8x16_splat(b'<');
    let src_base = bytes.as_ptr();
    let dst_base = out.as_mut_ptr();

    for b in 0..full_blocks {
        // SAFETY: `b < full_blocks` guarantees `b * 64 + 64 <= len` and `b < out.len()`.
        unsafe {
            let p = src_base.add(b * 64);
            *dst_base.add(b) =
                html_special_bits(load_ptr(p), mask_qamp, cmp_qamp, mask_ang, cmp_ang)
                    | (html_special_bits(
                        load_ptr(p.add(16)),
                        mask_qamp,
                        cmp_qamp,
                        mask_ang,
                        cmp_ang,
                    ) << 16)
                    | (html_special_bits(
                        load_ptr(p.add(32)),
                        mask_qamp,
                        cmp_qamp,
                        mask_ang,
                        cmp_ang,
                    ) << 32)
                    | (html_special_bits(
                        load_ptr(p.add(48)),
                        mask_qamp,
                        cmp_qamp,
                        mask_ang,
                        cmp_ang,
                    ) << 48);
        }
    }

    if full_blocks < blocks {
        let rem = len - full_blocks * 64;
        let mask = if len >= 64 {
            let shift = 64 - rem;
            // SAFETY: `len >= 64`.
            unsafe {
                let p = src_base.add(len - 64);
                let raw = html_special_bits(load_ptr(p), mask_qamp, cmp_qamp, mask_ang, cmp_ang)
                    | (html_special_bits(
                        load_ptr(p.add(16)),
                        mask_qamp,
                        cmp_qamp,
                        mask_ang,
                        cmp_ang,
                    ) << 16)
                    | (html_special_bits(
                        load_ptr(p.add(32)),
                        mask_qamp,
                        cmp_qamp,
                        mask_ang,
                        cmp_ang,
                    ) << 32)
                    | (html_special_bits(
                        load_ptr(p.add(48)),
                        mask_qamp,
                        cmp_qamp,
                        mask_ang,
                        cmp_ang,
                    ) << 48);
                raw >> shift
            }
        } else if len >= 16 {
            let mut m = 0u64;
            let mut off = 0usize;
            while off + 16 <= len {
                // SAFETY: `off + 16 <= len`.
                let v = unsafe { load_ptr(src_base.add(off)) };
                m |= html_special_bits(v, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << off;
                off += 16;
            }
            if off < len {
                let shift = 16 - (len - off);
                // SAFETY: `len >= 16`.
                let v = unsafe { load_ptr(src_base.add(len - 16)) };
                m |= (html_special_bits(v, mask_qamp, cmp_qamp, mask_ang, cmp_ang) >> shift) << off;
            }
            m
        } else {
            swar::html_special_mask_short(bytes)
        };
        // SAFETY: `full_blocks < blocks <= out.len()`.
        unsafe {
            *dst_base.add(full_blocks) = mask;
        }
    }

    blocks
}

pub(crate) fn table_pipe_masks(
    bytes: &[u8],
    out_unescaped_pipe: &mut [u64],
    out_has_escaped: &mut bool,
) -> usize {
    let len = bytes.len();
    let blocks = len.div_ceil(64).min(out_unescaped_pipe.len());
    if blocks == 0 {
        *out_has_escaped = false;
        return 0;
    }
    let full_blocks = blocks.min(len / 64);

    let ch_pipe = u8x16_splat(b'|');
    let ch_bs = u8x16_splat(b'\\');
    let src_base = bytes.as_ptr();
    let dst_base = out_unescaped_pipe.as_mut_ptr();
    let mut carry = 0u64;
    let mut any_escaped = 0u64;

    for b in 0..full_blocks {
        // SAFETY: `b < full_blocks` guarantees `b * 64 + 64 <= len` and `b < out.len()`.
        let (pipe, bs) = unsafe {
            let p = src_base.add(b * 64);
            let v0 = load_ptr(p);
            let v1 = load_ptr(p.add(16));
            let v2 = load_ptr(p.add(32));
            let v3 = load_ptr(p.add(48));
            let pipe = u64::from(u8x16_bitmask(u8x16_eq(v0, ch_pipe)))
                | (u64::from(u8x16_bitmask(u8x16_eq(v1, ch_pipe))) << 16)
                | (u64::from(u8x16_bitmask(u8x16_eq(v2, ch_pipe))) << 32)
                | (u64::from(u8x16_bitmask(u8x16_eq(v3, ch_pipe))) << 48);
            let bs = u64::from(u8x16_bitmask(u8x16_eq(v0, ch_bs)))
                | (u64::from(u8x16_bitmask(u8x16_eq(v1, ch_bs))) << 16)
                | (u64::from(u8x16_bitmask(u8x16_eq(v2, ch_bs))) << 32)
                | (u64::from(u8x16_bitmask(u8x16_eq(v3, ch_bs))) << 48);
            (pipe, bs)
        };
        let prev_bs = (bs << 1) | carry;
        let escaped = prev_bs & pipe;
        // SAFETY: `b < full_blocks <= out.len()`.
        unsafe {
            *dst_base.add(b) = pipe & !escaped;
        }
        any_escaped |= escaped;
        carry = bs >> 63;
    }

    if full_blocks < blocks {
        let rem = len - full_blocks * 64;
        let (pipe, bs) = if len >= 64 {
            let shift = 64 - rem;
            // SAFETY: `len >= 64`.
            unsafe {
                let p = src_base.add(len - 64);
                let v0 = load_ptr(p);
                let v1 = load_ptr(p.add(16));
                let v2 = load_ptr(p.add(32));
                let v3 = load_ptr(p.add(48));
                let p_raw = u64::from(u8x16_bitmask(u8x16_eq(v0, ch_pipe)))
                    | (u64::from(u8x16_bitmask(u8x16_eq(v1, ch_pipe))) << 16)
                    | (u64::from(u8x16_bitmask(u8x16_eq(v2, ch_pipe))) << 32)
                    | (u64::from(u8x16_bitmask(u8x16_eq(v3, ch_pipe))) << 48);
                let b_raw = u64::from(u8x16_bitmask(u8x16_eq(v0, ch_bs)))
                    | (u64::from(u8x16_bitmask(u8x16_eq(v1, ch_bs))) << 16)
                    | (u64::from(u8x16_bitmask(u8x16_eq(v2, ch_bs))) << 32)
                    | (u64::from(u8x16_bitmask(u8x16_eq(v3, ch_bs))) << 48);
                (p_raw >> shift, b_raw >> shift)
            }
        } else if len >= 16 {
            let mut pipe = 0u64;
            let mut bs = 0u64;
            let mut off = 0usize;
            while off + 16 <= len {
                // SAFETY: `off + 16 <= len`.
                let v = unsafe { load_ptr(src_base.add(off)) };
                pipe |= u64::from(u8x16_bitmask(u8x16_eq(v, ch_pipe))) << off;
                bs |= u64::from(u8x16_bitmask(u8x16_eq(v, ch_bs))) << off;
                off += 16;
            }
            if off < len {
                let shift = 16 - (len - off);
                // SAFETY: `len >= 16`.
                let v = unsafe { load_ptr(src_base.add(len - 16)) };
                pipe |= (u64::from(u8x16_bitmask(u8x16_eq(v, ch_pipe))) >> shift) << off;
                bs |= (u64::from(u8x16_bitmask(u8x16_eq(v, ch_bs))) >> shift) << off;
            }
            (pipe, bs)
        } else {
            swar::pipe_and_bs_masks_short(bytes)
        };
        let prev_bs = (bs << 1) | carry;
        let escaped = prev_bs & pipe;
        // SAFETY: `full_blocks < blocks <= out.len()`.
        unsafe {
            *dst_base.add(full_blocks) = pipe & !escaped;
        }
        any_escaped |= escaped;
    }

    *out_has_escaped = any_escaped != 0;
    blocks
}

#[cfg(feature = "alloc")]
pub(crate) fn escape_html_into(src: &str, out: &mut alloc::string::String) {
    use crate::escape::{BLOCK_SLACK, drain_block_64, drain_tail_exact, grow_utf8_safe};

    let bytes = src.as_bytes();
    let src_len = bytes.len();
    let src_base = bytes.as_ptr();

    let mask_qamp = u8x16_splat(!0x04);
    let cmp_qamp = u8x16_splat(b'"');
    let mask_ang = u8x16_splat(!0x02);
    let cmp_ang = u8x16_splat(b'<');

    // SAFETY: every written byte comes from valid UTF-8 `src` with ASCII
    // specials replaced by ASCII entities, and `set_len` is only ever called
    // on a complete UTF-8 scalar boundary.
    let out_vec = unsafe { out.as_mut_vec() };
    let mut out_len = out_vec.len();
    let mut cap = out_vec.capacity();
    if src_len >= 64 && cap - out_len < src_len {
        out_vec.reserve(src_len.max(BLOCK_SLACK));
        cap = out_vec.capacity();
    }
    let mut dst_base = out_vec.as_mut_ptr();

    let mut src_pos = 0usize;
    while src_pos + 64 <= src_len {
        if cap - out_len < BLOCK_SLACK {
            // SAFETY: `out_vec.len() <= out_len <= cap` and `0..out_len` is a valid UTF-8 prefix.
            (dst_base, cap) = unsafe { grow_utf8_safe(out_vec, out_len, BLOCK_SLACK) };
        }
        // SAFETY: `src_pos + 64 <= src_len` and `out_len + BLOCK_SLACK <= cap`.
        unsafe {
            let p = src_base.add(src_pos);
            let v0 = load_ptr(p);
            let v1 = load_ptr(p.add(16));
            let v2 = load_ptr(p.add(32));
            let v3 = load_ptr(p.add(48));
            let mask = html_special_bits(v0, mask_qamp, cmp_qamp, mask_ang, cmp_ang)
                | (html_special_bits(v1, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 16)
                | (html_special_bits(v2, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 32)
                | (html_special_bits(v3, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 48);
            if mask == 0 {
                let d = dst_base.add(out_len);
                v128_store(d.cast(), v0);
                v128_store(d.add(16).cast(), v1);
                v128_store(d.add(32).cast(), v2);
                v128_store(d.add(48).cast(), v3);
                out_len += 64;
            } else {
                out_len = drain_block_64(src_base, src_pos, src_len, dst_base, out_len, mask);
            }
        }
        src_pos += 64;
    }

    let tail_len = src_len - src_pos;
    if tail_len > 0 {
        let tail_mask = if src_len >= 64 {
            let shift = 64 - tail_len;
            // SAFETY: `src_len >= 64`.
            unsafe {
                let p = src_base.add(src_len - 64);
                let raw = html_special_bits(load_ptr(p), mask_qamp, cmp_qamp, mask_ang, cmp_ang)
                    | (html_special_bits(
                        load_ptr(p.add(16)),
                        mask_qamp,
                        cmp_qamp,
                        mask_ang,
                        cmp_ang,
                    ) << 16)
                    | (html_special_bits(
                        load_ptr(p.add(32)),
                        mask_qamp,
                        cmp_qamp,
                        mask_ang,
                        cmp_ang,
                    ) << 32)
                    | (html_special_bits(
                        load_ptr(p.add(48)),
                        mask_qamp,
                        cmp_qamp,
                        mask_ang,
                        cmp_ang,
                    ) << 48);
                raw >> shift
            }
        } else if tail_len >= 16 {
            let mut m = 0u64;
            let mut off = 0usize;
            while off + 16 <= tail_len {
                // SAFETY: `off + 16 <= tail_len == src_len`.
                let v = unsafe { load_ptr(src_base.add(off)) };
                m |= html_special_bits(v, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << off;
                off += 16;
            }
            if off < tail_len {
                let shift = 16 - (tail_len - off);
                // SAFETY: `tail_len >= 16`.
                let v = unsafe { load_ptr(src_base.add(tail_len - 16)) };
                m |= (html_special_bits(v, mask_qamp, cmp_qamp, mask_ang, cmp_ang) >> shift) << off;
            }
            m
        } else {
            swar::html_special_mask_short(bytes)
        };

        let tail_need = tail_len + (tail_mask.count_ones() as usize) * 5;
        if cap - out_len < tail_need {
            // SAFETY: `out_vec.len() <= out_len <= cap` and `0..out_len` is a valid UTF-8 prefix.
            (dst_base, cap) = unsafe { grow_utf8_safe(out_vec, out_len, tail_need) };
        }
        debug_assert!(cap - out_len >= tail_need);
        // SAFETY: `src_pos + tail_len == src_len` and `out_len + tail_need <= cap`.
        out_len = unsafe {
            drain_tail_exact(
                src_base.add(src_pos),
                tail_len,
                dst_base,
                out_len,
                tail_mask,
            )
        };
    }

    // SAFETY: `0..out_len` is fully initialized and valid UTF-8, and `dst_base` is no longer used.
    unsafe {
        out_vec.set_len(out_len);
    }
}
