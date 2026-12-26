//! Little-endian 8-byte SWAR and sub-16-byte tail helpers shared by
//! the vector backends so short tails never stack-copy or call `memcpy`.

use crate::{CM_INLINE_STOP_TABLE, CM_LINE_STOP_TABLE};

const LO7: u64 = 0x7F7F_7F7F_7F7F_7F7F;
const HIGHS: u64 = 0x8080_8080_8080_8080;
const PACK_MSB: u64 = 0x0102_0408_1020_4080;

/// Compresses the MSB of each byte in `eq` (each byte `0x00` or `0x80`)
/// into bits `0..8` of the returned `u64`.
#[inline(always)]
fn compress_msb_8(eq: u64) -> u64 {
    ((eq >> 7).wrapping_mul(PACK_MSB)) >> 56
}

/// Returns `0x80` in every byte lane of `x` that equals `0x00` and
/// `0x00` elsewhere, with zero cross-byte carry or borrow.
#[inline(always)]
fn swar_zero_lanes(x: u64) -> u64 {
    !(((x & LO7).wrapping_add(LO7)) | x) & HIGHS
}

/// Returns an 8-bit mask of bytes equal to `needle` in `word`.
#[inline(always)]
fn swar_eq_8(word: u64, needle: u8) -> u64 {
    compress_msb_8(swar_zero_lanes(word ^ u64::from_ne_bytes([needle; 8])))
}

/// Returns an 8-bit mask of HTML special bytes (`&`, `<`, `>`, `"`) in `word`.
#[inline(always)]
fn swar_html_special_8(word: u64) -> u64 {
    let qamp = (word & 0xFBFB_FBFB_FBFB_FBFB) ^ 0x2222_2222_2222_2222;
    let ang = (word & 0xFDFD_FDFD_FDFD_FDFD) ^ 0x3C3C_3C3C_3C3C_3C3C;
    compress_msb_8(swar_zero_lanes(qamp) | swar_zero_lanes(ang))
}

/// Returns an 8-bit mask of `\n`, `\r`, or `\0` in `word`.
#[inline(always)]
fn swar_line_end_8(word: u64) -> u64 {
    let x_nl = word ^ 0x0A0A_0A0A_0A0A_0A0A;
    let x_cr = word ^ 0x0D0D_0D0D_0D0D_0D0D;
    compress_msb_8(swar_zero_lanes(x_nl) | swar_zero_lanes(x_cr) | swar_zero_lanes(word))
}

/// Returns the HTML special bitmask for `bytes` with `bytes.len() < 16`.
#[inline]
pub(crate) fn html_special_mask_short(bytes: &[u8]) -> u64 {
    let len = bytes.len();
    debug_assert!(len < 16);
    if len >= 8 {
        let ptr = bytes.as_ptr();
        // SAFETY: `8 <= len < 16`, so unaligned 8-byte reads at `0` and
        // `len - 8` are strictly within `bytes`.
        let (w0, w1) = unsafe {
            (
                core::ptr::read_unaligned(ptr.cast::<u64>()),
                core::ptr::read_unaligned(ptr.add(len - 8).cast::<u64>()),
            )
        };
        let m0 = swar_html_special_8(w0);
        let m1 = swar_html_special_8(w1) >> (16 - len);
        return m0 | (m1 << 8);
    }
    let mut mask = 0u64;
    let mut k = 0;
    while k < len {
        let b = bytes[k];
        if matches!(b, b'&' | b'<' | b'>' | b'"') {
            mask |= 1u64 << k;
        }
        k += 1;
    }
    mask
}

/// Returns `(pipe_mask, backslash_mask)` for `bytes` with `bytes.len() < 16`.
#[inline]
pub(crate) fn pipe_and_bs_masks_short(bytes: &[u8]) -> (u64, u64) {
    let len = bytes.len();
    debug_assert!(len < 16);
    if len >= 8 {
        let ptr = bytes.as_ptr();
        // SAFETY: `8 <= len < 16`, so unaligned 8-byte reads at `0` and
        // `len - 8` are strictly within `bytes`.
        let (w0, w1) = unsafe {
            (
                core::ptr::read_unaligned(ptr.cast::<u64>()),
                core::ptr::read_unaligned(ptr.add(len - 8).cast::<u64>()),
            )
        };
        let shift = 16 - len;
        let p = swar_eq_8(w0, b'|') | ((swar_eq_8(w1, b'|') >> shift) << 8);
        let b = swar_eq_8(w0, b'\\') | ((swar_eq_8(w1, b'\\') >> shift) << 8);
        return (p, b);
    }
    let mut pipe = 0u64;
    let mut bs = 0u64;
    let mut k = 0;
    while k < len {
        let b = bytes[k];
        if b == b'|' {
            pipe |= 1u64 << k;
        } else if b == b'\\' {
            bs |= 1u64 << k;
        }
        k += 1;
    }
    (pipe, bs)
}

/// Returns `(line_end, line_stop)` masks for `bytes` with `bytes.len() < 16`.
#[inline]
pub(crate) fn line_and_stop_masks_short(bytes: &[u8]) -> (u64, u64) {
    let len = bytes.len();
    debug_assert!(len < 16);
    let line = if len >= 8 {
        let ptr = bytes.as_ptr();
        // SAFETY: `8 <= len < 16`, so unaligned 8-byte reads at `0` and
        // `len - 8` are strictly within `bytes`.
        let (w0, w1) = unsafe {
            (
                core::ptr::read_unaligned(ptr.cast::<u64>()),
                core::ptr::read_unaligned(ptr.add(len - 8).cast::<u64>()),
            )
        };
        swar_line_end_8(w0) | ((swar_line_end_8(w1) >> (16 - len)) << 8)
    } else {
        let mut l = 0u64;
        let mut k = 0;
        while k < len {
            if matches!(bytes[k], b'\n' | b'\r' | 0) {
                l |= 1u64 << k;
            }
            k += 1;
        }
        l
    };
    let mut stop = 0u64;
    let mut k = 0;
    while k < len {
        if CM_LINE_STOP_TABLE[usize::from(bytes[k])] {
            stop |= 1u64 << k;
        }
        k += 1;
    }
    (line, stop)
}

/// Returns `(line, stop, html, gfm)` masks for `bytes` with `bytes.len() < 16`.
#[inline]
pub(crate) fn four_masks_short(bytes: &[u8], gfm: bool) -> (u64, u64, u64, u64) {
    let len = bytes.len();
    debug_assert!(len < 16);
    let mut line = 0u64;
    let mut stop = 0u64;
    let mut html = 0u64;
    let mut gfm_mask = 0u64;
    let mut k = 0;
    while k < len {
        let b = bytes[k];
        let bit = 1u64 << k;
        if matches!(b, b'\n' | b'\r' | 0) {
            line |= bit;
        }
        if CM_INLINE_STOP_TABLE[usize::from(b)] {
            stop |= bit;
        }
        if matches!(b, b'&' | b'<' | b'>' | b'"') {
            html |= bit;
        }
        if gfm
            && (matches!(b, b'@' | b'~')
                || (k + 1 < len
                    && ((b == b'w' && bytes[k + 1] == b'w')
                        || (b == b':' && bytes[k + 1] == b'/'))))
        {
            gfm_mask |= bit;
        }
        k += 1;
    }
    (line, stop, html, gfm_mask)
}
