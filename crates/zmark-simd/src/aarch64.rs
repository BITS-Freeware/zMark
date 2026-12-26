//! Portable ARMv8.0-A NEON on little-endian AArch64 (guarded by
//! `target_feature = "neon"` and `target_endian = "little"` in `lib.rs`).
//!
//! Uses only baseline 128-bit AdvSIMD instructions (no SVE or SME),
//! bounds-free pointer loops, carry-safe `vextq_u8` lookahead without
//! per-block `fmov`, and zero-`memcpy` overlapping tails.

#[cfg(feature = "alloc")]
use core::arch::aarch64::vst1q_u8;
use core::arch::aarch64::{
    uint8x16_t, vandq_u8, vceqq_u8, vcltzq_s8, vdupq_n_u8, vextq_u8, vget_lane_u64, vgetq_lane_u64,
    vld1q_u8, vorrq_u8, vpaddq_u8, vqtbl1q_u8, vreinterpret_u64_u8, vreinterpretq_s8_u8,
    vreinterpretq_u16_u8, vreinterpretq_u64_u8, vshrn_n_u16, vshrq_n_u8, vtstq_u8,
};

use crate::{
    CM_LINE_STOP_SET, UNIFIED_HI, UNIFIED_LO, UNIFIED_MASK_HTML, UNIFIED_MASK_STOP,
    find_table_cell_end_scalar, find_table_pipe_scalar, swar,
};

const BIT_WEIGHTS: [u8; 16] = [
    0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80,
];

/// # Safety
///
/// `ptr` must point to at least 16 readable bytes.
#[inline(always)]
unsafe fn load_ptr(ptr: *const u8) -> uint8x16_t {
    // SAFETY: caller guarantees 16 readable bytes at `ptr`; NEON is enabled.
    unsafe { vld1q_u8(ptr) }
}

/// Four bits per lane (`0x0` or `0xF`), lane 0 in the low nibble.
#[inline(always)]
fn bits(lanes: uint8x16_t) -> u64 {
    // SAFETY: NEON is enabled on little-endian AArch64.
    unsafe {
        vget_lane_u64::<0>(vreinterpret_u64_u8(vshrn_n_u16::<4>(vreinterpretq_u16_u8(
            lanes,
        ))))
    }
}

/// Compresses one 16-byte `0x00`/`0xFF` mask into bits `0..16` of a `u64`.
#[inline(always)]
fn movemask_16(m: uint8x16_t, bit_mask: uint8x16_t) -> u64 {
    // SAFETY: NEON is enabled on little-endian AArch64.
    unsafe {
        let t = vandq_u8(m, bit_mask);
        let p = vpaddq_u8(t, t);
        let p = vpaddq_u8(p, p);
        let p = vpaddq_u8(p, p);
        vgetq_lane_u64::<0>(vreinterpretq_u64_u8(p)) & 0xFFFF
    }
}

/// Compresses four 16-byte `0x00`/`0xFF` masks into one `u64` (1 bit/byte).
#[inline(always)]
fn movemask_64(
    m0: uint8x16_t,
    m1: uint8x16_t,
    m2: uint8x16_t,
    m3: uint8x16_t,
    bit_mask: uint8x16_t,
) -> u64 {
    // SAFETY: NEON is enabled on little-endian AArch64.
    unsafe {
        let t0 = vandq_u8(m0, bit_mask);
        let t1 = vandq_u8(m1, bit_mask);
        let t2 = vandq_u8(m2, bit_mask);
        let t3 = vandq_u8(m3, bit_mask);
        let s0 = vpaddq_u8(t0, t1);
        let s1 = vpaddq_u8(t2, t3);
        let s0 = vpaddq_u8(s0, s1);
        let s0 = vpaddq_u8(s0, s0);
        vgetq_lane_u64::<0>(vreinterpretq_u64_u8(s0))
    }
}

#[inline(always)]
fn line_end_lanes(v: uint8x16_t, nl: uint8x16_t, cr: uint8x16_t, zero: uint8x16_t) -> uint8x16_t {
    // SAFETY: NEON is enabled.
    unsafe {
        vorrq_u8(
            vorrq_u8(vceqq_u8(v, nl), vceqq_u8(v, cr)),
            vceqq_u8(v, zero),
        )
    }
}

#[inline(always)]
fn html_special_lanes(
    v: uint8x16_t,
    mask_qamp: uint8x16_t,
    cmp_qamp: uint8x16_t,
    mask_ang: uint8x16_t,
    cmp_ang: uint8x16_t,
) -> uint8x16_t {
    // SAFETY: NEON is enabled.
    unsafe {
        let quote_or_amp = vceqq_u8(vandq_u8(v, mask_qamp), cmp_qamp);
        let angle = vceqq_u8(vandq_u8(v, mask_ang), cmp_ang);
        vorrq_u8(quote_or_amp, angle)
    }
}

#[inline(always)]
fn set_lanes(
    v: uint8x16_t,
    low: uint8x16_t,
    high: uint8x16_t,
    low_nibble: uint8x16_t,
) -> uint8x16_t {
    // SAFETY: NEON is enabled.
    unsafe {
        let by_low = vqtbl1q_u8(low, vandq_u8(v, low_nibble));
        let by_high = vqtbl1q_u8(high, vshrq_n_u8::<4>(v));
        vtstq_u8(by_low, by_high)
    }
}

#[inline(always)]
fn unified_cls(
    v: uint8x16_t,
    u_lo: uint8x16_t,
    u_hi: uint8x16_t,
    low_nibble: uint8x16_t,
) -> uint8x16_t {
    // SAFETY: NEON is enabled.
    unsafe {
        let by_lo = vqtbl1q_u8(u_lo, vandq_u8(v, low_nibble));
        let by_hi = vqtbl1q_u8(u_hi, vshrq_n_u8::<4>(v));
        vandq_u8(by_lo, by_hi)
    }
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn classify_3_masks_64(
    v0: uint8x16_t,
    v1: uint8x16_t,
    v2: uint8x16_t,
    v3: uint8x16_t,
    u_lo: uint8x16_t,
    u_hi: uint8x16_t,
    low_nibble: uint8x16_t,
    mask_stop: uint8x16_t,
    mask_html: uint8x16_t,
    bit_mask: uint8x16_t,
) -> (u64, u64, u64) {
    let c0 = unified_cls(v0, u_lo, u_hi, low_nibble);
    let c1 = unified_cls(v1, u_lo, u_hi, low_nibble);
    let c2 = unified_cls(v2, u_lo, u_hi, low_nibble);
    let c3 = unified_cls(v3, u_lo, u_hi, low_nibble);

    // SAFETY: NEON is enabled.
    let (le0, le1, le2, le3, is0, is1, is2, is3, hs0, hs1, hs2, hs3) = unsafe {
        (
            vcltzq_s8(vreinterpretq_s8_u8(c0)),
            vcltzq_s8(vreinterpretq_s8_u8(c1)),
            vcltzq_s8(vreinterpretq_s8_u8(c2)),
            vcltzq_s8(vreinterpretq_s8_u8(c3)),
            vtstq_u8(c0, mask_stop),
            vtstq_u8(c1, mask_stop),
            vtstq_u8(c2, mask_stop),
            vtstq_u8(c3, mask_stop),
            vtstq_u8(c0, mask_html),
            vtstq_u8(c1, mask_html),
            vtstq_u8(c2, mask_html),
            vtstq_u8(c3, mask_html),
        )
    };

    (
        movemask_64(le0, le1, le2, le3, bit_mask),
        movemask_64(is0, is1, is2, is3, bit_mask),
        movemask_64(hs0, hs1, hs2, hs3, bit_mask),
    )
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn classify_3_masks_16(
    v: uint8x16_t,
    u_lo: uint8x16_t,
    u_hi: uint8x16_t,
    low_nibble: uint8x16_t,
    mask_stop: uint8x16_t,
    mask_html: uint8x16_t,
    bit_mask: uint8x16_t,
) -> (u64, u64, u64) {
    let c = unified_cls(v, u_lo, u_hi, low_nibble);
    // SAFETY: NEON is enabled.
    let (le, is, hs) = unsafe {
        (
            vcltzq_s8(vreinterpretq_s8_u8(c)),
            vtstq_u8(c, mask_stop),
            vtstq_u8(c, mask_html),
        )
    };
    (
        movemask_16(le, bit_mask),
        movemask_16(is, bit_mask),
        movemask_16(hs, bit_mask),
    )
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn gfm_extra_lanes(
    v: uint8x16_t,
    v_next: uint8x16_t,
    ch_at: uint8x16_t,
    ch_tilde: uint8x16_t,
    ch_w: uint8x16_t,
    ch_colon: uint8x16_t,
    ch_slash: uint8x16_t,
) -> uint8x16_t {
    // SAFETY: NEON is enabled.
    unsafe {
        let at_or_tilde = vorrq_u8(vceqq_u8(v, ch_at), vceqq_u8(v, ch_tilde));
        let ww = vandq_u8(vceqq_u8(v, ch_w), vceqq_u8(v_next, ch_w));
        let colon_slash = vandq_u8(vceqq_u8(v, ch_colon), vceqq_u8(v_next, ch_slash));
        vorrq_u8(at_or_tilde, vorrq_u8(ww, colon_slash))
    }
}

#[inline]
pub(crate) fn find_line_end(bytes: &[u8], from: usize) -> usize {
    // SAFETY: NEON is enabled.
    let (nl, cr, zero) = unsafe { (vdupq_n_u8(b'\n'), vdupq_n_u8(b'\r'), vdupq_n_u8(0)) };
    crate::search_ptr!(bytes, from, 2, ptr => {
        // SAFETY: `search_ptr!` guarantees 16 readable bytes at `ptr`.
        let v = unsafe { load_ptr(ptr) };
        bits(line_end_lanes(v, nl, cr, zero))
    })
}

#[inline]
pub(crate) fn find_html_special(bytes: &[u8], from: usize) -> usize {
    // SAFETY: NEON is enabled.
    let (mask_qamp, cmp_qamp, mask_ang, cmp_ang) = unsafe {
        (
            vdupq_n_u8(!0x04),
            vdupq_n_u8(b'"'),
            vdupq_n_u8(!0x02),
            vdupq_n_u8(b'<'),
        )
    };
    crate::search_ptr!(bytes, from, 2, ptr => {
        // SAFETY: `search_ptr!` guarantees 16 readable bytes at `ptr`.
        let v = unsafe { load_ptr(ptr) };
        bits(html_special_lanes(v, mask_qamp, cmp_qamp, mask_ang, cmp_ang))
    })
}

#[inline]
pub(crate) fn find_in_set(low: &[u8; 16], high: &[u8; 16], bytes: &[u8], from: usize) -> usize {
    // SAFETY: `low` and `high` are 16 readable bytes; NEON is enabled.
    let (low_v, high_v, low_nibble) = unsafe {
        (
            load_ptr(low.as_ptr()),
            load_ptr(high.as_ptr()),
            vdupq_n_u8(0x0F),
        )
    };
    crate::search_ptr!(bytes, from, 2, ptr => {
        // SAFETY: `search_ptr!` guarantees 16 readable bytes at `ptr`.
        let v = unsafe { load_ptr(ptr) };
        bits(set_lanes(v, low_v, high_v, low_nibble))
    })
}

/// NEON 64-byte SoA four-mask classifier with bounds-free pointer
/// loops, carry-safe `vextq_u8` lookahead (zero `fmov` inside hot loop),
/// and zero-`memcpy` overlapping tails.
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

    // SAFETY: NEON is enabled and all static tables are 16 bytes.
    let (u_lo, u_hi, low_nibble, mask_stop, mask_html, bit_mask) = unsafe {
        (
            vld1q_u8(UNIFIED_LO.as_ptr()),
            vld1q_u8(UNIFIED_HI.as_ptr()),
            vdupq_n_u8(0x0F),
            vdupq_n_u8(UNIFIED_MASK_STOP),
            vdupq_n_u8(UNIFIED_MASK_HTML),
            vld1q_u8(BIT_WEIGHTS.as_ptr()),
        )
    };

    let full_blocks = blocks.min(len / 64);
    let src_base = bytes.as_ptr();
    let dst_line = out_line.as_mut_ptr();
    let dst_stop = out_stop.as_mut_ptr();
    let dst_html = out_html.as_mut_ptr();
    let dst_gfm = out_gfm.as_mut_ptr();

    if !gfm {
        for b in 0..full_blocks {
            // SAFETY: `b < full_blocks` guarantees `b * 64 + 64 <= len`
            // and `b < out_*.len()`.
            unsafe {
                let p = src_base.add(b * 64);
                let (l, s, h) = classify_3_masks_64(
                    load_ptr(p),
                    load_ptr(p.add(16)),
                    load_ptr(p.add(32)),
                    load_ptr(p.add(48)),
                    u_lo,
                    u_hi,
                    low_nibble,
                    mask_stop,
                    mask_html,
                    bit_mask,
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
                // SAFETY: `len >= 64`, so `len - 64..len` is 64 readable bytes.
                let (l, s, h) = unsafe {
                    let p = src_base.add(len - 64);
                    classify_3_masks_64(
                        load_ptr(p),
                        load_ptr(p.add(16)),
                        load_ptr(p.add(32)),
                        load_ptr(p.add(48)),
                        u_lo,
                        u_hi,
                        low_nibble,
                        mask_stop,
                        mask_html,
                        bit_mask,
                    )
                };
                (l >> shift, s >> shift, h >> shift)
            } else if len >= 16 {
                classify_3_masks_16_to_63(
                    bytes, u_lo, u_hi, low_nibble, mask_stop, mask_html, bit_mask,
                )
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

    // SAFETY: NEON is enabled.
    let (ch_at, ch_tilde, ch_w, ch_colon, ch_slash) = unsafe {
        (
            vdupq_n_u8(b'@'),
            vdupq_n_u8(b'~'),
            vdupq_n_u8(b'w'),
            vdupq_n_u8(b':'),
            vdupq_n_u8(b'/'),
        )
    };

    // Every `b < fast_blocks` satisfies `(b + 1) * 64 + 16 <= len`, so
    // `v_next0 = load_ptr(p.add(64))` is strictly in bounds with zero
    // branches and zero `fmov` inside the loop.
    let fast_blocks = blocks.min(len.saturating_sub(16) / 64);
    if fast_blocks > 0 {
        // SAFETY: `fast_blocks > 0` implies `len >= 80 >= 16`.
        let mut v0 = unsafe { load_ptr(src_base) };
        for b in 0..fast_blocks {
            // SAFETY: `b < fast_blocks` guarantees `(b + 1) * 64 + 16 <= len`
            // and `b < out_*.len()`.
            unsafe {
                let p = src_base.add(b * 64);
                let v1 = load_ptr(p.add(16));
                let v2 = load_ptr(p.add(32));
                let v3 = load_ptr(p.add(48));
                let v_next0 = load_ptr(p.add(64));

                let (l, s, h) = classify_3_masks_64(
                    v0, v1, v2, v3, u_lo, u_hi, low_nibble, mask_stop, mask_html, bit_mask,
                );
                let g0 = gfm_extra_lanes(
                    v0,
                    vextq_u8::<1>(v0, v1),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                let g1 = gfm_extra_lanes(
                    v1,
                    vextq_u8::<1>(v1, v2),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                let g2 = gfm_extra_lanes(
                    v2,
                    vextq_u8::<1>(v2, v3),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                let g3 = gfm_extra_lanes(
                    v3,
                    vextq_u8::<1>(v3, v_next0),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );

                *dst_line.add(b) = l;
                *dst_stop.add(b) = s;
                *dst_html.add(b) = h;
                *dst_gfm.add(b) = movemask_64(g0, g1, g2, g3, bit_mask);
                v0 = v_next0;
            }
        }
    }

    // At most one remaining full 64-byte block where `base + 64 + 16 > len`.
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
                v0, v1, v2, v3, u_lo, u_hi, low_nibble, mask_stop, mask_html, bit_mask,
            );
            let g0 = gfm_extra_lanes(
                v0,
                vextq_u8::<1>(v0, v1),
                ch_at,
                ch_tilde,
                ch_w,
                ch_colon,
                ch_slash,
            );
            let g1 = gfm_extra_lanes(
                v1,
                vextq_u8::<1>(v1, v2),
                ch_at,
                ch_tilde,
                ch_w,
                ch_colon,
                ch_slash,
            );
            let g2 = gfm_extra_lanes(
                v2,
                vextq_u8::<1>(v2, v3),
                ch_at,
                ch_tilde,
                ch_w,
                ch_colon,
                ch_slash,
            );
            let g3 = gfm_extra_lanes(
                v3,
                vextq_u8::<1>(v3, vdupq_n_u8(next_byte)),
                ch_at,
                ch_tilde,
                ch_w,
                ch_colon,
                ch_slash,
            );
            *dst_line.add(b) = l;
            *dst_stop.add(b) = s;
            *dst_html.add(b) = h;
            *dst_gfm.add(b) = movemask_64(g0, g1, g2, g3, bit_mask);
        }
    }

    if full_blocks < blocks {
        let rem = len - full_blocks * 64;
        let (l, s, h, g) = if len >= 64 {
            let shift = 64 - rem;
            // SAFETY: `len >= 64`, so `len - 64..len` is 64 readable bytes.
            unsafe {
                let p = src_base.add(len - 64);
                let v0 = load_ptr(p);
                let v1 = load_ptr(p.add(16));
                let v2 = load_ptr(p.add(32));
                let v3 = load_ptr(p.add(48));
                let (l, s, h) = classify_3_masks_64(
                    v0, v1, v2, v3, u_lo, u_hi, low_nibble, mask_stop, mask_html, bit_mask,
                );
                let g0 = gfm_extra_lanes(
                    v0,
                    vextq_u8::<1>(v0, v1),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                let g1 = gfm_extra_lanes(
                    v1,
                    vextq_u8::<1>(v1, v2),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                let g2 = gfm_extra_lanes(
                    v2,
                    vextq_u8::<1>(v2, v3),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                let g3 = gfm_extra_lanes(
                    v3,
                    vextq_u8::<1>(v3, vdupq_n_u8(b'a')),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                let g = movemask_64(g0, g1, g2, g3, bit_mask);
                (l >> shift, s >> shift, h >> shift, g >> shift)
            }
        } else if len >= 16 {
            classify_4_masks_16_to_63(
                bytes, u_lo, u_hi, low_nibble, mask_stop, mask_html, bit_mask, ch_at, ch_tilde,
                ch_w, ch_colon, ch_slash,
            )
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

/// Zero-`memcpy` 16..64 byte three-mask tail on NEON.
#[inline]
#[allow(clippy::too_many_arguments)]
fn classify_3_masks_16_to_63(
    bytes: &[u8],
    u_lo: uint8x16_t,
    u_hi: uint8x16_t,
    low_nibble: uint8x16_t,
    mask_stop: uint8x16_t,
    mask_html: uint8x16_t,
    bit_mask: uint8x16_t,
) -> (u64, u64, u64) {
    let len = bytes.len();
    debug_assert!((16..64).contains(&len));
    let src = bytes.as_ptr();
    let mut line = 0u64;
    let mut stop = 0u64;
    let mut html = 0u64;
    let mut off = 0usize;
    while off + 16 <= len {
        // SAFETY: `off + 16 <= len`.
        let v = unsafe { load_ptr(src.add(off)) };
        let (l, s, h) =
            classify_3_masks_16(v, u_lo, u_hi, low_nibble, mask_stop, mask_html, bit_mask);
        line |= l << off;
        stop |= s << off;
        html |= h << off;
        off += 16;
    }
    if off < len {
        let shift = 16 - (len - off);
        // SAFETY: `len >= 16`.
        let v = unsafe { load_ptr(src.add(len - 16)) };
        let (l, s, h) =
            classify_3_masks_16(v, u_lo, u_hi, low_nibble, mask_stop, mask_html, bit_mask);
        line |= (l >> shift) << off;
        stop |= (s >> shift) << off;
        html |= (h >> shift) << off;
    }
    (line, stop, html)
}

/// Zero-`memcpy` 16..64 byte four-mask GFM tail on NEON.
#[inline]
#[allow(clippy::too_many_arguments)]
fn classify_4_masks_16_to_63(
    bytes: &[u8],
    u_lo: uint8x16_t,
    u_hi: uint8x16_t,
    low_nibble: uint8x16_t,
    mask_stop: uint8x16_t,
    mask_html: uint8x16_t,
    bit_mask: uint8x16_t,
    ch_at: uint8x16_t,
    ch_tilde: uint8x16_t,
    ch_w: uint8x16_t,
    ch_colon: uint8x16_t,
    ch_slash: uint8x16_t,
) -> (u64, u64, u64, u64) {
    let len = bytes.len();
    debug_assert!((16..64).contains(&len));
    let src = bytes.as_ptr();
    let mut line = 0u64;
    let mut stop = 0u64;
    let mut html = 0u64;
    let mut gfm = 0u64;
    let mut off = 0usize;
    while off + 16 <= len {
        // SAFETY: `off + 16 <= len`, and `next_byte` is checked against `len`.
        unsafe {
            let v = load_ptr(src.add(off));
            let next_byte = if off + 16 < len {
                *src.add(off + 16)
            } else {
                b'a'
            };
            let (l, s, h) =
                classify_3_masks_16(v, u_lo, u_hi, low_nibble, mask_stop, mask_html, bit_mask);
            let g_lanes = gfm_extra_lanes(
                v,
                vextq_u8::<1>(v, vdupq_n_u8(next_byte)),
                ch_at,
                ch_tilde,
                ch_w,
                ch_colon,
                ch_slash,
            );
            line |= l << off;
            stop |= s << off;
            html |= h << off;
            gfm |= movemask_16(g_lanes, bit_mask) << off;
        }
        off += 16;
    }
    if off < len {
        let shift = 16 - (len - off);
        // SAFETY: `len >= 16`.
        unsafe {
            let v = load_ptr(src.add(len - 16));
            let (l, s, h) =
                classify_3_masks_16(v, u_lo, u_hi, low_nibble, mask_stop, mask_html, bit_mask);
            let g_lanes = gfm_extra_lanes(
                v,
                vextq_u8::<1>(v, vdupq_n_u8(b'a')),
                ch_at,
                ch_tilde,
                ch_w,
                ch_colon,
                ch_slash,
            );
            line |= (l >> shift) << off;
            stop |= (s >> shift) << off;
            html |= (h >> shift) << off;
            gfm |= (movemask_16(g_lanes, bit_mask) >> shift) << off;
        }
    }
    (line, stop, html, gfm)
}

/// Lean 2-mask NEON Stage-1 classifier (`line_end` + CommonMark
/// inline/HTML stop union), bounds-free with zero-`memcpy` tails.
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

    // SAFETY: NEON is enabled and all static tables are 16 bytes.
    let (nl, cr, zero, low_nibble, stop_lo, stop_hi, bit_mask) = unsafe {
        (
            vdupq_n_u8(b'\n'),
            vdupq_n_u8(b'\r'),
            vdupq_n_u8(0),
            vdupq_n_u8(0x0F),
            vld1q_u8(CM_LINE_STOP_SET.low.as_ptr()),
            vld1q_u8(CM_LINE_STOP_SET.high.as_ptr()),
            vld1q_u8(BIT_WEIGHTS.as_ptr()),
        )
    };

    let src_base = bytes.as_ptr();
    let dst_line = out_line.as_mut_ptr();
    let dst_stop = out_stop.as_mut_ptr();

    for b in 0..full_blocks {
        // SAFETY: `b < full_blocks` guarantees `b * 64 + 64 <= len`
        // and `b < out_line.len().min(out_stop.len())`.
        unsafe {
            let p = src_base.add(b * 64);
            let v0 = load_ptr(p);
            let v1 = load_ptr(p.add(16));
            let v2 = load_ptr(p.add(32));
            let v3 = load_ptr(p.add(48));

            let le0 = line_end_lanes(v0, nl, cr, zero);
            let le1 = line_end_lanes(v1, nl, cr, zero);
            let le2 = line_end_lanes(v2, nl, cr, zero);
            let le3 = line_end_lanes(v3, nl, cr, zero);

            let sp0 = set_lanes(v0, stop_lo, stop_hi, low_nibble);
            let sp1 = set_lanes(v1, stop_lo, stop_hi, low_nibble);
            let sp2 = set_lanes(v2, stop_lo, stop_hi, low_nibble);
            let sp3 = set_lanes(v3, stop_lo, stop_hi, low_nibble);

            *dst_line.add(b) = movemask_64(le0, le1, le2, le3, bit_mask);
            *dst_stop.add(b) = movemask_64(sp0, sp1, sp2, sp3, bit_mask);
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
                let l = movemask_64(
                    line_end_lanes(v0, nl, cr, zero),
                    line_end_lanes(v1, nl, cr, zero),
                    line_end_lanes(v2, nl, cr, zero),
                    line_end_lanes(v3, nl, cr, zero),
                    bit_mask,
                );
                let s = movemask_64(
                    set_lanes(v0, stop_lo, stop_hi, low_nibble),
                    set_lanes(v1, stop_lo, stop_hi, low_nibble),
                    set_lanes(v2, stop_lo, stop_hi, low_nibble),
                    set_lanes(v3, stop_lo, stop_hi, low_nibble),
                    bit_mask,
                );
                (l >> shift, s >> shift)
            }
        } else if len >= 16 {
            let mut l = 0u64;
            let mut s = 0u64;
            let mut off = 0usize;
            while off + 16 <= len {
                // SAFETY: `off + 16 <= len`.
                let v = unsafe { load_ptr(src_base.add(off)) };
                l |= movemask_16(line_end_lanes(v, nl, cr, zero), bit_mask) << off;
                s |= movemask_16(set_lanes(v, stop_lo, stop_hi, low_nibble), bit_mask) << off;
                off += 16;
            }
            if off < len {
                let shift = 16 - (len - off);
                // SAFETY: `len >= 16`.
                let v = unsafe { load_ptr(src_base.add(len - 16)) };
                l |= (movemask_16(line_end_lanes(v, nl, cr, zero), bit_mask) >> shift) << off;
                s |= (movemask_16(set_lanes(v, stop_lo, stop_hi, low_nibble), bit_mask) >> shift)
                    << off;
            }
            (l, s)
        } else {
            swar::line_and_stop_masks_short(bytes)
        };
        // SAFETY: `full_blocks < blocks <= out_line.len().min(out_stop.len())`.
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

    // SAFETY: NEON is enabled.
    let (ch_w, ch_colon, ch_slash, ch_pad) = unsafe {
        (
            vdupq_n_u8(b'w'),
            vdupq_n_u8(b':'),
            vdupq_n_u8(b'/'),
            vdupq_n_u8(b'a'),
        )
    };

    let src_base = bytes.as_ptr();
    let mut at = from;
    if len - at >= 16 {
        // SAFETY: `len - at >= 16`.
        let mut cur = unsafe { load_ptr(src_base.add(at)) };
        while len - at >= 32 {
            // SAFETY: `len - at >= 32`, so `at + 16..at + 32` is in bounds.
            let next = unsafe { load_ptr(src_base.add(at + 16)) };
            // SAFETY: NEON is enabled.
            let hit = unsafe {
                let shifted = vextq_u8::<1>(cur, next);
                let ww = vandq_u8(vceqq_u8(cur, ch_w), vceqq_u8(shifted, ch_w));
                let cs = vandq_u8(vceqq_u8(cur, ch_colon), vceqq_u8(shifted, ch_slash));
                vorrq_u8(ww, cs)
            };
            let mask = bits(hit);
            if mask != 0 {
                return at + (mask.trailing_zeros() >> 2) as usize;
            }
            cur = next;
            at += 16;
        }
        let tail_next = if at + 16 < len {
            // SAFETY: `at + 16 < len`.
            unsafe { vdupq_n_u8(*src_base.add(at + 16)) }
        } else {
            ch_pad
        };
        // SAFETY: NEON is enabled.
        let hit = unsafe {
            let shifted = vextq_u8::<1>(cur, tail_next);
            let ww = vandq_u8(vceqq_u8(cur, ch_w), vceqq_u8(shifted, ch_w));
            let cs = vandq_u8(vceqq_u8(cur, ch_colon), vceqq_u8(shifted, ch_slash));
            vorrq_u8(ww, cs)
        };
        let mask = bits(hit);
        if mask != 0 {
            return at + (mask.trailing_zeros() >> 2) as usize;
        }
        at += 16;
    }

    if at + 1 < len {
        let tail = len - 16;
        // SAFETY: `len >= 16`.
        let v = unsafe { load_ptr(src_base.add(tail)) };
        // SAFETY: NEON is enabled.
        let hit = unsafe {
            let shifted = vextq_u8::<1>(v, ch_pad);
            let ww = vandq_u8(vceqq_u8(v, ch_w), vceqq_u8(shifted, ch_w));
            let cs = vandq_u8(vceqq_u8(v, ch_colon), vceqq_u8(shifted, ch_slash));
            vorrq_u8(ww, cs)
        };
        let mask = bits(hit) >> ((at - tail) << 2);
        if mask != 0 {
            return at + (mask.trailing_zeros() >> 2) as usize;
        }
    }

    len
}

pub(crate) fn find_table_pipe(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    // SAFETY: NEON is enabled and `BIT_WEIGHTS` is 16 bytes.
    let (ch_pipe, ch_bs, bit_mask) = unsafe {
        (
            vdupq_n_u8(b'|'),
            vdupq_n_u8(b'\\'),
            vld1q_u8(BIT_WEIGHTS.as_ptr()),
        )
    };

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
            (
                movemask_64(
                    vceqq_u8(v0, ch_pipe),
                    vceqq_u8(v1, ch_pipe),
                    vceqq_u8(v2, ch_pipe),
                    vceqq_u8(v3, ch_pipe),
                    bit_mask,
                ),
                movemask_64(
                    vceqq_u8(v0, ch_bs),
                    vceqq_u8(v1, ch_bs),
                    vceqq_u8(v2, ch_bs),
                    vceqq_u8(v3, ch_bs),
                    bit_mask,
                ),
            )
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
        let (pipe4, bs4) = unsafe {
            let v = load_ptr(src_base.add(at));
            (bits(vceqq_u8(v, ch_pipe)), bits(vceqq_u8(v, ch_bs)))
        };
        let carry4 = if carry != 0 { 0xFu64 } else { 0u64 };
        let prev_bs4 = (bs4 << 4) | carry4;
        let unescaped4 = pipe4 & !prev_bs4;
        if unescaped4 != 0 {
            return at + (unescaped4.trailing_zeros() >> 2) as usize;
        }
        carry = (bs4 >> 60) & 1;
        at += 16;
    }

    find_table_pipe_scalar(bytes, at, carry != 0)
}

pub(crate) fn find_table_cell_end(bytes: &[u8], from: usize) -> (usize, bool) {
    let len = bytes.len();
    // SAFETY: NEON is enabled and `BIT_WEIGHTS` is 16 bytes.
    let (ch_pipe, ch_bs, ch_nl, bit_mask) = unsafe {
        (
            vdupq_n_u8(b'|'),
            vdupq_n_u8(b'\\'),
            vdupq_n_u8(b'\n'),
            vld1q_u8(BIT_WEIGHTS.as_ptr()),
        )
    };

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
            (
                movemask_64(
                    vceqq_u8(v0, ch_pipe),
                    vceqq_u8(v1, ch_pipe),
                    vceqq_u8(v2, ch_pipe),
                    vceqq_u8(v3, ch_pipe),
                    bit_mask,
                ),
                movemask_64(
                    vceqq_u8(v0, ch_bs),
                    vceqq_u8(v1, ch_bs),
                    vceqq_u8(v2, ch_bs),
                    vceqq_u8(v3, ch_bs),
                    bit_mask,
                ),
                movemask_64(
                    vceqq_u8(v0, ch_nl),
                    vceqq_u8(v1, ch_nl),
                    vceqq_u8(v2, ch_nl),
                    vceqq_u8(v3, ch_nl),
                    bit_mask,
                ),
            )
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
        let (pipe4, bs4, nl4) = unsafe {
            let v = load_ptr(src_base.add(at));
            (
                bits(vceqq_u8(v, ch_pipe)),
                bits(vceqq_u8(v, ch_bs)),
                bits(vceqq_u8(v, ch_nl)),
            )
        };
        let carry4 = if carry != 0 { 0xFu64 } else { 0u64 };
        let prev_bs4 = (bs4 << 4) | carry4;
        let escaped4 = prev_bs4 & pipe4;
        let stop4 = nl4 | (pipe4 & !prev_bs4);
        if stop4 != 0 {
            let before_stop4 = (stop4 & stop4.wrapping_neg()) - 1;
            saw_escaped |= (escaped4 & before_stop4) != 0;
            return (at + (stop4.trailing_zeros() >> 2) as usize, saw_escaped);
        }
        saw_escaped |= escaped4 != 0;
        carry = (bs4 >> 60) & 1;
        at += 16;
    }

    find_table_cell_end_scalar(bytes, at, carry != 0, saw_escaped)
}

/// Bounds-free NEON HTML special mask classifier with zero-`memcpy` tails.
pub(crate) fn html_special_masks(bytes: &[u8], out: &mut [u64]) -> usize {
    let len = bytes.len();
    let blocks = len.div_ceil(64).min(out.len());
    if blocks == 0 {
        return 0;
    }
    let full_blocks = blocks.min(len / 64);

    // SAFETY: NEON is enabled and `BIT_WEIGHTS` is 16 bytes.
    let (mask_qamp, cmp_qamp, mask_ang, cmp_ang, bit_mask) = unsafe {
        (
            vdupq_n_u8(!0x04),
            vdupq_n_u8(b'"'),
            vdupq_n_u8(!0x02),
            vdupq_n_u8(b'<'),
            vld1q_u8(BIT_WEIGHTS.as_ptr()),
        )
    };

    let src_base = bytes.as_ptr();
    let dst_base = out.as_mut_ptr();

    for b in 0..full_blocks {
        // SAFETY: `b < full_blocks` guarantees `b * 64 + 64 <= len` and `b < out.len()`.
        unsafe {
            let p = src_base.add(b * 64);
            let hs0 = html_special_lanes(load_ptr(p), mask_qamp, cmp_qamp, mask_ang, cmp_ang);
            let hs1 =
                html_special_lanes(load_ptr(p.add(16)), mask_qamp, cmp_qamp, mask_ang, cmp_ang);
            let hs2 =
                html_special_lanes(load_ptr(p.add(32)), mask_qamp, cmp_qamp, mask_ang, cmp_ang);
            let hs3 =
                html_special_lanes(load_ptr(p.add(48)), mask_qamp, cmp_qamp, mask_ang, cmp_ang);
            *dst_base.add(b) = movemask_64(hs0, hs1, hs2, hs3, bit_mask);
        }
    }

    if full_blocks < blocks {
        let rem = len - full_blocks * 64;
        let mask = if len >= 64 {
            let shift = 64 - rem;
            // SAFETY: `len >= 64`.
            unsafe {
                let p = src_base.add(len - 64);
                let hs0 = html_special_lanes(load_ptr(p), mask_qamp, cmp_qamp, mask_ang, cmp_ang);
                let hs1 =
                    html_special_lanes(load_ptr(p.add(16)), mask_qamp, cmp_qamp, mask_ang, cmp_ang);
                let hs2 =
                    html_special_lanes(load_ptr(p.add(32)), mask_qamp, cmp_qamp, mask_ang, cmp_ang);
                let hs3 =
                    html_special_lanes(load_ptr(p.add(48)), mask_qamp, cmp_qamp, mask_ang, cmp_ang);
                movemask_64(hs0, hs1, hs2, hs3, bit_mask) >> shift
            }
        } else if len >= 16 {
            let mut m = 0u64;
            let mut off = 0usize;
            while off + 16 <= len {
                // SAFETY: `off + 16 <= len`.
                let v = unsafe { load_ptr(src_base.add(off)) };
                let hs = html_special_lanes(v, mask_qamp, cmp_qamp, mask_ang, cmp_ang);
                m |= movemask_16(hs, bit_mask) << off;
                off += 16;
            }
            if off < len {
                let shift = 16 - (len - off);
                // SAFETY: `len >= 16`.
                let v = unsafe { load_ptr(src_base.add(len - 16)) };
                let hs = html_special_lanes(v, mask_qamp, cmp_qamp, mask_ang, cmp_ang);
                m |= (movemask_16(hs, bit_mask) >> shift) << off;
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

/// Bounds-free NEON unescaped table pipe mask classifier with
/// zero-`memcpy` overlapping tails.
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

    // SAFETY: NEON is enabled and `BIT_WEIGHTS` is 16 bytes.
    let (ch_pipe, ch_bs, bit_mask) = unsafe {
        (
            vdupq_n_u8(b'|'),
            vdupq_n_u8(b'\\'),
            vld1q_u8(BIT_WEIGHTS.as_ptr()),
        )
    };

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
            (
                movemask_64(
                    vceqq_u8(v0, ch_pipe),
                    vceqq_u8(v1, ch_pipe),
                    vceqq_u8(v2, ch_pipe),
                    vceqq_u8(v3, ch_pipe),
                    bit_mask,
                ),
                movemask_64(
                    vceqq_u8(v0, ch_bs),
                    vceqq_u8(v1, ch_bs),
                    vceqq_u8(v2, ch_bs),
                    vceqq_u8(v3, ch_bs),
                    bit_mask,
                ),
            )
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
                let p_raw = movemask_64(
                    vceqq_u8(v0, ch_pipe),
                    vceqq_u8(v1, ch_pipe),
                    vceqq_u8(v2, ch_pipe),
                    vceqq_u8(v3, ch_pipe),
                    bit_mask,
                );
                let b_raw = movemask_64(
                    vceqq_u8(v0, ch_bs),
                    vceqq_u8(v1, ch_bs),
                    vceqq_u8(v2, ch_bs),
                    vceqq_u8(v3, ch_bs),
                    bit_mask,
                );
                (p_raw >> shift, b_raw >> shift)
            }
        } else if len >= 16 {
            let mut pipe = 0u64;
            let mut bs = 0u64;
            let mut off = 0usize;
            while off + 16 <= len {
                // SAFETY: `off + 16 <= len`.
                unsafe {
                    let v = load_ptr(src_base.add(off));
                    pipe |= movemask_16(vceqq_u8(v, ch_pipe), bit_mask) << off;
                    bs |= movemask_16(vceqq_u8(v, ch_bs), bit_mask) << off;
                }
                off += 16;
            }
            if off < len {
                let shift = 16 - (len - off);
                // SAFETY: `len >= 16`.
                unsafe {
                    let v = load_ptr(src_base.add(len - 16));
                    pipe |= (movemask_16(vceqq_u8(v, ch_pipe), bit_mask) >> shift) << off;
                    bs |= (movemask_16(vceqq_u8(v, ch_bs), bit_mask) >> shift) << off;
                }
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

    // SAFETY: NEON is enabled and `BIT_WEIGHTS` is 16 bytes.
    let (mask_qamp, cmp_qamp, mask_ang, cmp_ang, bit_mask) = unsafe {
        (
            vdupq_n_u8(!0x04),
            vdupq_n_u8(b'"'),
            vdupq_n_u8(!0x02),
            vdupq_n_u8(b'<'),
            vld1q_u8(BIT_WEIGHTS.as_ptr()),
        )
    };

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
            let hs0 = html_special_lanes(v0, mask_qamp, cmp_qamp, mask_ang, cmp_ang);
            let hs1 = html_special_lanes(v1, mask_qamp, cmp_qamp, mask_ang, cmp_ang);
            let hs2 = html_special_lanes(v2, mask_qamp, cmp_qamp, mask_ang, cmp_ang);
            let hs3 = html_special_lanes(v3, mask_qamp, cmp_qamp, mask_ang, cmp_ang);
            let mask = movemask_64(hs0, hs1, hs2, hs3, bit_mask);
            if mask == 0 {
                let d = dst_base.add(out_len);
                vst1q_u8(d, v0);
                vst1q_u8(d.add(16), v1);
                vst1q_u8(d.add(32), v2);
                vst1q_u8(d.add(48), v3);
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
                let hs0 = html_special_lanes(load_ptr(p), mask_qamp, cmp_qamp, mask_ang, cmp_ang);
                let hs1 =
                    html_special_lanes(load_ptr(p.add(16)), mask_qamp, cmp_qamp, mask_ang, cmp_ang);
                let hs2 =
                    html_special_lanes(load_ptr(p.add(32)), mask_qamp, cmp_qamp, mask_ang, cmp_ang);
                let hs3 =
                    html_special_lanes(load_ptr(p.add(48)), mask_qamp, cmp_qamp, mask_ang, cmp_ang);
                movemask_64(hs0, hs1, hs2, hs3, bit_mask) >> shift
            }
        } else if tail_len >= 16 {
            let mut m = 0u64;
            let mut off = 0usize;
            while off + 16 <= tail_len {
                // SAFETY: `off + 16 <= tail_len == src_len`.
                let v = unsafe { load_ptr(src_base.add(off)) };
                let hs = html_special_lanes(v, mask_qamp, cmp_qamp, mask_ang, cmp_ang);
                m |= movemask_16(hs, bit_mask) << off;
                off += 16;
            }
            if off < tail_len {
                let shift = 16 - (tail_len - off);
                // SAFETY: `tail_len >= 16`.
                let v = unsafe { load_ptr(src_base.add(tail_len - 16)) };
                let hs = html_special_lanes(v, mask_qamp, cmp_qamp, mask_ang, cmp_ang);
                m |= (movemask_16(hs, bit_mask) >> shift) << off;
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
