//! x86-64 vector scans and Stage-1 classifiers on little-endian x86-64
//! (guarded by `target_feature = "sse2"` and `target_endian = "little"`
//! in `lib.rs`).
//!
//! Runtime ISA selection uses private per-function `OnceLock<unsafe fn(...)>`
//! slots resolved once via `std::is_x86_feature_detected!`:
//! - **AVX2** (`32 B` / `64 B` stride, duplicated 128-bit nibble tables,
//!   VEX-encoded 128-bit tails; no AVX-512),
//! - **SSSE3** (`16 B` stride with `pshufb` nibble tables),
//! - **SSE2** (`16 B` fixed-class comparisons and movemasks, scalar
//!   fallback for arbitrary `ByteSet`).
//!
//! Every loop and its helpers stay inside matching `#[target_feature]`
//! boundaries with hoisted tables and zero indirect calls or SSE/AVX
//! transitions inside hot loops.

use core::arch::x86_64::{
    __m128i, __m256i, _mm_and_si128, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8,
    _mm_or_si128, _mm_set1_epi8, _mm_setzero_si128, _mm_shuffle_epi8, _mm_srli_epi16,
    _mm256_and_si256, _mm256_cmpeq_epi8, _mm256_loadu_si256, _mm256_movemask_epi8, _mm256_or_si256,
    _mm256_set_m128i, _mm256_set1_epi8, _mm256_setzero_si256, _mm256_shuffle_epi8,
    _mm256_srli_epi16,
};
use std::sync::OnceLock;

use crate::{
    CM_INLINE_STOP_SET, CM_LINE_STOP_SET, Stage1Block, find_table_cell_end_scalar,
    find_table_pipe_scalar, scalar,
};

// =========================================================================
// Low-level vector load helpers
// =========================================================================

/// Sixteen bytes of `bytes` from `at`, as a 128-bit vector (SSE2).
#[inline(always)]
fn load128(bytes: &[u8], at: usize) -> __m128i {
    let window = &bytes[at..at + 16];
    // SAFETY: `window` is sixteen readable bytes, and an unaligned load
    // reads exactly those. SSE2 is part of every x86-64 processor.
    unsafe { _mm_loadu_si128(window.as_ptr().cast()) }
}

/// Sixteen bytes of `bytes` from `at`, VEX-encoded inside AVX2 functions.
///
/// # Safety
///
/// The processor must support AVX2.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn load128_avx2(bytes: &[u8], at: usize) -> __m128i {
    let window = &bytes[at..at + 16];
    // SAFETY: `window` is sixteen readable bytes and caller promises AVX2.
    unsafe { _mm_loadu_si128(window.as_ptr().cast()) }
}

/// Thirty-two bytes of `bytes` from `at`, as a 256-bit vector (AVX2).
///
/// # Safety
///
/// The processor must support AVX2.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn load256(bytes: &[u8], at: usize) -> __m256i {
    let window = &bytes[at..at + 32];
    // SAFETY: `window` is thirty-two readable bytes and caller promises AVX2.
    unsafe { _mm256_loadu_si256(window.as_ptr().cast()) }
}

/// Duplicates a 16-byte nibble table into both 128-bit lanes of a
/// 256-bit AVX2 vector without requiring 16-byte alignment on `table`.
///
/// # Safety
///
/// The processor must support AVX2.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn broadcast_table_avx2(table: &[u8; 16]) -> __m256i {
    #[allow(unused_unsafe)]
    // SAFETY: `table` is 16 readable bytes (unaligned load) and caller
    // promises AVX2.
    unsafe {
        let half = _mm_loadu_si128(table.as_ptr().cast());
        _mm256_set_m128i(half, half)
    }
}

// =========================================================================
// SSE2 / SSSE3 / AVX2 classification primitives
// =========================================================================

/// One bit per lane of `v` for `\n`, `\r`, or `\0` (SSE2, bits `0..16`).
#[inline(always)]
fn line_end_bits_128(v: __m128i, nl: __m128i, cr: __m128i, zero: __m128i) -> u64 {
    // SAFETY: SSE2 is part of every x86-64 processor.
    let lanes = unsafe {
        let m = _mm_or_si128(
            _mm_or_si128(_mm_cmpeq_epi8(v, nl), _mm_cmpeq_epi8(v, cr)),
            _mm_cmpeq_epi8(v, zero),
        );
        _mm_movemask_epi8(m)
    };
    u64::from(lanes as u16)
}

/// One bit per lane of `v` for `\n`, `\r`, or `\0` (AVX2, bits `0..32`).
///
/// # Safety
///
/// The processor must support AVX2.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn line_end_bits_256(v: __m256i, nl: __m256i, cr: __m256i, zero: __m256i) -> u64 {
    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let lanes = unsafe {
        let m = _mm256_or_si256(
            _mm256_or_si256(_mm256_cmpeq_epi8(v, nl), _mm256_cmpeq_epi8(v, cr)),
            _mm256_cmpeq_epi8(v, zero),
        );
        _mm256_movemask_epi8(m)
    };
    u64::from(lanes as u32)
}

/// One bit per lane of `v` for `&`, `<`, `>`, or `"` (SSE2, bits `0..16`).
#[inline(always)]
fn html_special_bits_128(
    v: __m128i,
    mask_qamp: __m128i,
    cmp_qamp: __m128i,
    mask_ang: __m128i,
    cmp_ang: __m128i,
) -> u64 {
    // SAFETY: SSE2 is part of every x86-64 processor.
    let lanes = unsafe {
        let quote_or_amp = _mm_cmpeq_epi8(_mm_and_si128(v, mask_qamp), cmp_qamp);
        let angle = _mm_cmpeq_epi8(_mm_and_si128(v, mask_ang), cmp_ang);
        _mm_movemask_epi8(_mm_or_si128(quote_or_amp, angle))
    };
    u64::from(lanes as u16)
}

/// One bit per lane of `v` for `&`, `<`, `>`, or `"` (AVX2, bits `0..32`).
///
/// # Safety
///
/// The processor must support AVX2.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn html_special_bits_256(
    v: __m256i,
    mask_qamp: __m256i,
    cmp_qamp: __m256i,
    mask_ang: __m256i,
    cmp_ang: __m256i,
) -> u64 {
    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let lanes = unsafe {
        let quote_or_amp = _mm256_cmpeq_epi8(_mm256_and_si256(v, mask_qamp), cmp_qamp);
        let angle = _mm256_cmpeq_epi8(_mm256_and_si256(v, mask_ang), cmp_ang);
        _mm256_movemask_epi8(_mm256_or_si256(quote_or_amp, angle))
    };
    u64::from(lanes as u32)
}

/// One bit per lane of `v` in the nibble-table set (SSSE3, bits `0..16`).
///
/// # Safety
///
/// The processor must support SSSE3.
#[inline]
#[target_feature(enable = "ssse3")]
unsafe fn set_bits_128(
    v: __m128i,
    low: __m128i,
    high: __m128i,
    nibble: __m128i,
    zero: __m128i,
) -> u64 {
    #[allow(unused_unsafe)]
    // SAFETY: caller promises SSSE3, and SSE2 is baseline on x86-64.
    let lanes = unsafe {
        let lo = _mm_and_si128(v, nibble);
        let hi = _mm_and_si128(_mm_srli_epi16::<4>(v), nibble);
        let by_low = _mm_shuffle_epi8(low, lo);
        let by_high = _mm_shuffle_epi8(high, hi);
        let miss = _mm_cmpeq_epi8(_mm_and_si128(by_low, by_high), zero);
        !(_mm_movemask_epi8(miss) as u16)
    };
    u64::from(lanes)
}

/// One bit per lane of `v` in the nibble-table set (AVX2, bits `0..32`).
/// Both low and shifted high nibbles are masked with `0x0F` before
/// lane-local `vpshufb`.
///
/// # Safety
///
/// The processor must support AVX2.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn set_bits_256(
    v: __m256i,
    low: __m256i,
    high: __m256i,
    nibble: __m256i,
    zero: __m256i,
) -> u64 {
    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let lanes = unsafe {
        let lo = _mm256_and_si256(v, nibble);
        let hi = _mm256_and_si256(_mm256_srli_epi16::<4>(v), nibble);
        let by_low = _mm256_shuffle_epi8(low, lo);
        let by_high = _mm256_shuffle_epi8(high, hi);
        let miss = _mm256_cmpeq_epi8(_mm256_and_si256(by_low, by_high), zero);
        !(_mm256_movemask_epi8(miss) as u32)
    };
    u64::from(lanes)
}

/// Fixed-class SSE2 CommonMark `inline_stop` bits (`\n`, `\r`, `!`,
/// `&`, `*`, `<`, `[`, `\`, `]`, `_`, `` ` ``).
#[inline(always)]
fn inline_stop_bits_sse2(v: __m128i) -> u64 {
    // SAFETY: SSE2 is part of every x86-64 processor.
    let lanes = unsafe {
        let m0 = _mm_or_si128(
            _mm_cmpeq_epi8(v, _mm_set1_epi8(b'\n' as i8)),
            _mm_cmpeq_epi8(v, _mm_set1_epi8(b'\r' as i8)),
        );
        let m1 = _mm_or_si128(
            _mm_cmpeq_epi8(v, _mm_set1_epi8(b'!' as i8)),
            _mm_cmpeq_epi8(v, _mm_set1_epi8(b'&' as i8)),
        );
        let m2 = _mm_or_si128(
            _mm_cmpeq_epi8(v, _mm_set1_epi8(b'*' as i8)),
            _mm_cmpeq_epi8(v, _mm_set1_epi8(b'<' as i8)),
        );
        let m3 = _mm_or_si128(
            // `[` (0x5B) and `_` (0x5F) differ only in bit 2 (0x04).
            _mm_cmpeq_epi8(
                _mm_and_si128(v, _mm_set1_epi8(!0x04u8 as i8)),
                _mm_set1_epi8(b'[' as i8),
            ),
            // `\` (0x5C) and `]` (0x5D) differ only in bit 0 (0x01).
            _mm_cmpeq_epi8(
                _mm_and_si128(v, _mm_set1_epi8(!0x01u8 as i8)),
                _mm_set1_epi8(b'\\' as i8),
            ),
        );
        let m4 = _mm_cmpeq_epi8(v, _mm_set1_epi8(b'`' as i8));
        let all = _mm_or_si128(_mm_or_si128(_mm_or_si128(m0, m1), _mm_or_si128(m2, m3)), m4);
        _mm_movemask_epi8(all)
    };
    u64::from(lanes as u16)
}

/// Fixed-class SSE2 union of CommonMark `inline_stop` and `html_special`
/// (`\n`, `\r`, `!`, `"`, `&`, `*`, `<`, `>`, `[`, `\`, `]`, `_`, `` ` ``).
#[inline(always)]
fn line_stop_bits_sse2(v: __m128i) -> u64 {
    // SAFETY: SSE2 is part of every x86-64 processor.
    let lanes = unsafe {
        let m0 = _mm_or_si128(
            _mm_cmpeq_epi8(v, _mm_set1_epi8(b'\n' as i8)),
            _mm_cmpeq_epi8(v, _mm_set1_epi8(b'\r' as i8)),
        );
        let m1 = _mm_or_si128(
            _mm_cmpeq_epi8(v, _mm_set1_epi8(b'!' as i8)),
            _mm_cmpeq_epi8(v, _mm_set1_epi8(b'*' as i8)),
        );
        let m2 = _mm_or_si128(
            // `"` (0x22) and `&` (0x26) differ only in bit 2 (0x04).
            _mm_cmpeq_epi8(
                _mm_and_si128(v, _mm_set1_epi8(!0x04u8 as i8)),
                _mm_set1_epi8(b'"' as i8),
            ),
            // `<` (0x3C) and `>` (0x3E) differ only in bit 1 (0x02).
            _mm_cmpeq_epi8(
                _mm_and_si128(v, _mm_set1_epi8(!0x02u8 as i8)),
                _mm_set1_epi8(b'<' as i8),
            ),
        );
        let m3 = _mm_or_si128(
            // `[` (0x5B) and `_` (0x5F) differ only in bit 2 (0x04).
            _mm_cmpeq_epi8(
                _mm_and_si128(v, _mm_set1_epi8(!0x04u8 as i8)),
                _mm_set1_epi8(b'[' as i8),
            ),
            // `\` (0x5C) and `]` (0x5D) differ only in bit 0 (0x01).
            _mm_cmpeq_epi8(
                _mm_and_si128(v, _mm_set1_epi8(!0x01u8 as i8)),
                _mm_set1_epi8(b'\\' as i8),
            ),
        );
        let m4 = _mm_cmpeq_epi8(v, _mm_set1_epi8(b'`' as i8));
        let all = _mm_or_si128(_mm_or_si128(_mm_or_si128(m0, m1), _mm_or_si128(m2, m3)), m4);
        _mm_movemask_epi8(all)
    };
    u64::from(lanes as u16)
}

/// GFM extra bits (`@`, `~`, `ww`, `:/`) for 16 bytes (SSE2/SSSE3).
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn gfm_extra_bits_128(
    v: __m128i,
    v_next: __m128i,
    ch_at: __m128i,
    ch_tilde: __m128i,
    ch_w: __m128i,
    ch_colon: __m128i,
    ch_slash: __m128i,
) -> u64 {
    // SAFETY: SSE2 is part of every x86-64 processor.
    let lanes = unsafe {
        let at_or_tilde = _mm_or_si128(_mm_cmpeq_epi8(v, ch_at), _mm_cmpeq_epi8(v, ch_tilde));
        let ww = _mm_and_si128(_mm_cmpeq_epi8(v, ch_w), _mm_cmpeq_epi8(v_next, ch_w));
        let cs = _mm_and_si128(
            _mm_cmpeq_epi8(v, ch_colon),
            _mm_cmpeq_epi8(v_next, ch_slash),
        );
        _mm_movemask_epi8(_mm_or_si128(at_or_tilde, _mm_or_si128(ww, cs)))
    };
    u64::from(lanes as u16)
}

/// GFM extra bits (`@`, `~`, `ww`, `:/`) for 32 bytes (AVX2).
///
/// # Safety
///
/// The processor must support AVX2.
#[inline]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn gfm_extra_bits_256(
    v: __m256i,
    v_next: __m256i,
    ch_at: __m256i,
    ch_tilde: __m256i,
    ch_w: __m256i,
    ch_colon: __m256i,
    ch_slash: __m256i,
) -> u64 {
    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let lanes = unsafe {
        let at_or_tilde =
            _mm256_or_si256(_mm256_cmpeq_epi8(v, ch_at), _mm256_cmpeq_epi8(v, ch_tilde));
        let ww = _mm256_and_si256(_mm256_cmpeq_epi8(v, ch_w), _mm256_cmpeq_epi8(v_next, ch_w));
        let cs = _mm256_and_si256(
            _mm256_cmpeq_epi8(v, ch_colon),
            _mm256_cmpeq_epi8(v_next, ch_slash),
        );
        _mm256_movemask_epi8(_mm256_or_si256(at_or_tilde, _mm256_or_si256(ww, cs)))
    };
    u64::from(lanes as u32)
}

// =========================================================================
// find_line_end: AVX2 (64B/32B) -> SSE2 (16B)
// =========================================================================

static FIND_LINE_END: OnceLock<unsafe fn(&[u8], usize) -> usize> = OnceLock::new();

#[inline]
pub(crate) fn find_line_end(bytes: &[u8], from: usize) -> usize {
    let func = *FIND_LINE_END.get_or_init(|| {
        if std::is_x86_feature_detected!("avx2") {
            find_line_end_avx2
        } else {
            find_line_end_sse2
        }
    });
    // SAFETY: `func` was chosen by checking CPU features above, and
    // `bytes.len() >= 16` is checked by `crate::find_line_end`.
    unsafe { func(bytes, from) }
}

unsafe fn find_line_end_sse2(bytes: &[u8], from: usize) -> usize {
    // SAFETY: SSE2 is part of every x86-64 processor.
    let (nl, cr, zero) = unsafe {
        (
            _mm_set1_epi8(b'\n' as i8),
            _mm_set1_epi8(b'\r' as i8),
            _mm_setzero_si128(),
        )
    };
    crate::search!(bytes, from, 0, v => line_end_bits_128(load128(bytes, v), nl, cr, zero))
}

#[target_feature(enable = "avx2")]
unsafe fn find_line_end_avx2(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    if from >= len {
        return len;
    }
    if len < 32 {
        #[allow(unused_unsafe)]
        // SAFETY: caller promises AVX2; 128-bit intrinsics here are VEX-encoded.
        let (nl, cr, zero) = unsafe {
            (
                _mm_set1_epi8(b'\n' as i8),
                _mm_set1_epi8(b'\r' as i8),
                _mm_setzero_si128(),
            )
        };
        let mut at = from;
        if len - at >= 16 {
            #[allow(unused_unsafe)]
            // SAFETY: `at + 16 <= len` and caller promises AVX2.
            let v = unsafe { load128_avx2(bytes, at) };
            #[allow(unused_unsafe)]
            // SAFETY: caller promises AVX2 (VEX-encoded 128-bit ops).
            let hits = unsafe {
                let m = _mm_or_si128(
                    _mm_or_si128(_mm_cmpeq_epi8(v, nl), _mm_cmpeq_epi8(v, cr)),
                    _mm_cmpeq_epi8(v, zero),
                );
                u64::from(_mm_movemask_epi8(m) as u16)
            };
            if hits != 0 {
                return at + hits.trailing_zeros() as usize;
            }
            at += 16;
        }
        if at < len {
            let tail = len - 16;
            #[allow(unused_unsafe)]
            // SAFETY: `len >= 16` so `tail + 16 == len`; caller promises AVX2.
            let v = unsafe { load128_avx2(bytes, tail) };
            #[allow(unused_unsafe)]
            // SAFETY: caller promises AVX2.
            let hits = unsafe {
                let m = _mm_or_si128(
                    _mm_or_si128(_mm_cmpeq_epi8(v, nl), _mm_cmpeq_epi8(v, cr)),
                    _mm_cmpeq_epi8(v, zero),
                );
                u64::from(_mm_movemask_epi8(m) as u16)
            } >> (at - tail);
            if hits != 0 {
                return at + hits.trailing_zeros() as usize;
            }
        }
        return len;
    }

    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let (nl, cr, zero) = unsafe {
        (
            _mm256_set1_epi8(b'\n' as i8),
            _mm256_set1_epi8(b'\r' as i8),
            _mm256_setzero_si256(),
        )
    };
    let mut at = from;
    while len - at >= 64 {
        // SAFETY: `at + 64 <= len` and caller promises AVX2.
        let m0 = unsafe { line_end_bits_256(load256(bytes, at), nl, cr, zero) };
        // SAFETY: `at + 64 <= len` and caller promises AVX2.
        let m1 = unsafe { line_end_bits_256(load256(bytes, at + 32), nl, cr, zero) };
        let hits = m0 | (m1 << 32);
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
        at += 64;
    }
    while len - at >= 32 {
        // SAFETY: `at + 32 <= len` and caller promises AVX2.
        let hits = unsafe { line_end_bits_256(load256(bytes, at), nl, cr, zero) };
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
        at += 32;
    }
    if at < len {
        let tail = len - 32;
        // SAFETY: `len >= 32` so `tail + 32 == len`; caller promises AVX2.
        let hits = unsafe { line_end_bits_256(load256(bytes, tail), nl, cr, zero) } >> (at - tail);
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
    }
    len
}

// =========================================================================
// find_html_special: AVX2 (64B/32B) -> SSE2 (16B)
// =========================================================================

static FIND_HTML_SPECIAL: OnceLock<unsafe fn(&[u8], usize) -> usize> = OnceLock::new();

#[inline]
pub(crate) fn find_html_special(bytes: &[u8], from: usize) -> usize {
    let func = *FIND_HTML_SPECIAL.get_or_init(|| {
        if std::is_x86_feature_detected!("avx2") {
            find_html_special_avx2
        } else {
            find_html_special_sse2
        }
    });
    // SAFETY: `func` was chosen by checking CPU features above, and
    // `bytes.len() >= 16` is checked by `crate::find_html_special`.
    unsafe { func(bytes, from) }
}

unsafe fn find_html_special_sse2(bytes: &[u8], from: usize) -> usize {
    // SAFETY: SSE2 is part of every x86-64 processor.
    let (mask_qamp, cmp_qamp, mask_ang, cmp_ang) = unsafe {
        (
            _mm_set1_epi8(!0x04u8 as i8),
            _mm_set1_epi8(b'"' as i8),
            _mm_set1_epi8(!0x02u8 as i8),
            _mm_set1_epi8(b'<' as i8),
        )
    };
    crate::search!(
        bytes,
        from,
        0,
        v => html_special_bits_128(load128(bytes, v), mask_qamp, cmp_qamp, mask_ang, cmp_ang)
    )
}

#[target_feature(enable = "avx2")]
unsafe fn find_html_special_avx2(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    if from >= len {
        return len;
    }
    if len < 32 {
        #[allow(unused_unsafe)]
        // SAFETY: caller promises AVX2 (VEX-encoded 128-bit ops).
        let (mask_qamp, cmp_qamp, mask_ang, cmp_ang) = unsafe {
            (
                _mm_set1_epi8(!0x04u8 as i8),
                _mm_set1_epi8(b'"' as i8),
                _mm_set1_epi8(!0x02u8 as i8),
                _mm_set1_epi8(b'<' as i8),
            )
        };
        let mut at = from;
        if len - at >= 16 {
            #[allow(unused_unsafe)]
            // SAFETY: `at + 16 <= len` and caller promises AVX2.
            let v = unsafe { load128_avx2(bytes, at) };
            #[allow(unused_unsafe)]
            // SAFETY: caller promises AVX2.
            let hits = unsafe {
                let qa = _mm_cmpeq_epi8(_mm_and_si128(v, mask_qamp), cmp_qamp);
                let ang = _mm_cmpeq_epi8(_mm_and_si128(v, mask_ang), cmp_ang);
                u64::from(_mm_movemask_epi8(_mm_or_si128(qa, ang)) as u16)
            };
            if hits != 0 {
                return at + hits.trailing_zeros() as usize;
            }
            at += 16;
        }
        if at < len {
            let tail = len - 16;
            #[allow(unused_unsafe)]
            // SAFETY: `len >= 16` so `tail + 16 == len`; caller promises AVX2.
            let v = unsafe { load128_avx2(bytes, tail) };
            #[allow(unused_unsafe)]
            // SAFETY: caller promises AVX2.
            let hits = unsafe {
                let qa = _mm_cmpeq_epi8(_mm_and_si128(v, mask_qamp), cmp_qamp);
                let ang = _mm_cmpeq_epi8(_mm_and_si128(v, mask_ang), cmp_ang);
                u64::from(_mm_movemask_epi8(_mm_or_si128(qa, ang)) as u16)
            } >> (at - tail);
            if hits != 0 {
                return at + hits.trailing_zeros() as usize;
            }
        }
        return len;
    }

    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let (mask_qamp, cmp_qamp, mask_ang, cmp_ang) = unsafe {
        (
            _mm256_set1_epi8(!0x04u8 as i8),
            _mm256_set1_epi8(b'"' as i8),
            _mm256_set1_epi8(!0x02u8 as i8),
            _mm256_set1_epi8(b'<' as i8),
        )
    };
    let mut at = from;
    while len - at >= 64 {
        // SAFETY: `at + 64 <= len` and caller promises AVX2.
        let m0 = unsafe {
            html_special_bits_256(load256(bytes, at), mask_qamp, cmp_qamp, mask_ang, cmp_ang)
        };
        // SAFETY: `at + 64 <= len` and caller promises AVX2.
        let m1 = unsafe {
            html_special_bits_256(
                load256(bytes, at + 32),
                mask_qamp,
                cmp_qamp,
                mask_ang,
                cmp_ang,
            )
        };
        let hits = m0 | (m1 << 32);
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
        at += 64;
    }
    while len - at >= 32 {
        // SAFETY: `at + 32 <= len` and caller promises AVX2.
        let hits = unsafe {
            html_special_bits_256(load256(bytes, at), mask_qamp, cmp_qamp, mask_ang, cmp_ang)
        };
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
        at += 32;
    }
    if at < len {
        let tail = len - 32;
        // SAFETY: `len >= 32` so `tail + 32 == len`; caller promises AVX2.
        let hits = unsafe {
            html_special_bits_256(load256(bytes, tail), mask_qamp, cmp_qamp, mask_ang, cmp_ang)
        } >> (at - tail);
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
    }
    len
}

// =========================================================================
// ByteSet::find: AVX2 (64B/32B) -> SSSE3 (16B) -> scalar
// =========================================================================

type FindInSetFn = unsafe fn(&[u8; 16], &[u8; 16], &[bool; 256], &[u8], usize) -> usize;

static FIND_IN_SET: OnceLock<FindInSetFn> = OnceLock::new();

#[inline]
pub(crate) fn find_in_set(
    low: &[u8; 16],
    high: &[u8; 16],
    table: &[bool; 256],
    bytes: &[u8],
    from: usize,
) -> usize {
    let func = *FIND_IN_SET.get_or_init(|| {
        if std::is_x86_feature_detected!("avx2") {
            find_in_set_avx2
        } else if std::is_x86_feature_detected!("ssse3") {
            find_in_set_ssse3
        } else {
            find_in_set_scalar
        }
    });
    // SAFETY: `func` was selected via runtime CPU feature detection and
    // `bytes.len() >= 16` is checked by `ByteSet::find`.
    unsafe { func(low, high, table, bytes, from) }
}

unsafe fn find_in_set_scalar(
    _low: &[u8; 16],
    _high: &[u8; 16],
    table: &[bool; 256],
    bytes: &[u8],
    from: usize,
) -> usize {
    scalar(bytes, from, |byte| table[usize::from(byte)])
}

#[target_feature(enable = "ssse3")]
unsafe fn find_in_set_ssse3(
    low: &[u8; 16],
    high: &[u8; 16],
    _table: &[bool; 256],
    bytes: &[u8],
    from: usize,
) -> usize {
    let (low, high) = (load128(low, 0), load128(high, 0));
    #[allow(unused_unsafe)]
    // SAFETY: SSE2 is part of every x86-64 processor.
    let (nibble, zero) = unsafe { (_mm_set1_epi8(0x0F), _mm_setzero_si128()) };
    crate::search!(
        bytes,
        from,
        0,
        v => {
            // SAFETY: caller promises SSSE3.
            unsafe { set_bits_128(load128(bytes, v), low, high, nibble, zero) }
        }
    )
}

#[target_feature(enable = "avx2")]
unsafe fn find_in_set_avx2(
    low: &[u8; 16],
    high: &[u8; 16],
    _table: &[bool; 256],
    bytes: &[u8],
    from: usize,
) -> usize {
    let len = bytes.len();
    if from >= len {
        return len;
    }
    if len < 32 {
        // SAFETY: `low` and `high` are 16 bytes; caller promises AVX2
        // (which includes SSSE3, VEX-encoded).
        let (low128, high128) = unsafe { (load128_avx2(low, 0), load128_avx2(high, 0)) };
        #[allow(unused_unsafe)]
        // SAFETY: caller promises AVX2.
        let (nibble, zero) = unsafe { (_mm_set1_epi8(0x0F), _mm_setzero_si128()) };
        let mut at = from;
        if len - at >= 16 {
            // SAFETY: `at + 16 <= len` and caller promises AVX2.
            let v = unsafe { load128_avx2(bytes, at) };
            #[allow(unused_unsafe)]
            // SAFETY: caller promises AVX2 (VEX-encoded `vpshufb`).
            let hits = unsafe {
                let lo = _mm_and_si128(v, nibble);
                let hi = _mm_and_si128(_mm_srli_epi16::<4>(v), nibble);
                let miss = _mm_cmpeq_epi8(
                    _mm_and_si128(_mm_shuffle_epi8(low128, lo), _mm_shuffle_epi8(high128, hi)),
                    zero,
                );
                u64::from(!(_mm_movemask_epi8(miss) as u16))
            };
            if hits != 0 {
                return at + hits.trailing_zeros() as usize;
            }
            at += 16;
        }
        if at < len {
            let tail = len - 16;
            // SAFETY: `len >= 16` so `tail + 16 == len`; caller promises AVX2.
            let v = unsafe { load128_avx2(bytes, tail) };
            #[allow(unused_unsafe)]
            // SAFETY: caller promises AVX2.
            let hits = unsafe {
                let lo = _mm_and_si128(v, nibble);
                let hi = _mm_and_si128(_mm_srli_epi16::<4>(v), nibble);
                let miss = _mm_cmpeq_epi8(
                    _mm_and_si128(_mm_shuffle_epi8(low128, lo), _mm_shuffle_epi8(high128, hi)),
                    zero,
                );
                u64::from(!(_mm_movemask_epi8(miss) as u16))
            } >> (at - tail);
            if hits != 0 {
                return at + hits.trailing_zeros() as usize;
            }
        }
        return len;
    }

    // SAFETY: caller promises AVX2.
    let (low256, high256) = unsafe { (broadcast_table_avx2(low), broadcast_table_avx2(high)) };
    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let (nibble, zero) = unsafe { (_mm256_set1_epi8(0x0F), _mm256_setzero_si256()) };

    let mut at = from;
    while len - at >= 64 {
        // SAFETY: `at + 64 <= len` and caller promises AVX2.
        let m0 = unsafe { set_bits_256(load256(bytes, at), low256, high256, nibble, zero) };
        // SAFETY: `at + 64 <= len` and caller promises AVX2.
        let m1 = unsafe { set_bits_256(load256(bytes, at + 32), low256, high256, nibble, zero) };
        let hits = m0 | (m1 << 32);
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
        at += 64;
    }
    while len - at >= 32 {
        // SAFETY: `at + 32 <= len` and caller promises AVX2.
        let hits = unsafe { set_bits_256(load256(bytes, at), low256, high256, nibble, zero) };
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
        at += 32;
    }
    if at < len {
        let tail = len - 32;
        // SAFETY: `len >= 32` so `tail + 32 == len`; caller promises AVX2.
        let hits = unsafe { set_bits_256(load256(bytes, tail), low256, high256, nibble, zero) }
            >> (at - tail);
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
    }
    len
}

// =========================================================================
// classify_tile_64: AVX2 (2 × 32B) -> SSSE3 (4 × 16B) -> SSE2 (4 × 16B)
// =========================================================================

type ClassifyTileFn = unsafe fn(&[u8], &mut [Stage1Block], bool) -> usize;

static CLASSIFY_TILE_64: OnceLock<ClassifyTileFn> = OnceLock::new();

#[inline]
pub(crate) fn classify_tile_64(bytes: &[u8], out: &mut [Stage1Block], gfm: bool) -> usize {
    let func = *CLASSIFY_TILE_64.get_or_init(|| {
        if std::is_x86_feature_detected!("avx2") {
            classify_tile_64_avx2
        } else if std::is_x86_feature_detected!("ssse3") {
            classify_tile_64_ssse3
        } else {
            classify_tile_64_sse2
        }
    });
    // SAFETY: `func` was chosen via runtime CPU feature detection.
    unsafe { func(bytes, out, gfm) }
}

/// Helper: classifies one 64-byte slice `src[base..base+64]` (and
/// `src[base+1..base+65]` when `gfm` is true) on SSE2.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn classify_block_sse2(
    src: &[u8],
    base: usize,
    gfm: bool,
    nl: __m128i,
    cr: __m128i,
    zero: __m128i,
    mask_qamp: __m128i,
    cmp_qamp: __m128i,
    mask_ang: __m128i,
    cmp_ang: __m128i,
    ch_at: __m128i,
    ch_tilde: __m128i,
    ch_w: __m128i,
    ch_colon: __m128i,
    ch_slash: __m128i,
) -> Stage1Block {
    let v0 = load128(src, base);
    let v1 = load128(src, base + 16);
    let v2 = load128(src, base + 32);
    let v3 = load128(src, base + 48);

    let line_end = line_end_bits_128(v0, nl, cr, zero)
        | (line_end_bits_128(v1, nl, cr, zero) << 16)
        | (line_end_bits_128(v2, nl, cr, zero) << 32)
        | (line_end_bits_128(v3, nl, cr, zero) << 48);

    let inline_stop = inline_stop_bits_sse2(v0)
        | (inline_stop_bits_sse2(v1) << 16)
        | (inline_stop_bits_sse2(v2) << 32)
        | (inline_stop_bits_sse2(v3) << 48);

    let html_special = html_special_bits_128(v0, mask_qamp, cmp_qamp, mask_ang, cmp_ang)
        | (html_special_bits_128(v1, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 16)
        | (html_special_bits_128(v2, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 32)
        | (html_special_bits_128(v3, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 48);

    let gfm_extra = if gfm {
        let n0 = load128(src, base + 1);
        let n1 = load128(src, base + 17);
        let n2 = load128(src, base + 33);
        let n3 = load128(src, base + 49);
        gfm_extra_bits_128(v0, n0, ch_at, ch_tilde, ch_w, ch_colon, ch_slash)
            | (gfm_extra_bits_128(v1, n1, ch_at, ch_tilde, ch_w, ch_colon, ch_slash) << 16)
            | (gfm_extra_bits_128(v2, n2, ch_at, ch_tilde, ch_w, ch_colon, ch_slash) << 32)
            | (gfm_extra_bits_128(v3, n3, ch_at, ch_tilde, ch_w, ch_colon, ch_slash) << 48)
    } else {
        0
    };

    Stage1Block {
        line_end,
        inline_stop,
        html_special,
        gfm_extra,
    }
}

unsafe fn classify_tile_64_sse2(bytes: &[u8], out: &mut [Stage1Block], gfm: bool) -> usize {
    let blocks = bytes.len().div_ceil(64).min(out.len());
    if blocks == 0 {
        return 0;
    }
    let fast_blocks = if gfm {
        blocks.min((bytes.len() - 1) / 64)
    } else {
        blocks.min(bytes.len() / 64)
    };

    // SAFETY: SSE2 is part of every x86-64 processor.
    let (
        nl,
        cr,
        zero,
        mask_qamp,
        cmp_qamp,
        mask_ang,
        cmp_ang,
        ch_at,
        ch_tilde,
        ch_w,
        ch_colon,
        ch_slash,
    ) = unsafe {
        (
            _mm_set1_epi8(b'\n' as i8),
            _mm_set1_epi8(b'\r' as i8),
            _mm_setzero_si128(),
            _mm_set1_epi8(!0x04u8 as i8),
            _mm_set1_epi8(b'"' as i8),
            _mm_set1_epi8(!0x02u8 as i8),
            _mm_set1_epi8(b'<' as i8),
            _mm_set1_epi8(b'@' as i8),
            _mm_set1_epi8(b'~' as i8),
            _mm_set1_epi8(b'w' as i8),
            _mm_set1_epi8(b':' as i8),
            _mm_set1_epi8(b'/' as i8),
        )
    };

    for (b, slot) in out.iter_mut().take(fast_blocks).enumerate() {
        *slot = classify_block_sse2(
            bytes,
            b * 64,
            gfm,
            nl,
            cr,
            zero,
            mask_qamp,
            cmp_qamp,
            mask_ang,
            cmp_ang,
            ch_at,
            ch_tilde,
            ch_w,
            ch_colon,
            ch_slash,
        );
    }

    if fast_blocks < blocks {
        let base = fast_blocks * 64;
        let rem = (bytes.len() - base).min(64);
        let mut buf = [b'a'; 65];
        buf[..rem].copy_from_slice(&bytes[base..base + rem]);
        if base + rem < bytes.len() {
            buf[rem] = bytes[base + rem];
        }
        let mut blk = classify_block_sse2(
            &buf, 0, gfm, nl, cr, zero, mask_qamp, cmp_qamp, mask_ang, cmp_ang, ch_at, ch_tilde,
            ch_w, ch_colon, ch_slash,
        );
        let valid = if rem == 64 {
            u64::MAX
        } else {
            (1u64 << rem) - 1
        };
        blk.line_end &= valid;
        blk.inline_stop &= valid;
        blk.html_special &= valid;
        blk.gfm_extra &= valid;
        out[fast_blocks] = blk;
    }

    blocks
}

/// Helper: classifies one 64-byte slice on SSSE3.
///
/// # Safety
///
/// The processor must support SSSE3.
#[inline]
#[target_feature(enable = "ssse3")]
#[allow(clippy::too_many_arguments)]
unsafe fn classify_block_ssse3(
    src: &[u8],
    base: usize,
    gfm: bool,
    nl: __m128i,
    cr: __m128i,
    zero: __m128i,
    mask_qamp: __m128i,
    cmp_qamp: __m128i,
    mask_ang: __m128i,
    cmp_ang: __m128i,
    nibble: __m128i,
    inl_lo: __m128i,
    inl_hi: __m128i,
    ch_at: __m128i,
    ch_tilde: __m128i,
    ch_w: __m128i,
    ch_colon: __m128i,
    ch_slash: __m128i,
) -> Stage1Block {
    let v0 = load128(src, base);
    let v1 = load128(src, base + 16);
    let v2 = load128(src, base + 32);
    let v3 = load128(src, base + 48);

    let line_end = line_end_bits_128(v0, nl, cr, zero)
        | (line_end_bits_128(v1, nl, cr, zero) << 16)
        | (line_end_bits_128(v2, nl, cr, zero) << 32)
        | (line_end_bits_128(v3, nl, cr, zero) << 48);

    // SAFETY: caller promises SSSE3.
    let inline_stop = unsafe {
        set_bits_128(v0, inl_lo, inl_hi, nibble, zero)
            | (set_bits_128(v1, inl_lo, inl_hi, nibble, zero) << 16)
            | (set_bits_128(v2, inl_lo, inl_hi, nibble, zero) << 32)
            | (set_bits_128(v3, inl_lo, inl_hi, nibble, zero) << 48)
    };

    let html_special = html_special_bits_128(v0, mask_qamp, cmp_qamp, mask_ang, cmp_ang)
        | (html_special_bits_128(v1, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 16)
        | (html_special_bits_128(v2, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 32)
        | (html_special_bits_128(v3, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 48);

    let gfm_extra = if gfm {
        let n0 = load128(src, base + 1);
        let n1 = load128(src, base + 17);
        let n2 = load128(src, base + 33);
        let n3 = load128(src, base + 49);
        gfm_extra_bits_128(v0, n0, ch_at, ch_tilde, ch_w, ch_colon, ch_slash)
            | (gfm_extra_bits_128(v1, n1, ch_at, ch_tilde, ch_w, ch_colon, ch_slash) << 16)
            | (gfm_extra_bits_128(v2, n2, ch_at, ch_tilde, ch_w, ch_colon, ch_slash) << 32)
            | (gfm_extra_bits_128(v3, n3, ch_at, ch_tilde, ch_w, ch_colon, ch_slash) << 48)
    } else {
        0
    };

    Stage1Block {
        line_end,
        inline_stop,
        html_special,
        gfm_extra,
    }
}

#[target_feature(enable = "ssse3")]
unsafe fn classify_tile_64_ssse3(bytes: &[u8], out: &mut [Stage1Block], gfm: bool) -> usize {
    let blocks = bytes.len().div_ceil(64).min(out.len());
    if blocks == 0 {
        return 0;
    }
    let fast_blocks = if gfm {
        blocks.min((bytes.len() - 1) / 64)
    } else {
        blocks.min(bytes.len() / 64)
    };

    let inl_lo = load128(&CM_INLINE_STOP_SET.low, 0);
    let inl_hi = load128(&CM_INLINE_STOP_SET.high, 0);
    #[allow(unused_unsafe)]
    // SAFETY: SSE2 is part of every x86-64 processor.
    let (
        nl,
        cr,
        zero,
        mask_qamp,
        cmp_qamp,
        mask_ang,
        cmp_ang,
        nibble,
        ch_at,
        ch_tilde,
        ch_w,
        ch_colon,
        ch_slash,
    ) = unsafe {
        (
            _mm_set1_epi8(b'\n' as i8),
            _mm_set1_epi8(b'\r' as i8),
            _mm_setzero_si128(),
            _mm_set1_epi8(!0x04u8 as i8),
            _mm_set1_epi8(b'"' as i8),
            _mm_set1_epi8(!0x02u8 as i8),
            _mm_set1_epi8(b'<' as i8),
            _mm_set1_epi8(0x0F),
            _mm_set1_epi8(b'@' as i8),
            _mm_set1_epi8(b'~' as i8),
            _mm_set1_epi8(b'w' as i8),
            _mm_set1_epi8(b':' as i8),
            _mm_set1_epi8(b'/' as i8),
        )
    };

    for (b, slot) in out.iter_mut().take(fast_blocks).enumerate() {
        // SAFETY: caller promises SSSE3.
        *slot = unsafe {
            classify_block_ssse3(
                bytes,
                b * 64,
                gfm,
                nl,
                cr,
                zero,
                mask_qamp,
                cmp_qamp,
                mask_ang,
                cmp_ang,
                nibble,
                inl_lo,
                inl_hi,
                ch_at,
                ch_tilde,
                ch_w,
                ch_colon,
                ch_slash,
            )
        };
    }

    if fast_blocks < blocks {
        let base = fast_blocks * 64;
        let rem = (bytes.len() - base).min(64);
        let mut buf = [b'a'; 65];
        buf[..rem].copy_from_slice(&bytes[base..base + rem]);
        if base + rem < bytes.len() {
            buf[rem] = bytes[base + rem];
        }
        // SAFETY: caller promises SSSE3.
        let mut blk = unsafe {
            classify_block_ssse3(
                &buf, 0, gfm, nl, cr, zero, mask_qamp, cmp_qamp, mask_ang, cmp_ang, nibble, inl_lo,
                inl_hi, ch_at, ch_tilde, ch_w, ch_colon, ch_slash,
            )
        };
        let valid = if rem == 64 {
            u64::MAX
        } else {
            (1u64 << rem) - 1
        };
        blk.line_end &= valid;
        blk.inline_stop &= valid;
        blk.html_special &= valid;
        blk.gfm_extra &= valid;
        out[fast_blocks] = blk;
    }

    blocks
}

/// Helper: classifies one 64-byte slice (`2 × 32B`) on AVX2 without GFM.
///
/// # Safety
///
/// The processor must support AVX2.
#[inline]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn classify_block_cm_avx2(
    v0: __m256i,
    v1: __m256i,
    nl: __m256i,
    cr: __m256i,
    zero: __m256i,
    mask_qamp: __m256i,
    cmp_qamp: __m256i,
    mask_ang: __m256i,
    cmp_ang: __m256i,
    nibble: __m256i,
    inl_lo: __m256i,
    inl_hi: __m256i,
) -> Stage1Block {
    // SAFETY: caller promises AVX2.
    unsafe {
        let line_end =
            line_end_bits_256(v0, nl, cr, zero) | (line_end_bits_256(v1, nl, cr, zero) << 32);
        let inline_stop = set_bits_256(v0, inl_lo, inl_hi, nibble, zero)
            | (set_bits_256(v1, inl_lo, inl_hi, nibble, zero) << 32);
        let html_special = html_special_bits_256(v0, mask_qamp, cmp_qamp, mask_ang, cmp_ang)
            | (html_special_bits_256(v1, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 32);
        Stage1Block {
            line_end,
            inline_stop,
            html_special,
            gfm_extra: 0,
        }
    }
}

#[target_feature(enable = "avx2")]
unsafe fn classify_tile_64_avx2(bytes: &[u8], out: &mut [Stage1Block], gfm: bool) -> usize {
    let blocks = bytes.len().div_ceil(64).min(out.len());
    if blocks == 0 {
        return 0;
    }

    // SAFETY: caller promises AVX2.
    let (inl_lo, inl_hi) = unsafe {
        (
            broadcast_table_avx2(&CM_INLINE_STOP_SET.low),
            broadcast_table_avx2(&CM_INLINE_STOP_SET.high),
        )
    };
    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let (nl, cr, zero, mask_qamp, cmp_qamp, mask_ang, cmp_ang, nibble) = unsafe {
        (
            _mm256_set1_epi8(b'\n' as i8),
            _mm256_set1_epi8(b'\r' as i8),
            _mm256_setzero_si256(),
            _mm256_set1_epi8(!0x04u8 as i8),
            _mm256_set1_epi8(b'"' as i8),
            _mm256_set1_epi8(!0x02u8 as i8),
            _mm256_set1_epi8(b'<' as i8),
            _mm256_set1_epi8(0x0F),
        )
    };

    if !gfm {
        let full_blocks = blocks.min(bytes.len() / 64);
        for (b, slot) in out.iter_mut().take(full_blocks).enumerate() {
            let base = b * 64;
            // SAFETY: `base + 64 <= bytes.len()` and caller promises AVX2.
            *slot = unsafe {
                let v0 = load256(bytes, base);
                let v1 = load256(bytes, base + 32);
                classify_block_cm_avx2(
                    v0, v1, nl, cr, zero, mask_qamp, cmp_qamp, mask_ang, cmp_ang, nibble, inl_lo,
                    inl_hi,
                )
            };
        }
        if full_blocks < blocks {
            let base = full_blocks * 64;
            let rem = bytes.len() - base;
            let mut buf = [b'a'; 64];
            buf[..rem].copy_from_slice(&bytes[base..]);
            // SAFETY: `buf` is 64 bytes and caller promises AVX2.
            let mut blk = unsafe {
                let v0 = load256(&buf, 0);
                let v1 = load256(&buf, 32);
                classify_block_cm_avx2(
                    v0, v1, nl, cr, zero, mask_qamp, cmp_qamp, mask_ang, cmp_ang, nibble, inl_lo,
                    inl_hi,
                )
            };
            let valid = (1u64 << rem) - 1;
            blk.line_end &= valid;
            blk.inline_stop &= valid;
            blk.html_special &= valid;
            out[full_blocks] = blk;
        }
        return blocks;
    }

    let fast_blocks = blocks.min((bytes.len() - 1) / 64);
    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let (ch_at, ch_tilde, ch_w, ch_colon, ch_slash) = unsafe {
        (
            _mm256_set1_epi8(b'@' as i8),
            _mm256_set1_epi8(b'~' as i8),
            _mm256_set1_epi8(b'w' as i8),
            _mm256_set1_epi8(b':' as i8),
            _mm256_set1_epi8(b'/' as i8),
        )
    };

    for (b, slot) in out.iter_mut().take(fast_blocks).enumerate() {
        let base = b * 64;
        // SAFETY: `b < fast_blocks` guarantees `base + 65 <= bytes.len()`,
        // so loads at `base`, `base + 1`, `base + 32`, `base + 33` are
        // strictly in bounds; caller promises AVX2.
        *slot = unsafe {
            let v0 = load256(bytes, base);
            let v1 = load256(bytes, base + 32);
            let mut blk = classify_block_cm_avx2(
                v0, v1, nl, cr, zero, mask_qamp, cmp_qamp, mask_ang, cmp_ang, nibble, inl_lo,
                inl_hi,
            );
            let n0 = load256(bytes, base + 1);
            let n1 = load256(bytes, base + 33);
            blk.gfm_extra = gfm_extra_bits_256(v0, n0, ch_at, ch_tilde, ch_w, ch_colon, ch_slash)
                | (gfm_extra_bits_256(v1, n1, ch_at, ch_tilde, ch_w, ch_colon, ch_slash) << 32);
            blk
        };
    }

    if fast_blocks < blocks {
        let base = fast_blocks * 64;
        let rem = (bytes.len() - base).min(64);
        let mut buf = [b'a'; 65];
        buf[..rem].copy_from_slice(&bytes[base..base + rem]);
        if base + rem < bytes.len() {
            buf[rem] = bytes[base + rem];
        }
        // SAFETY: `buf` is 65 bytes so loads at 0, 1, 32, 33 are strictly
        // in bounds; caller promises AVX2.
        let mut blk = unsafe {
            let v0 = load256(&buf, 0);
            let v1 = load256(&buf, 32);
            let mut blk = classify_block_cm_avx2(
                v0, v1, nl, cr, zero, mask_qamp, cmp_qamp, mask_ang, cmp_ang, nibble, inl_lo,
                inl_hi,
            );
            let n0 = load256(&buf, 1);
            let n1 = load256(&buf, 33);
            blk.gfm_extra = gfm_extra_bits_256(v0, n0, ch_at, ch_tilde, ch_w, ch_colon, ch_slash)
                | (gfm_extra_bits_256(v1, n1, ch_at, ch_tilde, ch_w, ch_colon, ch_slash) << 32);
            blk
        };
        let valid = if rem == 64 {
            u64::MAX
        } else {
            (1u64 << rem) - 1
        };
        blk.line_end &= valid;
        blk.inline_stop &= valid;
        blk.html_special &= valid;
        blk.gfm_extra &= valid;
        out[fast_blocks] = blk;
    }

    blocks
}

// =========================================================================
// classify_line_and_stop: AVX2 (2 × 32B) -> SSSE3 (4 × 16B) -> SSE2 (4 × 16B)
// =========================================================================

type ClassifyLineAndStopFn = unsafe fn(&[u8], &mut [u64], &mut [u64]) -> usize;

static CLASSIFY_LINE_AND_STOP: OnceLock<ClassifyLineAndStopFn> = OnceLock::new();

#[inline]
pub(crate) fn classify_line_and_stop(
    bytes: &[u8],
    out_line: &mut [u64],
    out_stop: &mut [u64],
) -> usize {
    let func = *CLASSIFY_LINE_AND_STOP.get_or_init(|| {
        if std::is_x86_feature_detected!("avx2") {
            classify_line_and_stop_avx2
        } else if std::is_x86_feature_detected!("ssse3") {
            classify_line_and_stop_ssse3
        } else {
            classify_line_and_stop_sse2
        }
    });
    // SAFETY: `func` was selected via runtime CPU feature detection.
    unsafe { func(bytes, out_line, out_stop) }
}

unsafe fn classify_line_and_stop_sse2(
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

    // SAFETY: SSE2 is part of every x86-64 processor.
    let (nl, cr, zero) = unsafe {
        (
            _mm_set1_epi8(b'\n' as i8),
            _mm_set1_epi8(b'\r' as i8),
            _mm_setzero_si128(),
        )
    };

    for b in 0..full_blocks {
        let base = b * 64;
        let v0 = load128(bytes, base);
        let v1 = load128(bytes, base + 16);
        let v2 = load128(bytes, base + 32);
        let v3 = load128(bytes, base + 48);

        out_line[b] = line_end_bits_128(v0, nl, cr, zero)
            | (line_end_bits_128(v1, nl, cr, zero) << 16)
            | (line_end_bits_128(v2, nl, cr, zero) << 32)
            | (line_end_bits_128(v3, nl, cr, zero) << 48);
        out_stop[b] = line_stop_bits_sse2(v0)
            | (line_stop_bits_sse2(v1) << 16)
            | (line_stop_bits_sse2(v2) << 32)
            | (line_stop_bits_sse2(v3) << 48);
    }

    if full_blocks < blocks {
        let base = full_blocks * 64;
        let rem = bytes.len() - base;
        let mut buf = [b'a'; 64];
        buf[..rem].copy_from_slice(&bytes[base..]);
        let v0 = load128(&buf, 0);
        let v1 = load128(&buf, 16);
        let v2 = load128(&buf, 32);
        let v3 = load128(&buf, 48);
        let valid = (1u64 << rem) - 1;
        out_line[full_blocks] = (line_end_bits_128(v0, nl, cr, zero)
            | (line_end_bits_128(v1, nl, cr, zero) << 16)
            | (line_end_bits_128(v2, nl, cr, zero) << 32)
            | (line_end_bits_128(v3, nl, cr, zero) << 48))
            & valid;
        out_stop[full_blocks] = (line_stop_bits_sse2(v0)
            | (line_stop_bits_sse2(v1) << 16)
            | (line_stop_bits_sse2(v2) << 32)
            | (line_stop_bits_sse2(v3) << 48))
            & valid;
    }

    blocks
}

#[target_feature(enable = "ssse3")]
unsafe fn classify_line_and_stop_ssse3(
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

    let stop_lo = load128(&CM_LINE_STOP_SET.low, 0);
    let stop_hi = load128(&CM_LINE_STOP_SET.high, 0);
    #[allow(unused_unsafe)]
    // SAFETY: SSE2 is part of every x86-64 processor.
    let (nl, cr, zero, nibble) = unsafe {
        (
            _mm_set1_epi8(b'\n' as i8),
            _mm_set1_epi8(b'\r' as i8),
            _mm_setzero_si128(),
            _mm_set1_epi8(0x0F),
        )
    };

    for b in 0..full_blocks {
        let base = b * 64;
        let v0 = load128(bytes, base);
        let v1 = load128(bytes, base + 16);
        let v2 = load128(bytes, base + 32);
        let v3 = load128(bytes, base + 48);

        out_line[b] = line_end_bits_128(v0, nl, cr, zero)
            | (line_end_bits_128(v1, nl, cr, zero) << 16)
            | (line_end_bits_128(v2, nl, cr, zero) << 32)
            | (line_end_bits_128(v3, nl, cr, zero) << 48);
        // SAFETY: caller promises SSSE3.
        out_stop[b] = unsafe {
            set_bits_128(v0, stop_lo, stop_hi, nibble, zero)
                | (set_bits_128(v1, stop_lo, stop_hi, nibble, zero) << 16)
                | (set_bits_128(v2, stop_lo, stop_hi, nibble, zero) << 32)
                | (set_bits_128(v3, stop_lo, stop_hi, nibble, zero) << 48)
        };
    }

    if full_blocks < blocks {
        let base = full_blocks * 64;
        let rem = bytes.len() - base;
        let mut buf = [b'a'; 64];
        buf[..rem].copy_from_slice(&bytes[base..]);
        let v0 = load128(&buf, 0);
        let v1 = load128(&buf, 16);
        let v2 = load128(&buf, 32);
        let v3 = load128(&buf, 48);
        let valid = (1u64 << rem) - 1;
        out_line[full_blocks] = (line_end_bits_128(v0, nl, cr, zero)
            | (line_end_bits_128(v1, nl, cr, zero) << 16)
            | (line_end_bits_128(v2, nl, cr, zero) << 32)
            | (line_end_bits_128(v3, nl, cr, zero) << 48))
            & valid;
        // SAFETY: caller promises SSSE3.
        out_stop[full_blocks] = unsafe {
            set_bits_128(v0, stop_lo, stop_hi, nibble, zero)
                | (set_bits_128(v1, stop_lo, stop_hi, nibble, zero) << 16)
                | (set_bits_128(v2, stop_lo, stop_hi, nibble, zero) << 32)
                | (set_bits_128(v3, stop_lo, stop_hi, nibble, zero) << 48)
        } & valid;
    }

    blocks
}

#[target_feature(enable = "avx2")]
unsafe fn classify_line_and_stop_avx2(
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

    // SAFETY: caller promises AVX2.
    let (stop_lo, stop_hi) = unsafe {
        (
            broadcast_table_avx2(&CM_LINE_STOP_SET.low),
            broadcast_table_avx2(&CM_LINE_STOP_SET.high),
        )
    };
    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let (nl, cr, zero, nibble) = unsafe {
        (
            _mm256_set1_epi8(b'\n' as i8),
            _mm256_set1_epi8(b'\r' as i8),
            _mm256_setzero_si256(),
            _mm256_set1_epi8(0x0F),
        )
    };

    for b in 0..full_blocks {
        let base = b * 64;
        // SAFETY: `base + 64 <= bytes.len()` and caller promises AVX2.
        unsafe {
            let v0 = load256(bytes, base);
            let v1 = load256(bytes, base + 32);
            out_line[b] =
                line_end_bits_256(v0, nl, cr, zero) | (line_end_bits_256(v1, nl, cr, zero) << 32);
            out_stop[b] = set_bits_256(v0, stop_lo, stop_hi, nibble, zero)
                | (set_bits_256(v1, stop_lo, stop_hi, nibble, zero) << 32);
        }
    }

    if full_blocks < blocks {
        let base = full_blocks * 64;
        let rem = bytes.len() - base;
        let mut buf = [b'a'; 64];
        buf[..rem].copy_from_slice(&bytes[base..]);
        let valid = (1u64 << rem) - 1;
        // SAFETY: `buf` is 64 bytes and caller promises AVX2.
        unsafe {
            let v0 = load256(&buf, 0);
            let v1 = load256(&buf, 32);
            out_line[full_blocks] = (line_end_bits_256(v0, nl, cr, zero)
                | (line_end_bits_256(v1, nl, cr, zero) << 32))
                & valid;
            out_stop[full_blocks] = (set_bits_256(v0, stop_lo, stop_hi, nibble, zero)
                | (set_bits_256(v1, stop_lo, stop_hi, nibble, zero) << 32))
                & valid;
        }
    }

    blocks
}

// =========================================================================
// find_gfm_autolink_bigram: AVX2 (32B) -> SSE2 (16B)
// =========================================================================

static FIND_GFM_BIGRAM: OnceLock<unsafe fn(&[u8], usize) -> usize> = OnceLock::new();

#[inline]
pub(crate) fn find_gfm_autolink_bigram(bytes: &[u8], from: usize) -> usize {
    let func = *FIND_GFM_BIGRAM.get_or_init(|| {
        if std::is_x86_feature_detected!("avx2") {
            find_gfm_autolink_bigram_avx2
        } else {
            find_gfm_autolink_bigram_sse2
        }
    });
    // SAFETY: `func` was chosen via runtime CPU feature detection and
    // `bytes.len() >= 17` is checked by `crate::find_gfm_autolink_bigram`.
    unsafe { func(bytes, from) }
}

unsafe fn find_gfm_autolink_bigram_sse2(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    if from >= len || len - from < 2 {
        return len;
    }
    // SAFETY: SSE2 is part of every x86-64 processor.
    let (ch_w, ch_colon, ch_slash) = unsafe {
        (
            _mm_set1_epi8(b'w' as i8),
            _mm_set1_epi8(b':' as i8),
            _mm_set1_epi8(b'/' as i8),
        )
    };
    let mut at = from;
    while len - at >= 17 {
        let v = load128(bytes, at);
        let v_next = load128(bytes, at + 1);
        // SAFETY: SSE2 is part of every x86-64 processor.
        let hits = unsafe {
            let ww = _mm_and_si128(_mm_cmpeq_epi8(v, ch_w), _mm_cmpeq_epi8(v_next, ch_w));
            let cs = _mm_and_si128(
                _mm_cmpeq_epi8(v, ch_colon),
                _mm_cmpeq_epi8(v_next, ch_slash),
            );
            u64::from(_mm_movemask_epi8(_mm_or_si128(ww, cs)) as u16)
        };
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
        at += 16;
    }
    if at + 1 < len {
        let tail = len - 17;
        let v = load128(bytes, tail);
        let v_next = load128(bytes, tail + 1);
        // SAFETY: SSE2 is part of every x86-64 processor.
        let hits = unsafe {
            let ww = _mm_and_si128(_mm_cmpeq_epi8(v, ch_w), _mm_cmpeq_epi8(v_next, ch_w));
            let cs = _mm_and_si128(
                _mm_cmpeq_epi8(v, ch_colon),
                _mm_cmpeq_epi8(v_next, ch_slash),
            );
            u64::from(_mm_movemask_epi8(_mm_or_si128(ww, cs)) as u16)
        } >> (at - tail);
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
    }
    len
}

#[target_feature(enable = "avx2")]
unsafe fn find_gfm_autolink_bigram_avx2(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    if from >= len || len - from < 2 {
        return len;
    }
    if len < 33 {
        #[allow(unused_unsafe)]
        // SAFETY: caller promises AVX2 (VEX-encoded 128-bit ops).
        let (ch_w, ch_colon, ch_slash) = unsafe {
            (
                _mm_set1_epi8(b'w' as i8),
                _mm_set1_epi8(b':' as i8),
                _mm_set1_epi8(b'/' as i8),
            )
        };
        let mut at = from;
        while len - at >= 17 {
            // SAFETY: `at + 17 <= len` and caller promises AVX2.
            let v = unsafe { load128_avx2(bytes, at) };
            // SAFETY: `at + 17 <= len` and caller promises AVX2.
            let v_next = unsafe { load128_avx2(bytes, at + 1) };
            #[allow(unused_unsafe)]
            // SAFETY: caller promises AVX2.
            let hits = unsafe {
                let ww = _mm_and_si128(_mm_cmpeq_epi8(v, ch_w), _mm_cmpeq_epi8(v_next, ch_w));
                let cs = _mm_and_si128(
                    _mm_cmpeq_epi8(v, ch_colon),
                    _mm_cmpeq_epi8(v_next, ch_slash),
                );
                u64::from(_mm_movemask_epi8(_mm_or_si128(ww, cs)) as u16)
            };
            if hits != 0 {
                return at + hits.trailing_zeros() as usize;
            }
            at += 16;
        }
        if at + 1 < len {
            let tail = len - 17;
            // SAFETY: `len >= 17` so `tail + 17 == len`; caller promises AVX2.
            let v = unsafe { load128_avx2(bytes, tail) };
            // SAFETY: `tail + 17 == len`; caller promises AVX2.
            let v_next = unsafe { load128_avx2(bytes, tail + 1) };
            #[allow(unused_unsafe)]
            // SAFETY: caller promises AVX2.
            let hits = unsafe {
                let ww = _mm_and_si128(_mm_cmpeq_epi8(v, ch_w), _mm_cmpeq_epi8(v_next, ch_w));
                let cs = _mm_and_si128(
                    _mm_cmpeq_epi8(v, ch_colon),
                    _mm_cmpeq_epi8(v_next, ch_slash),
                );
                u64::from(_mm_movemask_epi8(_mm_or_si128(ww, cs)) as u16)
            } >> (at - tail);
            if hits != 0 {
                return at + hits.trailing_zeros() as usize;
            }
        }
        return len;
    }

    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let (ch_w, ch_colon, ch_slash) = unsafe {
        (
            _mm256_set1_epi8(b'w' as i8),
            _mm256_set1_epi8(b':' as i8),
            _mm256_set1_epi8(b'/' as i8),
        )
    };
    let mut at = from;
    while len - at >= 33 {
        // SAFETY: `at + 33 <= len` and caller promises AVX2.
        let hits = unsafe {
            let v = load256(bytes, at);
            let v_next = load256(bytes, at + 1);
            let ww = _mm256_and_si256(_mm256_cmpeq_epi8(v, ch_w), _mm256_cmpeq_epi8(v_next, ch_w));
            let cs = _mm256_and_si256(
                _mm256_cmpeq_epi8(v, ch_colon),
                _mm256_cmpeq_epi8(v_next, ch_slash),
            );
            u64::from(_mm256_movemask_epi8(_mm256_or_si256(ww, cs)) as u32)
        };
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
        at += 32;
    }
    if at + 1 < len {
        let tail = len - 33;
        // SAFETY: `len >= 33` so `tail + 33 == len`; caller promises AVX2.
        let hits = unsafe {
            let v = load256(bytes, tail);
            let v_next = load256(bytes, tail + 1);
            let ww = _mm256_and_si256(_mm256_cmpeq_epi8(v, ch_w), _mm256_cmpeq_epi8(v_next, ch_w));
            let cs = _mm256_and_si256(
                _mm256_cmpeq_epi8(v, ch_colon),
                _mm256_cmpeq_epi8(v_next, ch_slash),
            );
            u64::from(_mm256_movemask_epi8(_mm256_or_si256(ww, cs)) as u32)
        } >> (at - tail);
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
    }
    len
}

// =========================================================================
// find_table_pipe & find_table_cell_end: AVX2 (64B/32B) -> SSE2 (16B)
// =========================================================================

type FindTableCellEndFn = unsafe fn(&[u8], usize) -> (usize, bool);

static FIND_TABLE_PIPE: OnceLock<unsafe fn(&[u8], usize) -> usize> = OnceLock::new();
static FIND_TABLE_CELL_END: OnceLock<FindTableCellEndFn> = OnceLock::new();

#[inline]
pub(crate) fn find_table_pipe(bytes: &[u8], from: usize) -> usize {
    let func = *FIND_TABLE_PIPE.get_or_init(|| {
        if std::is_x86_feature_detected!("avx2") {
            find_table_pipe_avx2
        } else {
            find_table_pipe_sse2
        }
    });
    // SAFETY: `func` was chosen via runtime CPU feature detection.
    unsafe { func(bytes, from) }
}

#[inline]
pub(crate) fn find_table_cell_end(bytes: &[u8], from: usize) -> (usize, bool) {
    let func = *FIND_TABLE_CELL_END.get_or_init(|| {
        if std::is_x86_feature_detected!("avx2") {
            find_table_cell_end_avx2
        } else {
            find_table_cell_end_sse2
        }
    });
    // SAFETY: `func` was chosen via runtime CPU feature detection.
    unsafe { func(bytes, from) }
}

unsafe fn find_table_pipe_sse2(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    // SAFETY: SSE2 is part of every x86-64 processor.
    let (ch_pipe, ch_bs) = unsafe { (_mm_set1_epi8(b'|' as i8), _mm_set1_epi8(b'\\' as i8)) };
    let mut at = from;
    let mut carry = 0u64;

    while len - at >= 16 {
        let v = load128(bytes, at);
        // SAFETY: SSE2 is part of every x86-64 processor.
        let (pipe, bs) = unsafe {
            (
                u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v, ch_pipe)) as u16),
                u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v, ch_bs)) as u16),
            )
        };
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

#[target_feature(enable = "avx2")]
unsafe fn find_table_pipe_avx2(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let (ch_pipe, ch_bs) = unsafe { (_mm256_set1_epi8(b'|' as i8), _mm256_set1_epi8(b'\\' as i8)) };
    let mut at = from;
    let mut carry = 0u64;

    while len - at >= 64 {
        // SAFETY: `at + 64 <= len` and caller promises AVX2.
        let (pipe, bs) = unsafe {
            let v0 = load256(bytes, at);
            let v1 = load256(bytes, at + 32);
            let p0 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v0, ch_pipe)) as u32);
            let p1 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v1, ch_pipe)) as u32);
            let b0 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v0, ch_bs)) as u32);
            let b1 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v1, ch_bs)) as u32);
            (p0 | (p1 << 32), b0 | (b1 << 32))
        };
        let prev_bs = (bs << 1) | carry;
        let unescaped = pipe & !prev_bs;
        if unescaped != 0 {
            return at + unescaped.trailing_zeros() as usize;
        }
        carry = bs >> 63;
        at += 64;
    }

    while len - at >= 32 {
        // SAFETY: `at + 32 <= len` and caller promises AVX2.
        let (pipe, bs) = unsafe {
            let v = load256(bytes, at);
            (
                u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v, ch_pipe)) as u32),
                u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v, ch_bs)) as u32),
            )
        };
        let prev_bs = (bs << 1) | carry;
        let unescaped = pipe & !prev_bs;
        if unescaped != 0 {
            return at + unescaped.trailing_zeros() as usize;
        }
        carry = (bs >> 31) & 1;
        at += 32;
    }

    if len - at >= 16 {
        #[allow(unused_unsafe)]
        // SAFETY: `at + 16 <= len` and caller promises AVX2 (VEX-encoded 128-bit ops).
        let (pipe, bs) = unsafe {
            let v = load128_avx2(bytes, at);
            let p128 = _mm_set1_epi8(b'|' as i8);
            let b128 = _mm_set1_epi8(b'\\' as i8);
            (
                u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v, p128)) as u16),
                u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v, b128)) as u16),
            )
        };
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

unsafe fn find_table_cell_end_sse2(bytes: &[u8], from: usize) -> (usize, bool) {
    let len = bytes.len();
    // SAFETY: SSE2 is part of every x86-64 processor.
    let (ch_pipe, ch_bs, ch_nl) = unsafe {
        (
            _mm_set1_epi8(b'|' as i8),
            _mm_set1_epi8(b'\\' as i8),
            _mm_set1_epi8(b'\n' as i8),
        )
    };
    let mut at = from;
    let mut carry = 0u64;
    let mut saw_escaped = false;

    while len - at >= 16 {
        let v = load128(bytes, at);
        // SAFETY: SSE2 is part of every x86-64 processor.
        let (pipe, bs, nl) = unsafe {
            (
                u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v, ch_pipe)) as u16),
                u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v, ch_bs)) as u16),
                u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v, ch_nl)) as u16),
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
        carry = (bs >> 15) & 1;
        at += 16;
    }

    find_table_cell_end_scalar(bytes, at, carry != 0, saw_escaped)
}

#[target_feature(enable = "avx2")]
unsafe fn find_table_cell_end_avx2(bytes: &[u8], from: usize) -> (usize, bool) {
    let len = bytes.len();
    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let (ch_pipe, ch_bs, ch_nl) = unsafe {
        (
            _mm256_set1_epi8(b'|' as i8),
            _mm256_set1_epi8(b'\\' as i8),
            _mm256_set1_epi8(b'\n' as i8),
        )
    };
    let mut at = from;
    let mut carry = 0u64;
    let mut saw_escaped = false;

    while len - at >= 64 {
        // SAFETY: `at + 64 <= len` and caller promises AVX2.
        let (pipe, bs, nl) = unsafe {
            let v0 = load256(bytes, at);
            let v1 = load256(bytes, at + 32);
            let p0 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v0, ch_pipe)) as u32);
            let p1 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v1, ch_pipe)) as u32);
            let b0 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v0, ch_bs)) as u32);
            let b1 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v1, ch_bs)) as u32);
            let n0 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v0, ch_nl)) as u32);
            let n1 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v1, ch_nl)) as u32);
            (p0 | (p1 << 32), b0 | (b1 << 32), n0 | (n1 << 32))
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

    while len - at >= 32 {
        // SAFETY: `at + 32 <= len` and caller promises AVX2.
        let (pipe, bs, nl) = unsafe {
            let v = load256(bytes, at);
            (
                u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v, ch_pipe)) as u32),
                u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v, ch_bs)) as u32),
                u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v, ch_nl)) as u32),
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
        carry = (bs >> 31) & 1;
        at += 32;
    }

    if len - at >= 16 {
        #[allow(unused_unsafe)]
        // SAFETY: `at + 16 <= len` and caller promises AVX2 (VEX-encoded 128-bit ops).
        let (pipe, bs, nl) = unsafe {
            let v = load128_avx2(bytes, at);
            let p128 = _mm_set1_epi8(b'|' as i8);
            let b128 = _mm_set1_epi8(b'\\' as i8);
            let n128 = _mm_set1_epi8(b'\n' as i8);
            (
                u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v, p128)) as u16),
                u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v, b128)) as u16),
                u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v, n128)) as u16),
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
        carry = (bs >> 15) & 1;
        at += 16;
    }

    find_table_cell_end_scalar(bytes, at, carry != 0, saw_escaped)
}

// =========================================================================
// html_special_masks: AVX2 (2 × 32B) -> SSE2 (4 × 16B)
// =========================================================================

type HtmlSpecialMasksFn = unsafe fn(&[u8], &mut [u64]) -> usize;

static HTML_SPECIAL_MASKS: OnceLock<HtmlSpecialMasksFn> = OnceLock::new();

#[inline]
pub(crate) fn html_special_masks(bytes: &[u8], out: &mut [u64]) -> usize {
    let func = *HTML_SPECIAL_MASKS.get_or_init(|| {
        if std::is_x86_feature_detected!("avx2") {
            html_special_masks_avx2
        } else {
            html_special_masks_sse2
        }
    });
    // SAFETY: `func` was selected via runtime CPU feature detection.
    unsafe { func(bytes, out) }
}

unsafe fn html_special_masks_sse2(bytes: &[u8], out: &mut [u64]) -> usize {
    let blocks = bytes.len().div_ceil(64).min(out.len());
    let full_blocks = blocks.min(bytes.len() / 64);

    // SAFETY: SSE2 is part of every x86-64 processor.
    let (mask_qamp, cmp_qamp, mask_ang, cmp_ang) = unsafe {
        (
            _mm_set1_epi8(!0x04u8 as i8),
            _mm_set1_epi8(b'"' as i8),
            _mm_set1_epi8(!0x02u8 as i8),
            _mm_set1_epi8(b'<' as i8),
        )
    };

    for (b, slot) in out.iter_mut().take(full_blocks).enumerate() {
        let base = b * 64;
        let v0 = load128(bytes, base);
        let v1 = load128(bytes, base + 16);
        let v2 = load128(bytes, base + 32);
        let v3 = load128(bytes, base + 48);
        *slot = html_special_bits_128(v0, mask_qamp, cmp_qamp, mask_ang, cmp_ang)
            | (html_special_bits_128(v1, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 16)
            | (html_special_bits_128(v2, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 32)
            | (html_special_bits_128(v3, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 48);
    }

    if full_blocks < blocks {
        let base = full_blocks * 64;
        let rem = bytes.len() - base;
        let mut buf = [b'a'; 64];
        buf[..rem].copy_from_slice(&bytes[base..]);
        let v0 = load128(&buf, 0);
        let v1 = load128(&buf, 16);
        let v2 = load128(&buf, 32);
        let v3 = load128(&buf, 48);
        let valid = (1u64 << rem) - 1;
        out[full_blocks] = (html_special_bits_128(v0, mask_qamp, cmp_qamp, mask_ang, cmp_ang)
            | (html_special_bits_128(v1, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 16)
            | (html_special_bits_128(v2, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 32)
            | (html_special_bits_128(v3, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 48))
            & valid;
    }

    blocks
}

#[target_feature(enable = "avx2")]
unsafe fn html_special_masks_avx2(bytes: &[u8], out: &mut [u64]) -> usize {
    let blocks = bytes.len().div_ceil(64).min(out.len());
    let full_blocks = blocks.min(bytes.len() / 64);

    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let (mask_qamp, cmp_qamp, mask_ang, cmp_ang) = unsafe {
        (
            _mm256_set1_epi8(!0x04u8 as i8),
            _mm256_set1_epi8(b'"' as i8),
            _mm256_set1_epi8(!0x02u8 as i8),
            _mm256_set1_epi8(b'<' as i8),
        )
    };

    for (b, slot) in out.iter_mut().take(full_blocks).enumerate() {
        let base = b * 64;
        // SAFETY: `base + 64 <= bytes.len()` and caller promises AVX2.
        *slot = unsafe {
            let v0 = load256(bytes, base);
            let v1 = load256(bytes, base + 32);
            html_special_bits_256(v0, mask_qamp, cmp_qamp, mask_ang, cmp_ang)
                | (html_special_bits_256(v1, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 32)
        };
    }

    if full_blocks < blocks {
        let base = full_blocks * 64;
        let rem = bytes.len() - base;
        let mut buf = [b'a'; 64];
        buf[..rem].copy_from_slice(&bytes[base..]);
        let valid = (1u64 << rem) - 1;
        // SAFETY: `buf` is 64 bytes and caller promises AVX2.
        out[full_blocks] = unsafe {
            let v0 = load256(&buf, 0);
            let v1 = load256(&buf, 32);
            (html_special_bits_256(v0, mask_qamp, cmp_qamp, mask_ang, cmp_ang)
                | (html_special_bits_256(v1, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 32))
                & valid
        };
    }

    blocks
}

// =========================================================================
// table_pipe_masks: AVX2 (2 × 32B) -> SSE2 (4 × 16B)
// =========================================================================

type TablePipeMasksFn = unsafe fn(&[u8], &mut [u64], &mut bool) -> usize;

static TABLE_PIPE_MASKS: OnceLock<TablePipeMasksFn> = OnceLock::new();

#[inline]
pub(crate) fn table_pipe_masks(
    bytes: &[u8],
    out_unescaped_pipe: &mut [u64],
    out_has_escaped: &mut bool,
) -> usize {
    let func = *TABLE_PIPE_MASKS.get_or_init(|| {
        if std::is_x86_feature_detected!("avx2") {
            table_pipe_masks_avx2
        } else {
            table_pipe_masks_sse2
        }
    });
    // SAFETY: `func` was selected via runtime CPU feature detection.
    unsafe { func(bytes, out_unescaped_pipe, out_has_escaped) }
}

unsafe fn table_pipe_masks_sse2(
    bytes: &[u8],
    out_unescaped_pipe: &mut [u64],
    out_has_escaped: &mut bool,
) -> usize {
    let blocks = bytes.len().div_ceil(64).min(out_unescaped_pipe.len());
    let full_blocks = blocks.min(bytes.len() / 64);

    // SAFETY: SSE2 is part of every x86-64 processor.
    let (ch_pipe, ch_bs) = unsafe { (_mm_set1_epi8(b'|' as i8), _mm_set1_epi8(b'\\' as i8)) };

    let mut carry = 0u64;
    let mut any_escaped = 0u64;

    for (b, slot) in out_unescaped_pipe.iter_mut().take(full_blocks).enumerate() {
        let base = b * 64;
        let v0 = load128(bytes, base);
        let v1 = load128(bytes, base + 16);
        let v2 = load128(bytes, base + 32);
        let v3 = load128(bytes, base + 48);

        // SAFETY: SSE2 is part of every x86-64 processor.
        let (pipe, bs) = unsafe {
            let p0 = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v0, ch_pipe)) as u16);
            let p1 = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v1, ch_pipe)) as u16);
            let p2 = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v2, ch_pipe)) as u16);
            let p3 = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v3, ch_pipe)) as u16);
            let b0 = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v0, ch_bs)) as u16);
            let b1 = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v1, ch_bs)) as u16);
            let b2 = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v2, ch_bs)) as u16);
            let b3 = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v3, ch_bs)) as u16);
            (
                p0 | (p1 << 16) | (p2 << 32) | (p3 << 48),
                b0 | (b1 << 16) | (b2 << 32) | (b3 << 48),
            )
        };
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
        let v0 = load128(&buf, 0);
        let v1 = load128(&buf, 16);
        let v2 = load128(&buf, 32);
        let v3 = load128(&buf, 48);

        // SAFETY: SSE2 is part of every x86-64 processor.
        let (pipe, bs) = unsafe {
            let p0 = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v0, ch_pipe)) as u16);
            let p1 = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v1, ch_pipe)) as u16);
            let p2 = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v2, ch_pipe)) as u16);
            let p3 = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v3, ch_pipe)) as u16);
            let b0 = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v0, ch_bs)) as u16);
            let b1 = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v1, ch_bs)) as u16);
            let b2 = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v2, ch_bs)) as u16);
            let b3 = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v3, ch_bs)) as u16);
            (
                p0 | (p1 << 16) | (p2 << 32) | (p3 << 48),
                b0 | (b1 << 16) | (b2 << 32) | (b3 << 48),
            )
        };
        let valid = (1u64 << rem) - 1;
        let pipe = pipe & valid;
        let bs = bs & valid;
        let prev_bs = (bs << 1) | carry;
        let escaped = prev_bs & pipe;
        out_unescaped_pipe[full_blocks] = (pipe & !escaped) & valid;
        any_escaped |= escaped;
    }

    *out_has_escaped = any_escaped != 0;
    blocks
}

#[target_feature(enable = "avx2")]
unsafe fn table_pipe_masks_avx2(
    bytes: &[u8],
    out_unescaped_pipe: &mut [u64],
    out_has_escaped: &mut bool,
) -> usize {
    let blocks = bytes.len().div_ceil(64).min(out_unescaped_pipe.len());
    let full_blocks = blocks.min(bytes.len() / 64);

    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let (ch_pipe, ch_bs) = unsafe { (_mm256_set1_epi8(b'|' as i8), _mm256_set1_epi8(b'\\' as i8)) };

    let mut carry = 0u64;
    let mut any_escaped = 0u64;

    for (b, slot) in out_unescaped_pipe.iter_mut().take(full_blocks).enumerate() {
        let base = b * 64;
        // SAFETY: `base + 64 <= bytes.len()` and caller promises AVX2.
        let (pipe, bs) = unsafe {
            let v0 = load256(bytes, base);
            let v1 = load256(bytes, base + 32);
            let p0 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v0, ch_pipe)) as u32);
            let p1 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v1, ch_pipe)) as u32);
            let b0 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v0, ch_bs)) as u32);
            let b1 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v1, ch_bs)) as u32);
            (p0 | (p1 << 32), b0 | (b1 << 32))
        };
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
        // SAFETY: `buf` is 64 bytes and caller promises AVX2.
        let (pipe, bs) = unsafe {
            let v0 = load256(&buf, 0);
            let v1 = load256(&buf, 32);
            let p0 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v0, ch_pipe)) as u32);
            let p1 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v1, ch_pipe)) as u32);
            let b0 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v0, ch_bs)) as u32);
            let b1 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v1, ch_bs)) as u32);
            (p0 | (p1 << 32), b0 | (b1 << 32))
        };
        let valid = (1u64 << rem) - 1;
        let pipe = pipe & valid;
        let bs = bs & valid;
        let prev_bs = (bs << 1) | carry;
        let escaped = prev_bs & pipe;
        out_unescaped_pipe[full_blocks] = (pipe & !escaped) & valid;
        any_escaped |= escaped;
    }

    *out_has_escaped = any_escaped != 0;
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;

    /// Exercises every compiled x86-64 ISA tier (SSE2 always, plus
    /// SSSE3 and AVX2 when supported by the current CPU) directly so
    /// fallback paths are verified even on an AVX2 host.
    #[test]
    fn all_supported_isa_tiers_agree() {
        let mut bytes = vec![b'a'; 145];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = match i {
                0 => b'|',
                15 => b'w',
                16 => b'w',
                31 => b':',
                32 => b'/',
                47 => b'\\',
                48 => b'|',
                62 => b'\\',
                63 => b'\\',
                64 => b'|',
                79 => b'&',
                95 => b'\n',
                111 => b'@',
                127 => b'~',
                128 => b'*',
                143 => b'<',
                144 => b'\0',
                _ => (i as u8).wrapping_mul(37),
            };
        }

        let mut marks = [false; 256];
        for &b in b"\n\r!&*<[\\]_`@~" {
            marks[usize::from(b)] = true;
        }
        let set = crate::ByteSet::new(&marks);
        let needed = bytes.len().div_ceil(64);

        let mut sse2_cm = vec![Stage1Block::default(); needed];
        let mut sse2_gfm = vec![Stage1Block::default(); needed];
        let mut sse2_l = vec![0u64; needed];
        let mut sse2_s = vec![0u64; needed];
        let mut sse2_html = vec![0u64; needed];
        let mut sse2_pipe = vec![0u64; needed];
        let mut sse2_esc = false;

        // SAFETY: SSE2 is guaranteed on x86-64.
        unsafe {
            assert_eq!(classify_tile_64_sse2(&bytes, &mut sse2_cm, false), needed);
            assert_eq!(classify_tile_64_sse2(&bytes, &mut sse2_gfm, true), needed);
            assert_eq!(
                classify_line_and_stop_sse2(&bytes, &mut sse2_l, &mut sse2_s),
                needed
            );
            assert_eq!(html_special_masks_sse2(&bytes, &mut sse2_html), needed);
            assert_eq!(
                table_pipe_masks_sse2(&bytes, &mut sse2_pipe, &mut sse2_esc),
                needed
            );
            for from in [0, 1, 15, 16, 31, 32, 47, 48, 63, 64, 95, 127, 128, 144] {
                assert_eq!(
                    find_line_end_sse2(&bytes, from),
                    crate::find_line_end(&bytes, from)
                );
                assert_eq!(
                    find_html_special_sse2(&bytes, from),
                    crate::find_html_special(&bytes, from)
                );
                assert_eq!(
                    find_in_set_scalar(&set.low, &set.high, &marks, &bytes, from),
                    set.find(&bytes, from)
                );
                assert_eq!(
                    find_gfm_autolink_bigram_sse2(&bytes, from),
                    crate::find_gfm_autolink_bigram(&bytes, from)
                );
                assert_eq!(
                    find_table_pipe_sse2(&bytes, from),
                    crate::find_table_pipe(&bytes, from)
                );
                assert_eq!(
                    find_table_cell_end_sse2(&bytes, from),
                    crate::find_table_cell_end(&bytes, from)
                );
            }
        }

        // Cross-check SSE2 tile output against public dispatch.
        let mut pub_cm = vec![Stage1Block::default(); needed];
        let mut pub_gfm = vec![Stage1Block::default(); needed];
        let mut pub_l = vec![0u64; needed];
        let mut pub_s = vec![0u64; needed];
        let mut pub_html = vec![0u64; needed];
        let mut pub_pipe = vec![0u64; needed];
        let mut pub_esc = false;
        crate::classify_tile_64(&bytes, &mut pub_cm, false);
        crate::classify_tile_64(&bytes, &mut pub_gfm, true);
        crate::classify_line_and_stop(&bytes, &mut pub_l, &mut pub_s);
        assert_eq!(crate::html_special_masks(&bytes, &mut pub_html), needed);
        assert_eq!(
            crate::table_pipe_masks(&bytes, &mut pub_pipe, &mut pub_esc),
            needed
        );
        assert_eq!(sse2_cm, pub_cm);
        assert_eq!(sse2_gfm, pub_gfm);
        assert_eq!(sse2_l, pub_l);
        assert_eq!(sse2_s, pub_s);
        assert_eq!(sse2_html, pub_html);
        assert_eq!(sse2_pipe, pub_pipe);
        assert_eq!(sse2_esc, pub_esc);

        if std::is_x86_feature_detected!("ssse3") {
            let mut ssse3_cm = vec![Stage1Block::default(); needed];
            let mut ssse3_gfm = vec![Stage1Block::default(); needed];
            let mut ssse3_l = vec![0u64; needed];
            let mut ssse3_s = vec![0u64; needed];
            // SAFETY: SSSE3 was just detected at runtime.
            unsafe {
                assert_eq!(classify_tile_64_ssse3(&bytes, &mut ssse3_cm, false), needed);
                assert_eq!(classify_tile_64_ssse3(&bytes, &mut ssse3_gfm, true), needed);
                assert_eq!(
                    classify_line_and_stop_ssse3(&bytes, &mut ssse3_l, &mut ssse3_s),
                    needed
                );
                for from in [0, 1, 15, 16, 31, 32, 63, 64, 127, 128, 144] {
                    assert_eq!(
                        find_in_set_ssse3(&set.low, &set.high, &marks, &bytes, from),
                        set.find(&bytes, from)
                    );
                }
            }
            assert_eq!(ssse3_cm, pub_cm);
            assert_eq!(ssse3_gfm, pub_gfm);
            assert_eq!(ssse3_l, pub_l);
            assert_eq!(ssse3_s, pub_s);
        }

        if std::is_x86_feature_detected!("avx2") {
            let mut avx2_cm = vec![Stage1Block::default(); needed];
            let mut avx2_gfm = vec![Stage1Block::default(); needed];
            let mut avx2_l = vec![0u64; needed];
            let mut avx2_s = vec![0u64; needed];
            let mut avx2_html = vec![0u64; needed];
            let mut avx2_pipe = vec![0u64; needed];
            let mut avx2_esc = false;
            // SAFETY: AVX2 was just detected at runtime.
            unsafe {
                assert_eq!(classify_tile_64_avx2(&bytes, &mut avx2_cm, false), needed);
                assert_eq!(classify_tile_64_avx2(&bytes, &mut avx2_gfm, true), needed);
                assert_eq!(
                    classify_line_and_stop_avx2(&bytes, &mut avx2_l, &mut avx2_s),
                    needed
                );
                assert_eq!(html_special_masks_avx2(&bytes, &mut avx2_html), needed);
                assert_eq!(
                    table_pipe_masks_avx2(&bytes, &mut avx2_pipe, &mut avx2_esc),
                    needed
                );
                for from in [0, 1, 15, 16, 31, 32, 47, 48, 63, 64, 95, 127, 128, 144] {
                    assert_eq!(
                        find_line_end_avx2(&bytes, from),
                        crate::find_line_end(&bytes, from)
                    );
                    assert_eq!(
                        find_html_special_avx2(&bytes, from),
                        crate::find_html_special(&bytes, from)
                    );
                    assert_eq!(
                        find_in_set_avx2(&set.low, &set.high, &marks, &bytes, from),
                        set.find(&bytes, from)
                    );
                    assert_eq!(
                        find_gfm_autolink_bigram_avx2(&bytes, from),
                        crate::find_gfm_autolink_bigram(&bytes, from)
                    );
                    assert_eq!(
                        find_table_pipe_avx2(&bytes, from),
                        crate::find_table_pipe(&bytes, from)
                    );
                    assert_eq!(
                        find_table_cell_end_avx2(&bytes, from),
                        crate::find_table_cell_end(&bytes, from)
                    );
                }
            }
            assert_eq!(avx2_cm, pub_cm);
            assert_eq!(avx2_gfm, pub_gfm);
            assert_eq!(avx2_l, pub_l);
            assert_eq!(avx2_s, pub_s);
            assert_eq!(avx2_html, pub_html);
            assert_eq!(avx2_pipe, pub_pipe);
            assert_eq!(avx2_esc, pub_esc);
        }
    }
}
