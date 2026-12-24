//! NEON on little-endian AArch64 (guarded by `target_feature = "neon"`
//! and `target_endian = "little"` in `lib.rs`).

use core::arch::aarch64::{
    uint8x16_t, vandq_u8, vceqq_u8, vdupq_n_u8, vget_lane_u64, vld1q_u8, vorrq_u8, vqtbl1q_u8,
    vreinterpret_u64_u8, vreinterpretq_u16_u8, vshrn_n_u16, vshrq_n_u8, vtstq_u8,
};

/// Sixteen bytes of `bytes` from `at`, as a vector.
#[inline(always)]
fn load(bytes: &[u8], at: usize) -> uint8x16_t {
    let window = &bytes[at..at + 16];
    // SAFETY: `window` is sixteen readable bytes, and the load reads
    // exactly those. This module is compiled only with `target_feature = "neon"`.
    unsafe { vld1q_u8(window.as_ptr()) }
}

/// Four bits for each lane of `lanes`, all set where the lane is: NEON
/// has no instruction that gathers one bit a lane, and narrowing each
/// sixteen-bit pair to eight bits is the usual stand-in. Lane 0 sits in
/// the least-significant nibble because this module is little-endian only.
#[inline(always)]
fn bits(lanes: uint8x16_t) -> u64 {
    // SAFETY: this module is compiled only with `target_feature = "neon"`.
    unsafe {
        vget_lane_u64::<0>(vreinterpret_u64_u8(vshrn_n_u16::<4>(vreinterpretq_u16_u8(
            lanes,
        ))))
    }
}

/// The lanes of `v` that are `\n`, `\r` or zero.
#[inline(always)]
fn line_end_lanes(v: uint8x16_t) -> uint8x16_t {
    // SAFETY: NEON is part of every AArch64 processor.
    unsafe {
        let newline = vceqq_u8(v, vdupq_n_u8(b'\n'));
        let carriage = vceqq_u8(v, vdupq_n_u8(b'\r'));
        let nul = vceqq_u8(v, vdupq_n_u8(0));
        vorrq_u8(vorrq_u8(newline, carriage), nul)
    }
}

/// The lanes of `v` that are `&`, `<`, `>` or `"`, two comparisons for
/// the four bytes as on x86-64.
#[inline(always)]
fn html_special_lanes(v: uint8x16_t) -> uint8x16_t {
    // SAFETY: NEON is part of every AArch64 processor.
    unsafe {
        let quote_or_amp = vceqq_u8(vandq_u8(v, vdupq_n_u8(!0x04)), vdupq_n_u8(b'"'));
        let angle = vceqq_u8(vandq_u8(v, vdupq_n_u8(!0x02)), vdupq_n_u8(b'<'));
        vorrq_u8(quote_or_amp, angle)
    }
}

/// The lanes of `v` in the set whose tables are `low` and `high` (see
/// [`crate::ByteSet`]). A table lookup with an index past fifteen
/// gives zero, so only the low half needs masking.
#[inline(always)]
fn set_lanes(v: uint8x16_t, low: uint8x16_t, high: uint8x16_t) -> uint8x16_t {
    // SAFETY: NEON is part of every AArch64 processor.
    unsafe {
        let by_low = vqtbl1q_u8(low, vandq_u8(v, vdupq_n_u8(0x0F)));
        let by_high = vqtbl1q_u8(high, vshrq_n_u8::<4>(v));
        vtstq_u8(by_low, by_high)
    }
}

#[inline]
pub(crate) fn find_line_end(bytes: &[u8], from: usize) -> usize {
    crate::search!(bytes, from, 2, v => bits(line_end_lanes(load(bytes, v))))
}

#[inline]
pub(crate) fn find_html_special(bytes: &[u8], from: usize) -> usize {
    crate::search!(bytes, from, 2, v => bits(html_special_lanes(load(bytes, v))))
}

/// [`crate::ByteSet::find`] for a set that fits its tables, on a slice
/// at least sixteen bytes long.
#[inline]
pub(crate) fn find_in_set(low: &[u8; 16], high: &[u8; 16], bytes: &[u8], from: usize) -> usize {
    let (low, high) = (load(low, 0), load(high, 0));
    crate::search!(bytes, from, 2, v => bits(set_lanes(load(bytes, v), low, high)))
}
