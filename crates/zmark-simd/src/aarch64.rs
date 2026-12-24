//! Portable ARMv8.0-A NEON on little-endian AArch64 (guarded by
//! `target_feature = "neon"` and `target_endian = "little"` in `lib.rs`).
//!
//! Uses only baseline 128-bit AdvSIMD instructions (no SVE or SME).
//! Stage-1 64-byte classifiers process four 16-byte vectors per block
//! and compress each mask explicitly to one bit per byte via pairwise
//! addition (`vpaddq_u8`).

use core::arch::aarch64::{
    uint8x16_t, vandq_u8, vceqq_u8, vdupq_n_u8, vextq_u8, vget_lane_u64, vgetq_lane_u64, vld1q_u8,
    vorrq_u8, vpaddq_u8, vqtbl1q_u8, vreinterpret_u64_u8, vreinterpretq_u16_u8,
    vreinterpretq_u64_u8, vshrn_n_u16, vshrq_n_u8, vtstq_u8,
};

use crate::{
    CM_INLINE_STOP_SET, CM_LINE_STOP_SET, Stage1Block, find_table_cell_end_scalar,
    find_table_pipe_scalar,
};

/// Lane bit weights used to compress 4 × 16-byte masks into one `u64`
/// (one bit per input byte).
const BIT_WEIGHTS: [u8; 16] = [
    0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80,
];

/// Sixteen bytes of `bytes` from `at`, as a vector.
#[inline(always)]
fn load(bytes: &[u8], at: usize) -> uint8x16_t {
    let window = &bytes[at..at + 16];
    // SAFETY: `window` is sixteen readable bytes, and the load reads
    // exactly those. This module is compiled only with `target_feature = "neon"`.
    unsafe { vld1q_u8(window.as_ptr()) }
}

/// Four bits for each lane of `lanes`, all set where the lane is `0xFF`
/// and clear where the lane is `0x00`. Lane 0 sits in the
/// least-significant nibble because this module is little-endian only.
#[inline(always)]
fn bits(lanes: uint8x16_t) -> u64 {
    // SAFETY: this module is compiled only with `target_feature = "neon"`.
    unsafe {
        vget_lane_u64::<0>(vreinterpret_u64_u8(vshrn_n_u16::<4>(vreinterpretq_u16_u8(
            lanes,
        ))))
    }
}

/// Compresses four 16-byte comparison masks (`0x00`/`0xFF` per lane)
/// into one `u64` with exactly one bit per input byte (bit `k` set iff
/// byte `k` of the 64-byte block matched).
#[inline(always)]
fn movemask_64(
    m0: uint8x16_t,
    m1: uint8x16_t,
    m2: uint8x16_t,
    m3: uint8x16_t,
    bit_mask: uint8x16_t,
) -> u64 {
    // SAFETY: this module is compiled only with `target_feature = "neon"`
    // on little-endian AArch64.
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

/// The lanes of `v` that are `\n`, `\r` or zero.
#[inline(always)]
fn line_end_lanes(v: uint8x16_t, nl: uint8x16_t, cr: uint8x16_t, zero: uint8x16_t) -> uint8x16_t {
    // SAFETY: NEON is part of every AArch64 processor.
    unsafe {
        vorrq_u8(
            vorrq_u8(vceqq_u8(v, nl), vceqq_u8(v, cr)),
            vceqq_u8(v, zero),
        )
    }
}

/// The lanes of `v` that are `&`, `<`, `>` or `"`, two comparisons for
/// the four bytes as on x86-64.
#[inline(always)]
fn html_special_lanes(
    v: uint8x16_t,
    mask_qamp: uint8x16_t,
    cmp_qamp: uint8x16_t,
    mask_ang: uint8x16_t,
    cmp_ang: uint8x16_t,
) -> uint8x16_t {
    // SAFETY: NEON is part of every AArch64 processor.
    unsafe {
        let quote_or_amp = vceqq_u8(vandq_u8(v, mask_qamp), cmp_qamp);
        let angle = vceqq_u8(vandq_u8(v, mask_ang), cmp_ang);
        vorrq_u8(quote_or_amp, angle)
    }
}

/// The lanes of `v` in the set whose tables are `low` and `high` (see
/// [`crate::ByteSet`]). A table lookup with an index past fifteen
/// gives zero, so only the low half needs masking.
#[inline(always)]
fn set_lanes(
    v: uint8x16_t,
    low: uint8x16_t,
    high: uint8x16_t,
    low_nibble: uint8x16_t,
) -> uint8x16_t {
    // SAFETY: NEON is part of every AArch64 processor.
    unsafe {
        let by_low = vqtbl1q_u8(low, vandq_u8(v, low_nibble));
        let by_high = vqtbl1q_u8(high, vshrq_n_u8::<4>(v));
        vtstq_u8(by_low, by_high)
    }
}

#[inline]
pub(crate) fn find_line_end(bytes: &[u8], from: usize) -> usize {
    // SAFETY: NEON is part of every AArch64 processor.
    let (nl, cr, zero) = unsafe { (vdupq_n_u8(b'\n'), vdupq_n_u8(b'\r'), vdupq_n_u8(0)) };
    crate::search!(bytes, from, 2, v => bits(line_end_lanes(load(bytes, v), nl, cr, zero)))
}

#[inline]
pub(crate) fn find_html_special(bytes: &[u8], from: usize) -> usize {
    // SAFETY: NEON is part of every AArch64 processor.
    let (mask_qamp, cmp_qamp, mask_ang, cmp_ang) = unsafe {
        (
            vdupq_n_u8(!0x04),
            vdupq_n_u8(b'"'),
            vdupq_n_u8(!0x02),
            vdupq_n_u8(b'<'),
        )
    };
    crate::search!(
        bytes,
        from,
        2,
        v => bits(html_special_lanes(load(bytes, v), mask_qamp, cmp_qamp, mask_ang, cmp_ang))
    )
}

/// [`crate::ByteSet::find`] for a set that fits its tables, on a slice
/// at least sixteen bytes long.
#[inline]
pub(crate) fn find_in_set(low: &[u8; 16], high: &[u8; 16], bytes: &[u8], from: usize) -> usize {
    let (low, high) = (load(low, 0), load(high, 0));
    // SAFETY: NEON is part of every AArch64 processor.
    let low_nibble = unsafe { vdupq_n_u8(0x0F) };
    crate::search!(bytes, from, 2, v => bits(set_lanes(load(bytes, v), low, high, low_nibble)))
}

/// Classifies one full 64-byte block (4 × 16 B) without GFM extra masks.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn classify_block_cm(
    v0: uint8x16_t,
    v1: uint8x16_t,
    v2: uint8x16_t,
    v3: uint8x16_t,
    nl: uint8x16_t,
    cr: uint8x16_t,
    zero: uint8x16_t,
    mask_qamp: uint8x16_t,
    cmp_qamp: uint8x16_t,
    mask_ang: uint8x16_t,
    cmp_ang: uint8x16_t,
    low_nibble: uint8x16_t,
    inl_lo: uint8x16_t,
    inl_hi: uint8x16_t,
    bit_mask: uint8x16_t,
) -> Stage1Block {
    let le0 = line_end_lanes(v0, nl, cr, zero);
    let le1 = line_end_lanes(v1, nl, cr, zero);
    let le2 = line_end_lanes(v2, nl, cr, zero);
    let le3 = line_end_lanes(v3, nl, cr, zero);

    let hs0 = html_special_lanes(v0, mask_qamp, cmp_qamp, mask_ang, cmp_ang);
    let hs1 = html_special_lanes(v1, mask_qamp, cmp_qamp, mask_ang, cmp_ang);
    let hs2 = html_special_lanes(v2, mask_qamp, cmp_qamp, mask_ang, cmp_ang);
    let hs3 = html_special_lanes(v3, mask_qamp, cmp_qamp, mask_ang, cmp_ang);

    let is0 = set_lanes(v0, inl_lo, inl_hi, low_nibble);
    let is1 = set_lanes(v1, inl_lo, inl_hi, low_nibble);
    let is2 = set_lanes(v2, inl_lo, inl_hi, low_nibble);
    let is3 = set_lanes(v3, inl_lo, inl_hi, low_nibble);

    Stage1Block {
        line_end: movemask_64(le0, le1, le2, le3, bit_mask),
        inline_stop: movemask_64(is0, is1, is2, is3, bit_mask),
        html_special: movemask_64(hs0, hs1, hs2, hs3, bit_mask),
        gfm_extra: 0,
    }
}

/// Computes the 16-byte GFM extra mask (`@`, `~`, `ww`, `:/`) for one
/// vector `v` paired with `v_next` (shifted left by 1 byte).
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
    // SAFETY: NEON is part of every AArch64 processor.
    unsafe {
        let at_or_tilde = vorrq_u8(vceqq_u8(v, ch_at), vceqq_u8(v, ch_tilde));
        let ww = vandq_u8(vceqq_u8(v, ch_w), vceqq_u8(v_next, ch_w));
        let colon_slash = vandq_u8(vceqq_u8(v, ch_colon), vceqq_u8(v_next, ch_slash));
        vorrq_u8(at_or_tilde, vorrq_u8(ww, colon_slash))
    }
}

/// NEON 64-byte Stage-1 classifier (`4 × uint8x16_t` per block with
/// explicit 1-bit-per-byte compression).
pub(crate) fn classify_tile_64(bytes: &[u8], out: &mut [Stage1Block], gfm: bool) -> usize {
    let blocks = bytes.len().div_ceil(64).min(out.len());
    let full_blocks = blocks.min(bytes.len() / 64);

    // SAFETY: NEON is part of every AArch64 processor, and all table
    // slices are 16 bytes long.
    let (
        nl,
        cr,
        zero,
        mask_qamp,
        cmp_qamp,
        mask_ang,
        cmp_ang,
        low_nibble,
        inl_lo,
        inl_hi,
        bit_mask,
    ) = unsafe {
        (
            vdupq_n_u8(b'\n'),
            vdupq_n_u8(b'\r'),
            vdupq_n_u8(0),
            vdupq_n_u8(!0x04),
            vdupq_n_u8(b'"'),
            vdupq_n_u8(!0x02),
            vdupq_n_u8(b'<'),
            vdupq_n_u8(0x0F),
            vld1q_u8(CM_INLINE_STOP_SET.low.as_ptr()),
            vld1q_u8(CM_INLINE_STOP_SET.high.as_ptr()),
            vld1q_u8(BIT_WEIGHTS.as_ptr()),
        )
    };

    if !gfm {
        for (b, slot) in out.iter_mut().take(full_blocks).enumerate() {
            let base = b * 64;
            let v0 = load(bytes, base);
            let v1 = load(bytes, base + 16);
            let v2 = load(bytes, base + 32);
            let v3 = load(bytes, base + 48);
            *slot = classify_block_cm(
                v0, v1, v2, v3, nl, cr, zero, mask_qamp, cmp_qamp, mask_ang, cmp_ang, low_nibble,
                inl_lo, inl_hi, bit_mask,
            );
        }
        if full_blocks < blocks {
            let base = full_blocks * 64;
            let rem = bytes.len() - base;
            let mut buf = [b'a'; 64];
            buf[..rem].copy_from_slice(&bytes[base..]);
            let mut blk = classify_block_cm(
                load(&buf, 0),
                load(&buf, 16),
                load(&buf, 32),
                load(&buf, 48),
                nl,
                cr,
                zero,
                mask_qamp,
                cmp_qamp,
                mask_ang,
                cmp_ang,
                low_nibble,
                inl_lo,
                inl_hi,
                bit_mask,
            );
            let valid = (1u64 << rem) - 1;
            blk.line_end &= valid;
            blk.inline_stop &= valid;
            blk.html_special &= valid;
            out[full_blocks] = blk;
        }
        return blocks;
    }

    // SAFETY: NEON is part of every AArch64 processor.
    let (ch_at, ch_tilde, ch_w, ch_colon, ch_slash) = unsafe {
        (
            vdupq_n_u8(b'@'),
            vdupq_n_u8(b'~'),
            vdupq_n_u8(b'w'),
            vdupq_n_u8(b':'),
            vdupq_n_u8(b'/'),
        )
    };

    for (b, slot) in out.iter_mut().take(full_blocks).enumerate() {
        let base = b * 64;
        let v0 = load(bytes, base);
        let v1 = load(bytes, base + 16);
        let v2 = load(bytes, base + 32);
        let v3 = load(bytes, base + 48);
        let next_byte = bytes.get(base + 64).copied().unwrap_or(b'a');

        let mut blk = classify_block_cm(
            v0, v1, v2, v3, nl, cr, zero, mask_qamp, cmp_qamp, mask_ang, cmp_ang, low_nibble,
            inl_lo, inl_hi, bit_mask,
        );

        // SAFETY: NEON is part of every AArch64 processor.
        let (v0_next, v1_next, v2_next, v3_next) = unsafe {
            (
                vextq_u8::<1>(v0, v1),
                vextq_u8::<1>(v1, v2),
                vextq_u8::<1>(v2, v3),
                vextq_u8::<1>(v3, vdupq_n_u8(next_byte)),
            )
        };
        let g0 = gfm_extra_lanes(v0, v0_next, ch_at, ch_tilde, ch_w, ch_colon, ch_slash);
        let g1 = gfm_extra_lanes(v1, v1_next, ch_at, ch_tilde, ch_w, ch_colon, ch_slash);
        let g2 = gfm_extra_lanes(v2, v2_next, ch_at, ch_tilde, ch_w, ch_colon, ch_slash);
        let g3 = gfm_extra_lanes(v3, v3_next, ch_at, ch_tilde, ch_w, ch_colon, ch_slash);
        blk.gfm_extra = movemask_64(g0, g1, g2, g3, bit_mask);
        *slot = blk;
    }

    if full_blocks < blocks {
        let base = full_blocks * 64;
        let rem = bytes.len() - base;
        let mut buf = [b'a'; 64];
        buf[..rem].copy_from_slice(&bytes[base..]);
        let v0 = load(&buf, 0);
        let v1 = load(&buf, 16);
        let v2 = load(&buf, 32);
        let v3 = load(&buf, 48);
        let mut blk = classify_block_cm(
            v0, v1, v2, v3, nl, cr, zero, mask_qamp, cmp_qamp, mask_ang, cmp_ang, low_nibble,
            inl_lo, inl_hi, bit_mask,
        );
        // SAFETY: NEON is part of every AArch64 processor.
        let (v0_next, v1_next, v2_next, v3_next) = unsafe {
            (
                vextq_u8::<1>(v0, v1),
                vextq_u8::<1>(v1, v2),
                vextq_u8::<1>(v2, v3),
                vextq_u8::<1>(v3, vdupq_n_u8(b'a')),
            )
        };
        let g0 = gfm_extra_lanes(v0, v0_next, ch_at, ch_tilde, ch_w, ch_colon, ch_slash);
        let g1 = gfm_extra_lanes(v1, v1_next, ch_at, ch_tilde, ch_w, ch_colon, ch_slash);
        let g2 = gfm_extra_lanes(v2, v2_next, ch_at, ch_tilde, ch_w, ch_colon, ch_slash);
        let g3 = gfm_extra_lanes(v3, v3_next, ch_at, ch_tilde, ch_w, ch_colon, ch_slash);
        let valid = (1u64 << rem) - 1;
        blk.line_end &= valid;
        blk.inline_stop &= valid;
        blk.html_special &= valid;
        blk.gfm_extra = movemask_64(g0, g1, g2, g3, bit_mask) & valid;
        out[full_blocks] = blk;
    }

    blocks
}

/// Lean 2-mask NEON Stage-1 classifier (`line_end` + CommonMark
/// inline/HTML stop union).
pub(crate) fn classify_line_and_stop(
    bytes: &[u8],
    out_line: &mut [u64],
    out_stop: &mut [u64],
) -> usize {
    let blocks = bytes
        .len()
        .div_ceil(64)
        .min(out_line.len())
        .min(out_stop.len());
    let full_blocks = blocks.min(bytes.len() / 64);

    // SAFETY: NEON is part of every AArch64 processor, and all table
    // slices are 16 bytes long.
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

    for b in 0..full_blocks {
        let base = b * 64;
        let v0 = load(bytes, base);
        let v1 = load(bytes, base + 16);
        let v2 = load(bytes, base + 32);
        let v3 = load(bytes, base + 48);

        let le0 = line_end_lanes(v0, nl, cr, zero);
        let le1 = line_end_lanes(v1, nl, cr, zero);
        let le2 = line_end_lanes(v2, nl, cr, zero);
        let le3 = line_end_lanes(v3, nl, cr, zero);

        let sp0 = set_lanes(v0, stop_lo, stop_hi, low_nibble);
        let sp1 = set_lanes(v1, stop_lo, stop_hi, low_nibble);
        let sp2 = set_lanes(v2, stop_lo, stop_hi, low_nibble);
        let sp3 = set_lanes(v3, stop_lo, stop_hi, low_nibble);

        out_line[b] = movemask_64(le0, le1, le2, le3, bit_mask);
        out_stop[b] = movemask_64(sp0, sp1, sp2, sp3, bit_mask);
    }

    if full_blocks < blocks {
        let base = full_blocks * 64;
        let rem = bytes.len() - base;
        let mut buf = [b'a'; 64];
        buf[..rem].copy_from_slice(&bytes[base..]);
        let v0 = load(&buf, 0);
        let v1 = load(&buf, 16);
        let v2 = load(&buf, 32);
        let v3 = load(&buf, 48);

        let le0 = line_end_lanes(v0, nl, cr, zero);
        let le1 = line_end_lanes(v1, nl, cr, zero);
        let le2 = line_end_lanes(v2, nl, cr, zero);
        let le3 = line_end_lanes(v3, nl, cr, zero);

        let sp0 = set_lanes(v0, stop_lo, stop_hi, low_nibble);
        let sp1 = set_lanes(v1, stop_lo, stop_hi, low_nibble);
        let sp2 = set_lanes(v2, stop_lo, stop_hi, low_nibble);
        let sp3 = set_lanes(v3, stop_lo, stop_hi, low_nibble);

        let valid = (1u64 << rem) - 1;
        out_line[full_blocks] = movemask_64(le0, le1, le2, le3, bit_mask) & valid;
        out_stop[full_blocks] = movemask_64(sp0, sp1, sp2, sp3, bit_mask) & valid;
    }

    blocks
}

/// Finds the first index `i >= from` where `bytes[i..]` starts with
/// `ww` or `:/`, on a slice at least 16 bytes long, using `vextq_u8`.
pub(crate) fn find_gfm_autolink_bigram(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    if from >= len || len - from < 2 {
        return len;
    }

    // SAFETY: NEON is part of every AArch64 processor.
    let (ch_w, ch_colon, ch_slash, ch_pad) = unsafe {
        (
            vdupq_n_u8(b'w'),
            vdupq_n_u8(b':'),
            vdupq_n_u8(b'/'),
            vdupq_n_u8(b'a'),
        )
    };

    let mut at = from;
    if len - at >= 16 {
        let mut cur = load(bytes, at);
        while len - at >= 32 {
            let next = load(bytes, at + 16);
            // SAFETY: NEON is part of every AArch64 processor.
            let shifted = unsafe { vextq_u8::<1>(cur, next) };
            // SAFETY: NEON is part of every AArch64 processor.
            let hit = unsafe {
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
        // Check the loaded 16-byte block `cur` with the real next byte
        // if one exists, or neutral padding if `cur` ends at `len`.
        let tail_next = if at + 16 < len {
            // SAFETY: NEON is part of every AArch64 processor.
            unsafe { vdupq_n_u8(bytes[at + 16]) }
        } else {
            ch_pad
        };
        // SAFETY: NEON is part of every AArch64 processor.
        let shifted = unsafe { vextq_u8::<1>(cur, tail_next) };
        // SAFETY: NEON is part of every AArch64 processor.
        let hit = unsafe {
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

    // Any remaining bytes (`at..len`, strictly fewer than 16) are
    // checked via an overlapping final 16-byte vector load.
    if at + 1 < len {
        let tail = len - 16;
        let v = load(bytes, tail);
        // SAFETY: NEON is part of every AArch64 processor.
        let shifted = unsafe { vextq_u8::<1>(v, ch_pad) };
        // SAFETY: NEON is part of every AArch64 processor.
        let hit = unsafe {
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

/// Finds the first unescaped `|` at or after `from` on NEON with
/// `escaped_pipe = ((bs << 1) | carry) & pipe` and 1-bit carry.
pub(crate) fn find_table_pipe(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    // SAFETY: NEON is part of every AArch64 processor.
    let (ch_pipe, ch_bs, bit_mask) = unsafe {
        (
            vdupq_n_u8(b'|'),
            vdupq_n_u8(b'\\'),
            vld1q_u8(BIT_WEIGHTS.as_ptr()),
        )
    };

    let mut at = from;
    let mut carry = 0u64;

    while len - at >= 64 {
        let v0 = load(bytes, at);
        let v1 = load(bytes, at + 16);
        let v2 = load(bytes, at + 32);
        let v3 = load(bytes, at + 48);

        // SAFETY: NEON is part of every AArch64 processor.
        let (p0, p1, p2, p3, b0, b1, b2, b3) = unsafe {
            (
                vceqq_u8(v0, ch_pipe),
                vceqq_u8(v1, ch_pipe),
                vceqq_u8(v2, ch_pipe),
                vceqq_u8(v3, ch_pipe),
                vceqq_u8(v0, ch_bs),
                vceqq_u8(v1, ch_bs),
                vceqq_u8(v2, ch_bs),
                vceqq_u8(v3, ch_bs),
            )
        };
        let pipe = movemask_64(p0, p1, p2, p3, bit_mask);
        let bs = movemask_64(b0, b1, b2, b3, bit_mask);
        let prev_bs = (bs << 1) | carry;
        let unescaped = pipe & !prev_bs;
        if unescaped != 0 {
            return at + unescaped.trailing_zeros() as usize;
        }
        carry = bs >> 63;
        at += 64;
    }

    while len - at >= 16 {
        let v = load(bytes, at);
        // SAFETY: NEON is part of every AArch64 processor.
        let (pipe4, bs4) = unsafe { (bits(vceqq_u8(v, ch_pipe)), bits(vceqq_u8(v, ch_bs))) };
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

/// Finds the first unescaped `|` or `\n` at or after `from`, along with
/// whether any escaped `|` occurred before it.
pub(crate) fn find_table_cell_end(bytes: &[u8], from: usize) -> (usize, bool) {
    let len = bytes.len();
    // SAFETY: NEON is part of every AArch64 processor.
    let (ch_pipe, ch_bs, ch_nl, bit_mask) = unsafe {
        (
            vdupq_n_u8(b'|'),
            vdupq_n_u8(b'\\'),
            vdupq_n_u8(b'\n'),
            vld1q_u8(BIT_WEIGHTS.as_ptr()),
        )
    };

    let mut at = from;
    let mut carry = 0u64;
    let mut saw_escaped = false;

    while len - at >= 64 {
        let v0 = load(bytes, at);
        let v1 = load(bytes, at + 16);
        let v2 = load(bytes, at + 32);
        let v3 = load(bytes, at + 48);

        // SAFETY: NEON is part of every AArch64 processor.
        let (p0, p1, p2, p3, b0, b1, b2, b3, n0, n1, n2, n3) = unsafe {
            (
                vceqq_u8(v0, ch_pipe),
                vceqq_u8(v1, ch_pipe),
                vceqq_u8(v2, ch_pipe),
                vceqq_u8(v3, ch_pipe),
                vceqq_u8(v0, ch_bs),
                vceqq_u8(v1, ch_bs),
                vceqq_u8(v2, ch_bs),
                vceqq_u8(v3, ch_bs),
                vceqq_u8(v0, ch_nl),
                vceqq_u8(v1, ch_nl),
                vceqq_u8(v2, ch_nl),
                vceqq_u8(v3, ch_nl),
            )
        };
        let pipe = movemask_64(p0, p1, p2, p3, bit_mask);
        let bs = movemask_64(b0, b1, b2, b3, bit_mask);
        let nl = movemask_64(n0, n1, n2, n3, bit_mask);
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
        let v = load(bytes, at);
        // SAFETY: NEON is part of every AArch64 processor.
        let (pipe4, bs4, nl4) = unsafe {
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

/// Computes 1-bit-per-byte masks of HTML special bytes (`&`, `<`, `>`,
/// `"`) in 64-byte blocks using `4 × uint8x16_t` NEON compression.
pub(crate) fn html_special_masks(bytes: &[u8], out: &mut [u64]) -> usize {
    let blocks = bytes.len().div_ceil(64).min(out.len());
    let full_blocks = blocks.min(bytes.len() / 64);

    // SAFETY: NEON is part of every AArch64 processor, and `BIT_WEIGHTS`
    // is 16 bytes long.
    let (mask_qamp, cmp_qamp, mask_ang, cmp_ang, bit_mask) = unsafe {
        (
            vdupq_n_u8(!0x04),
            vdupq_n_u8(b'"'),
            vdupq_n_u8(!0x02),
            vdupq_n_u8(b'<'),
            vld1q_u8(BIT_WEIGHTS.as_ptr()),
        )
    };

    for (b, slot) in out.iter_mut().take(full_blocks).enumerate() {
        let base = b * 64;
        let hs0 = html_special_lanes(load(bytes, base), mask_qamp, cmp_qamp, mask_ang, cmp_ang);
        let hs1 = html_special_lanes(
            load(bytes, base + 16),
            mask_qamp,
            cmp_qamp,
            mask_ang,
            cmp_ang,
        );
        let hs2 = html_special_lanes(
            load(bytes, base + 32),
            mask_qamp,
            cmp_qamp,
            mask_ang,
            cmp_ang,
        );
        let hs3 = html_special_lanes(
            load(bytes, base + 48),
            mask_qamp,
            cmp_qamp,
            mask_ang,
            cmp_ang,
        );
        *slot = movemask_64(hs0, hs1, hs2, hs3, bit_mask);
    }

    if full_blocks < blocks {
        let base = full_blocks * 64;
        let rem = bytes.len() - base;
        let mut buf = [b'a'; 64];
        buf[..rem].copy_from_slice(&bytes[base..]);
        let hs0 = html_special_lanes(load(&buf, 0), mask_qamp, cmp_qamp, mask_ang, cmp_ang);
        let hs1 = html_special_lanes(load(&buf, 16), mask_qamp, cmp_qamp, mask_ang, cmp_ang);
        let hs2 = html_special_lanes(load(&buf, 32), mask_qamp, cmp_qamp, mask_ang, cmp_ang);
        let hs3 = html_special_lanes(load(&buf, 48), mask_qamp, cmp_qamp, mask_ang, cmp_ang);
        let valid = (1u64 << rem) - 1;
        out[full_blocks] = movemask_64(hs0, hs1, hs2, hs3, bit_mask) & valid;
    }

    blocks
}

/// Computes 1-bit-per-byte masks of unescaped `|` bytes in 64-byte
/// blocks with 1-bit backslash carry on NEON.
pub(crate) fn table_pipe_masks(
    bytes: &[u8],
    out_unescaped_pipe: &mut [u64],
    out_has_escaped: &mut bool,
) -> usize {
    let blocks = bytes.len().div_ceil(64).min(out_unescaped_pipe.len());
    let full_blocks = blocks.min(bytes.len() / 64);

    // SAFETY: NEON is part of every AArch64 processor, and `BIT_WEIGHTS`
    // is 16 bytes long.
    let (ch_pipe, ch_bs, bit_mask) = unsafe {
        (
            vdupq_n_u8(b'|'),
            vdupq_n_u8(b'\\'),
            vld1q_u8(BIT_WEIGHTS.as_ptr()),
        )
    };

    let mut carry = 0u64;
    let mut any_escaped = 0u64;

    for (b, slot) in out_unescaped_pipe.iter_mut().take(full_blocks).enumerate() {
        let base = b * 64;
        let v0 = load(bytes, base);
        let v1 = load(bytes, base + 16);
        let v2 = load(bytes, base + 32);
        let v3 = load(bytes, base + 48);

        // SAFETY: NEON is part of every AArch64 processor.
        let (p0, p1, p2, p3, b0, b1, b2, b3) = unsafe {
            (
                vceqq_u8(v0, ch_pipe),
                vceqq_u8(v1, ch_pipe),
                vceqq_u8(v2, ch_pipe),
                vceqq_u8(v3, ch_pipe),
                vceqq_u8(v0, ch_bs),
                vceqq_u8(v1, ch_bs),
                vceqq_u8(v2, ch_bs),
                vceqq_u8(v3, ch_bs),
            )
        };
        let pipe = movemask_64(p0, p1, p2, p3, bit_mask);
        let bs = movemask_64(b0, b1, b2, b3, bit_mask);
        let prev_bs = (bs << 1) | carry;
        let escaped = prev_bs & pipe;
        *slot = pipe & !escaped;
        any_escaped |= escaped;
        carry = bs >> 63;
    }

    if full_blocks < blocks {
        let base = full_blocks * 64;
        let rem = bytes.len() - base;
        let mut buf = [b'a'; 64];
        buf[..rem].copy_from_slice(&bytes[base..]);
        let v0 = load(&buf, 0);
        let v1 = load(&buf, 16);
        let v2 = load(&buf, 32);
        let v3 = load(&buf, 48);

        // SAFETY: NEON is part of every AArch64 processor.
        let (p0, p1, p2, p3, b0, b1, b2, b3) = unsafe {
            (
                vceqq_u8(v0, ch_pipe),
                vceqq_u8(v1, ch_pipe),
                vceqq_u8(v2, ch_pipe),
                vceqq_u8(v3, ch_pipe),
                vceqq_u8(v0, ch_bs),
                vceqq_u8(v1, ch_bs),
                vceqq_u8(v2, ch_bs),
                vceqq_u8(v3, ch_bs),
            )
        };
        let valid = (1u64 << rem) - 1;
        let pipe = movemask_64(p0, p1, p2, p3, bit_mask) & valid;
        let bs = movemask_64(b0, b1, b2, b3, bit_mask) & valid;
        let prev_bs = (bs << 1) | carry;
        let escaped = prev_bs & pipe;
        out_unescaped_pipe[full_blocks] = (pipe & !escaped) & valid;
        any_escaped |= escaped;
    }

    *out_has_escaped = any_escaped != 0;
    blocks
}
