//! x86-64 vector scans and Stage-1 classifiers on little-endian x86-64
//! (guarded by `target_feature = "sse2"` and `target_endian = "little"`
//! in `lib.rs`).
//!
//! Runtime ISA selection uses private per-function `OnceLock<unsafe fn(...)>`
//! slots resolved once via `std::is_x86_feature_detected!`:
//! - **AVX2** (`32 B` / `64 B` stride, unified 8-bit `vpshufb` LUT,
//!   carry-safe `vperm2i128` + `vpalignr` lookahead, VEX-encoded 128-bit
//!   tails; no AVX-512),
//! - **SSSE3** (`16 B` stride with unified 8-bit `pshufb` LUT and
//!   `palignr` lookahead),
//! - **SSE2** (`16 B` fixed-class comparisons and movemasks, scalar
//!   fallback for arbitrary `ByteSet`).
//!
//! All inner loops use bounds-free pointer arithmetic and zero-`memcpy`
//! overlapping tails.

use core::arch::x86_64::{
    __m128i, __m256i, _mm_alignr_epi8, _mm_and_si128, _mm_cmpeq_epi8, _mm_loadu_si128,
    _mm_movemask_epi8, _mm_or_si128, _mm_set1_epi8, _mm_setzero_si128, _mm_shuffle_epi8,
    _mm_slli_si128, _mm_srli_epi16, _mm_srli_si128, _mm256_alignr_epi8, _mm256_and_si256,
    _mm256_cmpeq_epi8, _mm256_loadu_si256, _mm256_movemask_epi8, _mm256_or_si256,
    _mm256_permute2x128_si256, _mm256_set_m128i, _mm256_set1_epi8, _mm256_setzero_si256,
    _mm256_shuffle_epi8, _mm256_slli_epi16, _mm256_srli_epi16,
};
#[cfg(feature = "alloc")]
use core::arch::x86_64::{_mm_storeu_si128, _mm256_storeu_si256};
use std::sync::OnceLock;

use crate::{
    CM_LINE_STOP_SET, UNIFIED_HI, UNIFIED_LO, UNIFIED_MASK_HTML, UNIFIED_MASK_STOP,
    find_table_cell_end_scalar, find_table_pipe_scalar, scalar, swar,
};

// =========================================================================
// Low-level pointer load & shift helpers
// =========================================================================

/// # Safety
///
/// `ptr` must point to at least 16 readable bytes.
#[inline(always)]
unsafe fn load128_ptr(ptr: *const u8) -> __m128i {
    // SAFETY: caller guarantees 16 readable bytes; SSE2 is baseline on x86-64.
    unsafe { _mm_loadu_si128(ptr.cast()) }
}

/// # Safety
///
/// `ptr` must point to at least 16 readable bytes and the CPU must support AVX2.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn load128_ptr_avx2(ptr: *const u8) -> __m128i {
    // SAFETY: caller guarantees 16 readable bytes and AVX2.
    unsafe { _mm_loadu_si128(ptr.cast()) }
}

/// # Safety
///
/// `ptr` must point to at least 32 readable bytes and the CPU must support AVX2.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn load256_ptr(ptr: *const u8) -> __m256i {
    // SAFETY: caller guarantees 32 readable bytes and AVX2.
    unsafe { _mm256_loadu_si256(ptr.cast()) }
}

/// Duplicates a 16-byte nibble table into both 128-bit lanes of a 256-bit vector.
///
/// # Safety
///
/// The processor must support AVX2.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn broadcast_table_avx2(table: &[u8; 16]) -> __m256i {
    #[allow(unused_unsafe)]
    // SAFETY: `table` is 16 readable bytes and caller promises AVX2.
    unsafe {
        let half = _mm_loadu_si128(table.as_ptr().cast());
        _mm256_set_m128i(half, half)
    }
}

/// Shifts 16-byte `v` left by 1 byte, pulling byte 0 of `next` into lane 15 (SSE2).
#[inline(always)]
fn shift_left_1_sse2(v: __m128i, next: __m128i) -> __m128i {
    // SAFETY: SSE2 is baseline on x86-64.
    unsafe { _mm_or_si128(_mm_srli_si128::<1>(v), _mm_slli_si128::<15>(next)) }
}

/// Shifts 16-byte `v` left by 1 byte, pulling byte 0 of `next` into lane 15 (SSSE3).
///
/// # Safety
///
/// The processor must support SSSE3.
#[inline]
#[target_feature(enable = "ssse3")]
unsafe fn shift_left_1_ssse3(v: __m128i, next: __m128i) -> __m128i {
    #[allow(unused_unsafe)]
    // SAFETY: caller promises SSSE3.
    unsafe {
        _mm_alignr_epi8::<1>(next, v)
    }
}

/// Shifts 32-byte `v` left by 1 byte, pulling byte 0 of `next` into lane 31 (AVX2).
///
/// # Safety
///
/// The processor must support AVX2.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn shift_left_1_avx2(v: __m256i, next: __m256i) -> __m256i {
    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    unsafe {
        let cross = _mm256_permute2x128_si256::<0x21>(v, next);
        _mm256_alignr_epi8::<1>(cross, v)
    }
}

// =========================================================================
// Classification primitives
// =========================================================================

#[inline(always)]
fn line_end_bits_128(v: __m128i, nl: __m128i, cr: __m128i, zero: __m128i) -> u64 {
    // SAFETY: SSE2 is baseline on x86-64.
    let lanes = unsafe {
        let m = _mm_or_si128(
            _mm_or_si128(_mm_cmpeq_epi8(v, nl), _mm_cmpeq_epi8(v, cr)),
            _mm_cmpeq_epi8(v, zero),
        );
        _mm_movemask_epi8(m)
    };
    u64::from(lanes as u16)
}

#[inline]
#[target_feature(enable = "avx2")]
unsafe fn line_end_bits_128_avx2(v: __m128i, nl: __m128i, cr: __m128i, zero: __m128i) -> u64 {
    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2 (VEX-encoded 128-bit ops).
    let lanes = unsafe {
        let m = _mm_or_si128(
            _mm_or_si128(_mm_cmpeq_epi8(v, nl), _mm_cmpeq_epi8(v, cr)),
            _mm_cmpeq_epi8(v, zero),
        );
        _mm_movemask_epi8(m)
    };
    u64::from(lanes as u16)
}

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

#[inline(always)]
fn html_special_bits_128(
    v: __m128i,
    mask_qamp: __m128i,
    cmp_qamp: __m128i,
    mask_ang: __m128i,
    cmp_ang: __m128i,
) -> u64 {
    // SAFETY: SSE2 is baseline on x86-64.
    let lanes = unsafe {
        let quote_or_amp = _mm_cmpeq_epi8(_mm_and_si128(v, mask_qamp), cmp_qamp);
        let angle = _mm_cmpeq_epi8(_mm_and_si128(v, mask_ang), cmp_ang);
        _mm_movemask_epi8(_mm_or_si128(quote_or_amp, angle))
    };
    u64::from(lanes as u16)
}

#[inline]
#[target_feature(enable = "avx2")]
unsafe fn html_special_bits_128_avx2(
    v: __m128i,
    mask_qamp: __m128i,
    cmp_qamp: __m128i,
    mask_ang: __m128i,
    cmp_ang: __m128i,
) -> u64 {
    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let lanes = unsafe {
        let quote_or_amp = _mm_cmpeq_epi8(_mm_and_si128(v, mask_qamp), cmp_qamp);
        let angle = _mm_cmpeq_epi8(_mm_and_si128(v, mask_ang), cmp_ang);
        _mm_movemask_epi8(_mm_or_si128(quote_or_amp, angle))
    };
    u64::from(lanes as u16)
}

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
    // SAFETY: caller promises SSSE3.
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

#[inline]
#[target_feature(enable = "avx2")]
unsafe fn set_bits_128_avx2(
    v: __m128i,
    low: __m128i,
    high: __m128i,
    nibble: __m128i,
    zero: __m128i,
) -> u64 {
    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2 (which includes SSSE3, VEX-encoded).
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

/// Unified 8-bit `pshufb` LUT returning `(line_end, inline_stop, html_special)`
/// over 16 bytes (SSSE3).
#[inline]
#[target_feature(enable = "ssse3")]
#[allow(clippy::too_many_arguments)]
unsafe fn unified_3_masks_128(
    v: __m128i,
    u_lo: __m128i,
    u_hi: __m128i,
    nibble: __m128i,
    zero: __m128i,
    mask_stop: __m128i,
    mask_html: __m128i,
) -> (u64, u64, u64) {
    #[allow(unused_unsafe)]
    // SAFETY: caller promises SSSE3.
    unsafe {
        let lo = _mm_and_si128(v, nibble);
        let hi = _mm_and_si128(_mm_srli_epi16::<4>(v), nibble);
        let cls = _mm_and_si128(_mm_shuffle_epi8(u_lo, lo), _mm_shuffle_epi8(u_hi, hi));
        let l = u64::from(_mm_movemask_epi8(cls) as u16);
        let s = u64::from(
            !(_mm_movemask_epi8(_mm_cmpeq_epi8(_mm_and_si128(cls, mask_stop), zero)) as u16),
        );
        let h = u64::from(
            !(_mm_movemask_epi8(_mm_cmpeq_epi8(_mm_and_si128(cls, mask_html), zero)) as u16),
        );
        (l, s, h)
    }
}

/// Unified 8-bit `vpshufb` LUT returning `(line_end, inline_stop, html_special)`
/// over 16 bytes (VEX-encoded inside AVX2).
#[inline]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn unified_3_masks_128_avx2(
    v: __m128i,
    u_lo: __m128i,
    u_hi: __m128i,
    nibble: __m128i,
    zero: __m128i,
    mask_stop: __m128i,
    mask_html: __m128i,
) -> (u64, u64, u64) {
    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    unsafe {
        let lo = _mm_and_si128(v, nibble);
        let hi = _mm_and_si128(_mm_srli_epi16::<4>(v), nibble);
        let cls = _mm_and_si128(_mm_shuffle_epi8(u_lo, lo), _mm_shuffle_epi8(u_hi, hi));
        let l = u64::from(_mm_movemask_epi8(cls) as u16);
        let s = u64::from(
            !(_mm_movemask_epi8(_mm_cmpeq_epi8(_mm_and_si128(cls, mask_stop), zero)) as u16),
        );
        let h = u64::from(
            !(_mm_movemask_epi8(_mm_cmpeq_epi8(_mm_and_si128(cls, mask_html), zero)) as u16),
        );
        (l, s, h)
    }
}

/// Unified 8-bit `vpshufb` LUT returning `(line_end, inline_stop, html_special)`
/// over 32 bytes (AVX2). Extracts `line_end` from bit 7 directly and
/// `html_special` from bits 6 and 5 via `vpsllw $1 | vpsllw $2` so only
/// 5 YMM constants (`u_lo, u_hi, nibble, zero, mask_stop`) are needed,
/// keeping all 10 AVX2 GFM constants resident with zero reloads.
#[inline]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn unified_3_masks_256(
    v: __m256i,
    u_lo: __m256i,
    u_hi: __m256i,
    nibble: __m256i,
    zero: __m256i,
    mask_stop: __m256i,
) -> (u64, u64, u64) {
    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    unsafe {
        let lo = _mm256_and_si256(v, nibble);
        let hi = _mm256_and_si256(_mm256_srli_epi16::<4>(v), nibble);
        let cls = _mm256_and_si256(_mm256_shuffle_epi8(u_lo, lo), _mm256_shuffle_epi8(u_hi, hi));
        let l = u64::from(_mm256_movemask_epi8(cls) as u32);
        let s = u64::from(
            !(_mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_and_si256(cls, mask_stop), zero))
                as u32),
        );
        let h_bits = _mm256_or_si256(_mm256_slli_epi16::<1>(cls), _mm256_slli_epi16::<2>(cls));
        let h = u64::from(_mm256_movemask_epi8(h_bits) as u32);
        (l, s, h)
    }
}

#[inline(always)]
fn inline_stop_bits_sse2(v: __m128i) -> u64 {
    // SAFETY: SSE2 is baseline on x86-64.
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
            _mm_cmpeq_epi8(
                _mm_and_si128(v, _mm_set1_epi8(!0x04u8 as i8)),
                _mm_set1_epi8(b'[' as i8),
            ),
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

#[inline(always)]
fn line_stop_bits_sse2(v: __m128i) -> u64 {
    // SAFETY: SSE2 is baseline on x86-64.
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
            _mm_cmpeq_epi8(
                _mm_and_si128(v, _mm_set1_epi8(!0x04u8 as i8)),
                _mm_set1_epi8(b'"' as i8),
            ),
            _mm_cmpeq_epi8(
                _mm_and_si128(v, _mm_set1_epi8(!0x02u8 as i8)),
                _mm_set1_epi8(b'<' as i8),
            ),
        );
        let m3 = _mm_or_si128(
            _mm_cmpeq_epi8(
                _mm_and_si128(v, _mm_set1_epi8(!0x04u8 as i8)),
                _mm_set1_epi8(b'[' as i8),
            ),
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
    // SAFETY: SSE2 is baseline on x86-64.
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

#[inline]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn gfm_extra_bits_128_avx2(
    v: __m128i,
    v_next: __m128i,
    ch_at: __m128i,
    ch_tilde: __m128i,
    ch_w: __m128i,
    ch_colon: __m128i,
    ch_slash: __m128i,
) -> u64 {
    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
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
    // SAFETY: `func` was chosen via CPU feature detection; `bytes.len() >= 16`.
    unsafe { func(bytes, from) }
}

unsafe fn find_line_end_sse2(bytes: &[u8], from: usize) -> usize {
    // SAFETY: SSE2 is baseline on x86-64.
    let (nl, cr, zero) = unsafe {
        (
            _mm_set1_epi8(b'\n' as i8),
            _mm_set1_epi8(b'\r' as i8),
            _mm_setzero_si128(),
        )
    };
    crate::search_ptr!(bytes, from, 0, ptr => {
        // SAFETY: `search_ptr!` guarantees 16 readable bytes at `ptr`.
        line_end_bits_128(unsafe { load128_ptr(ptr) }, nl, cr, zero)
    })
}

#[target_feature(enable = "avx2")]
unsafe fn find_line_end_avx2(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    if from >= len {
        return len;
    }
    let src_base = bytes.as_ptr();
    if len < 32 {
        #[allow(unused_unsafe)]
        // SAFETY: caller promises AVX2.
        let (nl, cr, zero) = unsafe {
            (
                _mm_set1_epi8(b'\n' as i8),
                _mm_set1_epi8(b'\r' as i8),
                _mm_setzero_si128(),
            )
        };
        let mut at = from;
        if len - at >= 16 {
            // SAFETY: `at + 16 <= len` and caller promises AVX2.
            let hits =
                unsafe { line_end_bits_128_avx2(load128_ptr_avx2(src_base.add(at)), nl, cr, zero) };
            if hits != 0 {
                return at + hits.trailing_zeros() as usize;
            }
            at += 16;
        }
        if at < len {
            let tail = len - 16;
            // SAFETY: `len >= 16` and caller promises AVX2.
            let hits = unsafe {
                line_end_bits_128_avx2(load128_ptr_avx2(src_base.add(tail)), nl, cr, zero)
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
        let hits = unsafe {
            let p = src_base.add(at);
            line_end_bits_256(load256_ptr(p), nl, cr, zero)
                | (line_end_bits_256(load256_ptr(p.add(32)), nl, cr, zero) << 32)
        };
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
        at += 64;
    }
    while len - at >= 32 {
        // SAFETY: `at + 32 <= len` and caller promises AVX2.
        let hits = unsafe { line_end_bits_256(load256_ptr(src_base.add(at)), nl, cr, zero) };
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
        at += 32;
    }
    if at < len {
        let tail = len - 32;
        // SAFETY: `len >= 32` and caller promises AVX2.
        let hits = unsafe { line_end_bits_256(load256_ptr(src_base.add(tail)), nl, cr, zero) }
            >> (at - tail);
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
    // SAFETY: `func` was chosen via CPU feature detection; `bytes.len() >= 16`.
    unsafe { func(bytes, from) }
}

unsafe fn find_html_special_sse2(bytes: &[u8], from: usize) -> usize {
    // SAFETY: SSE2 is baseline on x86-64.
    let (mask_qamp, cmp_qamp, mask_ang, cmp_ang) = unsafe {
        (
            _mm_set1_epi8(!0x04u8 as i8),
            _mm_set1_epi8(b'"' as i8),
            _mm_set1_epi8(!0x02u8 as i8),
            _mm_set1_epi8(b'<' as i8),
        )
    };
    crate::search_ptr!(bytes, from, 0, ptr => {
        // SAFETY: `search_ptr!` guarantees 16 readable bytes at `ptr`.
        html_special_bits_128(unsafe { load128_ptr(ptr) }, mask_qamp, cmp_qamp, mask_ang, cmp_ang)
    })
}

#[target_feature(enable = "avx2")]
unsafe fn find_html_special_avx2(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    if from >= len {
        return len;
    }
    let src_base = bytes.as_ptr();
    if len < 32 {
        #[allow(unused_unsafe)]
        // SAFETY: caller promises AVX2.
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
            // SAFETY: `at + 16 <= len` and caller promises AVX2.
            let hits = unsafe {
                html_special_bits_128_avx2(
                    load128_ptr_avx2(src_base.add(at)),
                    mask_qamp,
                    cmp_qamp,
                    mask_ang,
                    cmp_ang,
                )
            };
            if hits != 0 {
                return at + hits.trailing_zeros() as usize;
            }
            at += 16;
        }
        if at < len {
            let tail = len - 16;
            // SAFETY: `len >= 16` and caller promises AVX2.
            let hits = unsafe {
                html_special_bits_128_avx2(
                    load128_ptr_avx2(src_base.add(tail)),
                    mask_qamp,
                    cmp_qamp,
                    mask_ang,
                    cmp_ang,
                )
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
        let hits = unsafe {
            let p = src_base.add(at);
            html_special_bits_256(load256_ptr(p), mask_qamp, cmp_qamp, mask_ang, cmp_ang)
                | (html_special_bits_256(
                    load256_ptr(p.add(32)),
                    mask_qamp,
                    cmp_qamp,
                    mask_ang,
                    cmp_ang,
                ) << 32)
        };
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
        at += 64;
    }
    while len - at >= 32 {
        // SAFETY: `at + 32 <= len` and caller promises AVX2.
        let hits = unsafe {
            html_special_bits_256(
                load256_ptr(src_base.add(at)),
                mask_qamp,
                cmp_qamp,
                mask_ang,
                cmp_ang,
            )
        };
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
        at += 32;
    }
    if at < len {
        let tail = len - 32;
        // SAFETY: `len >= 32` and caller promises AVX2.
        let hits = unsafe {
            html_special_bits_256(
                load256_ptr(src_base.add(tail)),
                mask_qamp,
                cmp_qamp,
                mask_ang,
                cmp_ang,
            )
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
    // SAFETY: `func` was chosen via CPU feature detection; `bytes.len() >= 16`.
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
    // SAFETY: `low` and `high` are 16 readable bytes; SSE2 is baseline.
    let (low_v, high_v, nibble, zero) = unsafe {
        (
            load128_ptr(low.as_ptr()),
            load128_ptr(high.as_ptr()),
            _mm_set1_epi8(0x0F),
            _mm_setzero_si128(),
        )
    };
    crate::search_ptr!(bytes, from, 0, ptr => {
        // SAFETY: `search_ptr!` guarantees 16 readable bytes; caller promises SSSE3.
        unsafe { set_bits_128(load128_ptr(ptr), low_v, high_v, nibble, zero) }
    })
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
    let src_base = bytes.as_ptr();
    if len < 32 {
        #[allow(unused_unsafe)]
        // SAFETY: `low`/`high` are 16 bytes; caller promises AVX2.
        let (low128, high128, nibble, zero) = unsafe {
            (
                load128_ptr_avx2(low.as_ptr()),
                load128_ptr_avx2(high.as_ptr()),
                _mm_set1_epi8(0x0F),
                _mm_setzero_si128(),
            )
        };
        let mut at = from;
        if len - at >= 16 {
            // SAFETY: `at + 16 <= len` and caller promises AVX2.
            let hits = unsafe {
                set_bits_128_avx2(
                    load128_ptr_avx2(src_base.add(at)),
                    low128,
                    high128,
                    nibble,
                    zero,
                )
            };
            if hits != 0 {
                return at + hits.trailing_zeros() as usize;
            }
            at += 16;
        }
        if at < len {
            let tail = len - 16;
            // SAFETY: `len >= 16` and caller promises AVX2.
            let hits = unsafe {
                set_bits_128_avx2(
                    load128_ptr_avx2(src_base.add(tail)),
                    low128,
                    high128,
                    nibble,
                    zero,
                )
            } >> (at - tail);
            if hits != 0 {
                return at + hits.trailing_zeros() as usize;
            }
        }
        return len;
    }

    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let (low256, high256, nibble, zero) = unsafe {
        (
            broadcast_table_avx2(low),
            broadcast_table_avx2(high),
            _mm256_set1_epi8(0x0F),
            _mm256_setzero_si256(),
        )
    };
    let mut at = from;
    while len - at >= 64 {
        // SAFETY: `at + 64 <= len` and caller promises AVX2.
        let hits = unsafe {
            let p = src_base.add(at);
            set_bits_256(load256_ptr(p), low256, high256, nibble, zero)
                | (set_bits_256(load256_ptr(p.add(32)), low256, high256, nibble, zero) << 32)
        };
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
        at += 64;
    }
    while len - at >= 32 {
        // SAFETY: `at + 32 <= len` and caller promises AVX2.
        let hits =
            unsafe { set_bits_256(load256_ptr(src_base.add(at)), low256, high256, nibble, zero) };
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
        at += 32;
    }
    if at < len {
        let tail = len - 32;
        // SAFETY: `len >= 32` and caller promises AVX2.
        let hits = unsafe {
            set_bits_256(
                load256_ptr(src_base.add(tail)),
                low256,
                high256,
                nibble,
                zero,
            )
        } >> (at - tail);
        if hits != 0 {
            return at + hits.trailing_zeros() as usize;
        }
    }
    len
}

// =========================================================================
// classify_tile_64 (SoA): AVX2 -> SSSE3 -> SSE2
// =========================================================================

type ClassifyTileFn =
    unsafe fn(&[u8], &mut [u64], &mut [u64], &mut [u64], &mut [u64], bool) -> usize;

static CLASSIFY_TILE_64: OnceLock<ClassifyTileFn> = OnceLock::new();

#[inline]
pub(crate) fn classify_tile_64(
    bytes: &[u8],
    out_line: &mut [u64],
    out_stop: &mut [u64],
    out_html: &mut [u64],
    out_gfm: &mut [u64],
    gfm: bool,
) -> usize {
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
    unsafe { func(bytes, out_line, out_stop, out_html, out_gfm, gfm) }
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn classify_3_masks_sse2_64(
    v0: __m128i,
    v1: __m128i,
    v2: __m128i,
    v3: __m128i,
    nl: __m128i,
    cr: __m128i,
    zero: __m128i,
    mask_qamp: __m128i,
    cmp_qamp: __m128i,
    mask_ang: __m128i,
    cmp_ang: __m128i,
) -> (u64, u64, u64) {
    let l = line_end_bits_128(v0, nl, cr, zero)
        | (line_end_bits_128(v1, nl, cr, zero) << 16)
        | (line_end_bits_128(v2, nl, cr, zero) << 32)
        | (line_end_bits_128(v3, nl, cr, zero) << 48);
    let s = inline_stop_bits_sse2(v0)
        | (inline_stop_bits_sse2(v1) << 16)
        | (inline_stop_bits_sse2(v2) << 32)
        | (inline_stop_bits_sse2(v3) << 48);
    let h = html_special_bits_128(v0, mask_qamp, cmp_qamp, mask_ang, cmp_ang)
        | (html_special_bits_128(v1, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 16)
        | (html_special_bits_128(v2, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 32)
        | (html_special_bits_128(v3, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 48);
    (l, s, h)
}

unsafe fn classify_tile_64_sse2(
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

    // SAFETY: SSE2 is baseline on x86-64.
    let (nl, cr, zero, mask_qamp, cmp_qamp, mask_ang, cmp_ang) = unsafe {
        (
            _mm_set1_epi8(b'\n' as i8),
            _mm_set1_epi8(b'\r' as i8),
            _mm_setzero_si128(),
            _mm_set1_epi8(!0x04u8 as i8),
            _mm_set1_epi8(b'"' as i8),
            _mm_set1_epi8(!0x02u8 as i8),
            _mm_set1_epi8(b'<' as i8),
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
            // SAFETY: `b < full_blocks` guarantees `b * 64 + 64 <= len` and `b < out_*.len()`.
            unsafe {
                let p = src_base.add(b * 64);
                let (l, s, h) = classify_3_masks_sse2_64(
                    load128_ptr(p),
                    load128_ptr(p.add(16)),
                    load128_ptr(p.add(32)),
                    load128_ptr(p.add(48)),
                    nl,
                    cr,
                    zero,
                    mask_qamp,
                    cmp_qamp,
                    mask_ang,
                    cmp_ang,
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
                    classify_3_masks_sse2_64(
                        load128_ptr(p),
                        load128_ptr(p.add(16)),
                        load128_ptr(p.add(32)),
                        load128_ptr(p.add(48)),
                        nl,
                        cr,
                        zero,
                        mask_qamp,
                        cmp_qamp,
                        mask_ang,
                        cmp_ang,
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
                    let v = unsafe { load128_ptr(src_base.add(off)) };
                    l |= line_end_bits_128(v, nl, cr, zero) << off;
                    s |= inline_stop_bits_sse2(v) << off;
                    h |= html_special_bits_128(v, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << off;
                    off += 16;
                }
                if off < len {
                    let shift = 16 - (len - off);
                    // SAFETY: `len >= 16`.
                    let v = unsafe { load128_ptr(src_base.add(len - 16)) };
                    l |= (line_end_bits_128(v, nl, cr, zero) >> shift) << off;
                    s |= (inline_stop_bits_sse2(v) >> shift) << off;
                    h |= (html_special_bits_128(v, mask_qamp, cmp_qamp, mask_ang, cmp_ang)
                        >> shift)
                        << off;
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

    // SAFETY: SSE2 is baseline on x86-64.
    let (ch_at, ch_tilde, ch_w, ch_colon, ch_slash) = unsafe {
        (
            _mm_set1_epi8(b'@' as i8),
            _mm_set1_epi8(b'~' as i8),
            _mm_set1_epi8(b'w' as i8),
            _mm_set1_epi8(b':' as i8),
            _mm_set1_epi8(b'/' as i8),
        )
    };

    let fast_blocks = blocks.min(len.saturating_sub(16) / 64);
    if fast_blocks > 0 {
        // SAFETY: `fast_blocks > 0` implies `len >= 80 >= 16`.
        let mut v0 = unsafe { load128_ptr(src_base) };
        for b in 0..fast_blocks {
            // SAFETY: `b < fast_blocks` guarantees `(b + 1) * 64 + 16 <= len` and `b < out_*.len()`.
            unsafe {
                let p = src_base.add(b * 64);
                let v1 = load128_ptr(p.add(16));
                let v2 = load128_ptr(p.add(32));
                let v3 = load128_ptr(p.add(48));
                let v_next = load128_ptr(p.add(64));

                let (l, s, h) = classify_3_masks_sse2_64(
                    v0, v1, v2, v3, nl, cr, zero, mask_qamp, cmp_qamp, mask_ang, cmp_ang,
                );
                let g = gfm_extra_bits_128(
                    v0,
                    shift_left_1_sse2(v0, v1),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                ) | (gfm_extra_bits_128(
                    v1,
                    shift_left_1_sse2(v1, v2),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                ) << 16)
                    | (gfm_extra_bits_128(
                        v2,
                        shift_left_1_sse2(v2, v3),
                        ch_at,
                        ch_tilde,
                        ch_w,
                        ch_colon,
                        ch_slash,
                    ) << 32)
                    | (gfm_extra_bits_128(
                        v3,
                        shift_left_1_sse2(v3, v_next),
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
                v0 = v_next;
            }
        }
    }

    for b in fast_blocks..full_blocks {
        let base = b * 64;
        // SAFETY: `b < full_blocks` guarantees `base + 64 <= len` and `b < out_*.len()`.
        unsafe {
            let p = src_base.add(base);
            let v0 = load128_ptr(p);
            let v1 = load128_ptr(p.add(16));
            let v2 = load128_ptr(p.add(32));
            let v3 = load128_ptr(p.add(48));
            let next_byte = if base + 64 < len {
                *src_base.add(base + 64)
            } else {
                b'a'
            };
            let (l, s, h) = classify_3_masks_sse2_64(
                v0, v1, v2, v3, nl, cr, zero, mask_qamp, cmp_qamp, mask_ang, cmp_ang,
            );
            let g = gfm_extra_bits_128(
                v0,
                shift_left_1_sse2(v0, v1),
                ch_at,
                ch_tilde,
                ch_w,
                ch_colon,
                ch_slash,
            ) | (gfm_extra_bits_128(
                v1,
                shift_left_1_sse2(v1, v2),
                ch_at,
                ch_tilde,
                ch_w,
                ch_colon,
                ch_slash,
            ) << 16)
                | (gfm_extra_bits_128(
                    v2,
                    shift_left_1_sse2(v2, v3),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                ) << 32)
                | (gfm_extra_bits_128(
                    v3,
                    shift_left_1_sse2(v3, _mm_set1_epi8(next_byte as i8)),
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
                let v0 = load128_ptr(p);
                let v1 = load128_ptr(p.add(16));
                let v2 = load128_ptr(p.add(32));
                let v3 = load128_ptr(p.add(48));
                let (l, s, h) = classify_3_masks_sse2_64(
                    v0, v1, v2, v3, nl, cr, zero, mask_qamp, cmp_qamp, mask_ang, cmp_ang,
                );
                let g = gfm_extra_bits_128(
                    v0,
                    shift_left_1_sse2(v0, v1),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                ) | (gfm_extra_bits_128(
                    v1,
                    shift_left_1_sse2(v1, v2),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                ) << 16)
                    | (gfm_extra_bits_128(
                        v2,
                        shift_left_1_sse2(v2, v3),
                        ch_at,
                        ch_tilde,
                        ch_w,
                        ch_colon,
                        ch_slash,
                    ) << 32)
                    | (gfm_extra_bits_128(
                        v3,
                        shift_left_1_sse2(v3, _mm_set1_epi8(b'a' as i8)),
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
                    let v = load128_ptr(src_base.add(off));
                    let next_byte = if off + 16 < len {
                        *src_base.add(off + 16)
                    } else {
                        b'a'
                    };
                    l |= line_end_bits_128(v, nl, cr, zero) << off;
                    s |= inline_stop_bits_sse2(v) << off;
                    h |= html_special_bits_128(v, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << off;
                    g |= gfm_extra_bits_128(
                        v,
                        shift_left_1_sse2(v, _mm_set1_epi8(next_byte as i8)),
                        ch_at,
                        ch_tilde,
                        ch_w,
                        ch_colon,
                        ch_slash,
                    ) << off;
                }
                off += 16;
            }
            if off < len {
                let shift = 16 - (len - off);
                // SAFETY: `len >= 16`.
                unsafe {
                    let v = load128_ptr(src_base.add(len - 16));
                    l |= (line_end_bits_128(v, nl, cr, zero) >> shift) << off;
                    s |= (inline_stop_bits_sse2(v) >> shift) << off;
                    h |= (html_special_bits_128(v, mask_qamp, cmp_qamp, mask_ang, cmp_ang)
                        >> shift)
                        << off;
                    g |= (gfm_extra_bits_128(
                        v,
                        shift_left_1_sse2(v, _mm_set1_epi8(b'a' as i8)),
                        ch_at,
                        ch_tilde,
                        ch_w,
                        ch_colon,
                        ch_slash,
                    ) >> shift)
                        << off;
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

#[target_feature(enable = "ssse3")]
unsafe fn classify_tile_64_ssse3(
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

    #[allow(unused_unsafe)]
    // SAFETY: static tables are 16 bytes; SSE2 is baseline.
    let (u_lo, u_hi, nibble, zero, mask_stop, mask_html) = unsafe {
        (
            load128_ptr(UNIFIED_LO.as_ptr()),
            load128_ptr(UNIFIED_HI.as_ptr()),
            _mm_set1_epi8(0x0F),
            _mm_setzero_si128(),
            _mm_set1_epi8(UNIFIED_MASK_STOP as i8),
            _mm_set1_epi8(UNIFIED_MASK_HTML as i8),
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
            // SAFETY: `b < full_blocks` guarantees `b * 64 + 64 <= len` and `b < out_*.len()`.
            unsafe {
                let p = src_base.add(b * 64);
                let (l0, s0, h0) = unified_3_masks_128(
                    load128_ptr(p),
                    u_lo,
                    u_hi,
                    nibble,
                    zero,
                    mask_stop,
                    mask_html,
                );
                let (l1, s1, h1) = unified_3_masks_128(
                    load128_ptr(p.add(16)),
                    u_lo,
                    u_hi,
                    nibble,
                    zero,
                    mask_stop,
                    mask_html,
                );
                let (l2, s2, h2) = unified_3_masks_128(
                    load128_ptr(p.add(32)),
                    u_lo,
                    u_hi,
                    nibble,
                    zero,
                    mask_stop,
                    mask_html,
                );
                let (l3, s3, h3) = unified_3_masks_128(
                    load128_ptr(p.add(48)),
                    u_lo,
                    u_hi,
                    nibble,
                    zero,
                    mask_stop,
                    mask_html,
                );
                *dst_line.add(b) = l0 | (l1 << 16) | (l2 << 32) | (l3 << 48);
                *dst_stop.add(b) = s0 | (s1 << 16) | (s2 << 32) | (s3 << 48);
                *dst_html.add(b) = h0 | (h1 << 16) | (h2 << 32) | (h3 << 48);
                *dst_gfm.add(b) = 0;
            }
        }
        if full_blocks < blocks {
            let rem = len - full_blocks * 64;
            let (l, s, h) = if len >= 64 {
                let shift = 64 - rem;
                // SAFETY: `len >= 64` and caller promises SSSE3.
                unsafe {
                    let p = src_base.add(len - 64);
                    let (l0, s0, h0) = unified_3_masks_128(
                        load128_ptr(p),
                        u_lo,
                        u_hi,
                        nibble,
                        zero,
                        mask_stop,
                        mask_html,
                    );
                    let (l1, s1, h1) = unified_3_masks_128(
                        load128_ptr(p.add(16)),
                        u_lo,
                        u_hi,
                        nibble,
                        zero,
                        mask_stop,
                        mask_html,
                    );
                    let (l2, s2, h2) = unified_3_masks_128(
                        load128_ptr(p.add(32)),
                        u_lo,
                        u_hi,
                        nibble,
                        zero,
                        mask_stop,
                        mask_html,
                    );
                    let (l3, s3, h3) = unified_3_masks_128(
                        load128_ptr(p.add(48)),
                        u_lo,
                        u_hi,
                        nibble,
                        zero,
                        mask_stop,
                        mask_html,
                    );
                    (
                        (l0 | (l1 << 16) | (l2 << 32) | (l3 << 48)) >> shift,
                        (s0 | (s1 << 16) | (s2 << 32) | (s3 << 48)) >> shift,
                        (h0 | (h1 << 16) | (h2 << 32) | (h3 << 48)) >> shift,
                    )
                }
            } else if len >= 16 {
                let mut l = 0u64;
                let mut s = 0u64;
                let mut h = 0u64;
                let mut off = 0usize;
                while off + 16 <= len {
                    // SAFETY: `off + 16 <= len` and caller promises SSSE3.
                    let (ll, ss, hh) = unsafe {
                        unified_3_masks_128(
                            load128_ptr(src_base.add(off)),
                            u_lo,
                            u_hi,
                            nibble,
                            zero,
                            mask_stop,
                            mask_html,
                        )
                    };
                    l |= ll << off;
                    s |= ss << off;
                    h |= hh << off;
                    off += 16;
                }
                if off < len {
                    let shift = 16 - (len - off);
                    // SAFETY: `len >= 16` and caller promises SSSE3.
                    let (ll, ss, hh) = unsafe {
                        unified_3_masks_128(
                            load128_ptr(src_base.add(len - 16)),
                            u_lo,
                            u_hi,
                            nibble,
                            zero,
                            mask_stop,
                            mask_html,
                        )
                    };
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

    #[allow(unused_unsafe)]
    // SAFETY: SSE2 is baseline on x86-64.
    let (ch_at, ch_tilde, ch_w, ch_colon, ch_slash) = unsafe {
        (
            _mm_set1_epi8(b'@' as i8),
            _mm_set1_epi8(b'~' as i8),
            _mm_set1_epi8(b'w' as i8),
            _mm_set1_epi8(b':' as i8),
            _mm_set1_epi8(b'/' as i8),
        )
    };

    let fast_blocks = blocks.min(len.saturating_sub(16) / 64);
    if fast_blocks > 0 {
        // SAFETY: `fast_blocks > 0` implies `len >= 80 >= 16`.
        let mut v0 = unsafe { load128_ptr(src_base) };
        for b in 0..fast_blocks {
            // SAFETY: `b < fast_blocks` guarantees `(b + 1) * 64 + 16 <= len` and `b < out_*.len()`.
            unsafe {
                let p = src_base.add(b * 64);
                let (l0, s0, h0) =
                    unified_3_masks_128(v0, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
                let v1 = load128_ptr(p.add(16));
                let g0 = gfm_extra_bits_128(
                    v0,
                    shift_left_1_ssse3(v0, v1),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                let (l1, s1, h1) =
                    unified_3_masks_128(v1, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
                let v2 = load128_ptr(p.add(32));
                let g1 = gfm_extra_bits_128(
                    v1,
                    shift_left_1_ssse3(v1, v2),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                let (l2, s2, h2) =
                    unified_3_masks_128(v2, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
                let v3 = load128_ptr(p.add(48));
                let g2 = gfm_extra_bits_128(
                    v2,
                    shift_left_1_ssse3(v2, v3),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                let (l3, s3, h3) =
                    unified_3_masks_128(v3, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
                let v_next = load128_ptr(p.add(64));
                let g3 = gfm_extra_bits_128(
                    v3,
                    shift_left_1_ssse3(v3, v_next),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );

                *dst_line.add(b) = l0 | (l1 << 16) | (l2 << 32) | (l3 << 48);
                *dst_stop.add(b) = s0 | (s1 << 16) | (s2 << 32) | (s3 << 48);
                *dst_html.add(b) = h0 | (h1 << 16) | (h2 << 32) | (h3 << 48);
                *dst_gfm.add(b) = g0 | (g1 << 16) | (g2 << 32) | (g3 << 48);
                v0 = v_next;
            }
        }
    }

    for b in fast_blocks..full_blocks {
        let base = b * 64;
        // SAFETY: `b < full_blocks` guarantees `base + 64 <= len` and `b < out_*.len()`.
        unsafe {
            let p = src_base.add(base);
            let v0 = load128_ptr(p);
            let v1 = load128_ptr(p.add(16));
            let v2 = load128_ptr(p.add(32));
            let v3 = load128_ptr(p.add(48));
            let next_byte = if base + 64 < len {
                *src_base.add(base + 64)
            } else {
                b'a'
            };
            let (l0, s0, h0) =
                unified_3_masks_128(v0, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
            let (l1, s1, h1) =
                unified_3_masks_128(v1, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
            let (l2, s2, h2) =
                unified_3_masks_128(v2, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
            let (l3, s3, h3) =
                unified_3_masks_128(v3, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
            let g0 = gfm_extra_bits_128(
                v0,
                shift_left_1_ssse3(v0, v1),
                ch_at,
                ch_tilde,
                ch_w,
                ch_colon,
                ch_slash,
            );
            let g1 = gfm_extra_bits_128(
                v1,
                shift_left_1_ssse3(v1, v2),
                ch_at,
                ch_tilde,
                ch_w,
                ch_colon,
                ch_slash,
            );
            let g2 = gfm_extra_bits_128(
                v2,
                shift_left_1_ssse3(v2, v3),
                ch_at,
                ch_tilde,
                ch_w,
                ch_colon,
                ch_slash,
            );
            let g3 = gfm_extra_bits_128(
                v3,
                shift_left_1_ssse3(v3, _mm_set1_epi8(next_byte as i8)),
                ch_at,
                ch_tilde,
                ch_w,
                ch_colon,
                ch_slash,
            );
            *dst_line.add(b) = l0 | (l1 << 16) | (l2 << 32) | (l3 << 48);
            *dst_stop.add(b) = s0 | (s1 << 16) | (s2 << 32) | (s3 << 48);
            *dst_html.add(b) = h0 | (h1 << 16) | (h2 << 32) | (h3 << 48);
            *dst_gfm.add(b) = g0 | (g1 << 16) | (g2 << 32) | (g3 << 48);
        }
    }

    if full_blocks < blocks {
        let rem = len - full_blocks * 64;
        let (l, s, h, g) = if len >= 64 {
            let shift = 64 - rem;
            // SAFETY: `len >= 64` and caller promises SSSE3.
            unsafe {
                let p = src_base.add(len - 64);
                let v0 = load128_ptr(p);
                let v1 = load128_ptr(p.add(16));
                let v2 = load128_ptr(p.add(32));
                let v3 = load128_ptr(p.add(48));
                let (l0, s0, h0) =
                    unified_3_masks_128(v0, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
                let (l1, s1, h1) =
                    unified_3_masks_128(v1, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
                let (l2, s2, h2) =
                    unified_3_masks_128(v2, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
                let (l3, s3, h3) =
                    unified_3_masks_128(v3, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
                let g0 = gfm_extra_bits_128(
                    v0,
                    shift_left_1_ssse3(v0, v1),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                let g1 = gfm_extra_bits_128(
                    v1,
                    shift_left_1_ssse3(v1, v2),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                let g2 = gfm_extra_bits_128(
                    v2,
                    shift_left_1_ssse3(v2, v3),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                let g3 = gfm_extra_bits_128(
                    v3,
                    shift_left_1_ssse3(v3, _mm_set1_epi8(b'a' as i8)),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                (
                    (l0 | (l1 << 16) | (l2 << 32) | (l3 << 48)) >> shift,
                    (s0 | (s1 << 16) | (s2 << 32) | (s3 << 48)) >> shift,
                    (h0 | (h1 << 16) | (h2 << 32) | (h3 << 48)) >> shift,
                    (g0 | (g1 << 16) | (g2 << 32) | (g3 << 48)) >> shift,
                )
            }
        } else if len >= 16 {
            let mut l = 0u64;
            let mut s = 0u64;
            let mut h = 0u64;
            let mut g = 0u64;
            let mut off = 0usize;
            while off + 16 <= len {
                // SAFETY: `off + 16 <= len` and caller promises SSSE3.
                unsafe {
                    let v = load128_ptr(src_base.add(off));
                    let next_byte = if off + 16 < len {
                        *src_base.add(off + 16)
                    } else {
                        b'a'
                    };
                    let (ll, ss, hh) =
                        unified_3_masks_128(v, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
                    let gg = gfm_extra_bits_128(
                        v,
                        shift_left_1_ssse3(v, _mm_set1_epi8(next_byte as i8)),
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
                // SAFETY: `len >= 16` and caller promises SSSE3.
                unsafe {
                    let v = load128_ptr(src_base.add(len - 16));
                    let (ll, ss, hh) =
                        unified_3_masks_128(v, u_lo, u_hi, nibble, zero, mask_stop, mask_html);
                    let gg = gfm_extra_bits_128(
                        v,
                        shift_left_1_ssse3(v, _mm_set1_epi8(b'a' as i8)),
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

#[target_feature(enable = "avx2")]
unsafe fn classify_tile_64_avx2(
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

    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let (u_lo, u_hi, nibble, zero, mask_stop) = unsafe {
        (
            broadcast_table_avx2(&UNIFIED_LO),
            broadcast_table_avx2(&UNIFIED_HI),
            _mm256_set1_epi8(0x0F),
            _mm256_setzero_si256(),
            _mm256_set1_epi8(UNIFIED_MASK_STOP as i8),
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
            // SAFETY: `b < full_blocks` guarantees `b * 64 + 64 <= len` and `b < out_*.len()`.
            unsafe {
                let p = src_base.add(b * 64);
                let (l0, s0, h0) =
                    unified_3_masks_256(load256_ptr(p), u_lo, u_hi, nibble, zero, mask_stop);
                let (l1, s1, h1) = unified_3_masks_256(
                    load256_ptr(p.add(32)),
                    u_lo,
                    u_hi,
                    nibble,
                    zero,
                    mask_stop,
                );
                *dst_line.add(b) = l0 | (l1 << 32);
                *dst_stop.add(b) = s0 | (s1 << 32);
                *dst_html.add(b) = h0 | (h1 << 32);
                *dst_gfm.add(b) = 0;
            }
        }
        if full_blocks < blocks {
            let rem = len - full_blocks * 64;
            let (l, s, h) = if len >= 64 {
                let shift = 64 - rem;
                // SAFETY: `len >= 64` and caller promises AVX2.
                unsafe {
                    let p = src_base.add(len - 64);
                    let (l0, s0, h0) =
                        unified_3_masks_256(load256_ptr(p), u_lo, u_hi, nibble, zero, mask_stop);
                    let (l1, s1, h1) = unified_3_masks_256(
                        load256_ptr(p.add(32)),
                        u_lo,
                        u_hi,
                        nibble,
                        zero,
                        mask_stop,
                    );
                    (
                        (l0 | (l1 << 32)) >> shift,
                        (s0 | (s1 << 32)) >> shift,
                        (h0 | (h1 << 32)) >> shift,
                    )
                }
            } else if len >= 32 {
                let shift = 64 - len;
                // SAFETY: `32 <= len < 64` and caller promises AVX2.
                unsafe {
                    let (l0, s0, h0) = unified_3_masks_256(
                        load256_ptr(src_base),
                        u_lo,
                        u_hi,
                        nibble,
                        zero,
                        mask_stop,
                    );
                    let (l1, s1, h1) = unified_3_masks_256(
                        load256_ptr(src_base.add(len - 32)),
                        u_lo,
                        u_hi,
                        nibble,
                        zero,
                        mask_stop,
                    );
                    (
                        l0 | ((l1 >> shift) << 32),
                        s0 | ((s1 >> shift) << 32),
                        h0 | ((h1 >> shift) << 32),
                    )
                }
            } else if len >= 16 {
                #[allow(unused_unsafe)]
                // SAFETY: `16 <= len < 32` and caller promises AVX2 (VEX-encoded 128-bit ops).
                unsafe {
                    let u_lo128 = load128_ptr_avx2(UNIFIED_LO.as_ptr());
                    let u_hi128 = load128_ptr_avx2(UNIFIED_HI.as_ptr());
                    let nib128 = _mm_set1_epi8(0x0F);
                    let z128 = _mm_setzero_si128();
                    let ms128 = _mm_set1_epi8(UNIFIED_MASK_STOP as i8);
                    let mh128 = _mm_set1_epi8(UNIFIED_MASK_HTML as i8);
                    let (l0, s0, h0) = unified_3_masks_128_avx2(
                        load128_ptr_avx2(src_base),
                        u_lo128,
                        u_hi128,
                        nib128,
                        z128,
                        ms128,
                        mh128,
                    );
                    if len == 16 {
                        (l0, s0, h0)
                    } else {
                        let shift = 32 - len;
                        let (l1, s1, h1) = unified_3_masks_128_avx2(
                            load128_ptr_avx2(src_base.add(len - 16)),
                            u_lo128,
                            u_hi128,
                            nib128,
                            z128,
                            ms128,
                            mh128,
                        );
                        (
                            l0 | ((l1 >> shift) << 16),
                            s0 | ((s1 >> shift) << 16),
                            h0 | ((h1 >> shift) << 16),
                        )
                    }
                }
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

    // Every `b < fast_blocks` satisfies `(b + 1) * 64 + 32 <= len`, so
    // `v_next = load256_ptr(p.add(64))` is strictly in bounds and carries
    // into the next iteration without reloading or split-line `+1`/`+33` loads.
    let fast_blocks = blocks.min(len.saturating_sub(32) / 64);
    if fast_blocks > 0 {
        // SAFETY: `fast_blocks > 0` implies `len >= 96 >= 32` and caller promises AVX2.
        let mut v0 = unsafe { load256_ptr(src_base) };
        for b in 0..fast_blocks {
            // SAFETY: `b < fast_blocks` guarantees `(b + 1) * 64 + 32 <= len` and `b < out_*.len()`.
            unsafe {
                let p = src_base.add(b * 64);
                let (l0, s0, h0) = unified_3_masks_256(v0, u_lo, u_hi, nibble, zero, mask_stop);
                let v1 = load256_ptr(p.add(32));
                let g0 = gfm_extra_bits_256(
                    v0,
                    shift_left_1_avx2(v0, v1),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                let (l1, s1, h1) = unified_3_masks_256(v1, u_lo, u_hi, nibble, zero, mask_stop);
                let v_next = load256_ptr(p.add(64));
                let g1 = gfm_extra_bits_256(
                    v1,
                    shift_left_1_avx2(v1, v_next),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );

                *dst_line.add(b) = l0 | (l1 << 32);
                *dst_stop.add(b) = s0 | (s1 << 32);
                *dst_html.add(b) = h0 | (h1 << 32);
                *dst_gfm.add(b) = g0 | (g1 << 32);
                v0 = v_next;
            }
        }
    }

    // At most one remaining full 64-byte block where `base + 64 + 32 > len`.
    for b in fast_blocks..full_blocks {
        let base = b * 64;
        // SAFETY: `b < full_blocks` guarantees `base + 64 <= len` and `b < out_*.len()`.
        unsafe {
            let p = src_base.add(base);
            let v0 = load256_ptr(p);
            let v1 = load256_ptr(p.add(32));
            let next_byte = if base + 64 < len {
                *src_base.add(base + 64)
            } else {
                b'a'
            };
            let (l0, s0, h0) = unified_3_masks_256(v0, u_lo, u_hi, nibble, zero, mask_stop);
            let (l1, s1, h1) = unified_3_masks_256(v1, u_lo, u_hi, nibble, zero, mask_stop);
            let g0 = gfm_extra_bits_256(
                v0,
                shift_left_1_avx2(v0, v1),
                ch_at,
                ch_tilde,
                ch_w,
                ch_colon,
                ch_slash,
            );
            let g1 = gfm_extra_bits_256(
                v1,
                shift_left_1_avx2(v1, _mm256_set1_epi8(next_byte as i8)),
                ch_at,
                ch_tilde,
                ch_w,
                ch_colon,
                ch_slash,
            );
            *dst_line.add(b) = l0 | (l1 << 32);
            *dst_stop.add(b) = s0 | (s1 << 32);
            *dst_html.add(b) = h0 | (h1 << 32);
            *dst_gfm.add(b) = g0 | (g1 << 32);
        }
    }

    if full_blocks < blocks {
        let rem = len - full_blocks * 64;
        let (l, s, h, g) = if len >= 64 {
            let shift = 64 - rem;
            // SAFETY: `len >= 64` and caller promises AVX2.
            unsafe {
                let p = src_base.add(len - 64);
                let v0 = load256_ptr(p);
                let v1 = load256_ptr(p.add(32));
                let (l0, s0, h0) = unified_3_masks_256(v0, u_lo, u_hi, nibble, zero, mask_stop);
                let (l1, s1, h1) = unified_3_masks_256(v1, u_lo, u_hi, nibble, zero, mask_stop);
                let g0 = gfm_extra_bits_256(
                    v0,
                    shift_left_1_avx2(v0, v1),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                let g1 = gfm_extra_bits_256(
                    v1,
                    shift_left_1_avx2(v1, _mm256_set1_epi8(b'a' as i8)),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                (
                    (l0 | (l1 << 32)) >> shift,
                    (s0 | (s1 << 32)) >> shift,
                    (h0 | (h1 << 32)) >> shift,
                    (g0 | (g1 << 32)) >> shift,
                )
            }
        } else if len >= 32 {
            let shift = 64 - len;
            // SAFETY: `32 <= len < 64` and caller promises AVX2.
            unsafe {
                let v0 = load256_ptr(src_base);
                let v1 = load256_ptr(src_base.add(len - 32));
                let next32 = if len > 32 { *src_base.add(32) } else { b'a' };
                let (l0, s0, h0) = unified_3_masks_256(v0, u_lo, u_hi, nibble, zero, mask_stop);
                let (l1, s1, h1) = unified_3_masks_256(v1, u_lo, u_hi, nibble, zero, mask_stop);
                let g0 = gfm_extra_bits_256(
                    v0,
                    shift_left_1_avx2(v0, _mm256_set1_epi8(next32 as i8)),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                let g1 = gfm_extra_bits_256(
                    v1,
                    shift_left_1_avx2(v1, _mm256_set1_epi8(b'a' as i8)),
                    ch_at,
                    ch_tilde,
                    ch_w,
                    ch_colon,
                    ch_slash,
                );
                (
                    l0 | ((l1 >> shift) << 32),
                    s0 | ((s1 >> shift) << 32),
                    h0 | ((h1 >> shift) << 32),
                    g0 | ((g1 >> shift) << 32),
                )
            }
        } else if len >= 16 {
            #[allow(unused_unsafe)]
            // SAFETY: `16 <= len < 32` and caller promises AVX2 (VEX-encoded 128-bit ops).
            unsafe {
                let u_lo128 = load128_ptr_avx2(UNIFIED_LO.as_ptr());
                let u_hi128 = load128_ptr_avx2(UNIFIED_HI.as_ptr());
                let nib128 = _mm_set1_epi8(0x0F);
                let z128 = _mm_setzero_si128();
                let ms128 = _mm_set1_epi8(UNIFIED_MASK_STOP as i8);
                let mh128 = _mm_set1_epi8(UNIFIED_MASK_HTML as i8);
                let at128 = _mm_set1_epi8(b'@' as i8);
                let tilde128 = _mm_set1_epi8(b'~' as i8);
                let w128 = _mm_set1_epi8(b'w' as i8);
                let col128 = _mm_set1_epi8(b':' as i8);
                let sl128 = _mm_set1_epi8(b'/' as i8);

                let v0 = load128_ptr_avx2(src_base);
                let next16 = if len > 16 { *src_base.add(16) } else { b'a' };
                let (l0, s0, h0) =
                    unified_3_masks_128_avx2(v0, u_lo128, u_hi128, nib128, z128, ms128, mh128);
                let g0 = gfm_extra_bits_128_avx2(
                    v0,
                    _mm_alignr_epi8::<1>(_mm_set1_epi8(next16 as i8), v0),
                    at128,
                    tilde128,
                    w128,
                    col128,
                    sl128,
                );
                if len == 16 {
                    (l0, s0, h0, g0)
                } else {
                    let shift = 32 - len;
                    let v1 = load128_ptr_avx2(src_base.add(len - 16));
                    let (l1, s1, h1) =
                        unified_3_masks_128_avx2(v1, u_lo128, u_hi128, nib128, z128, ms128, mh128);
                    let g1 = gfm_extra_bits_128_avx2(
                        v1,
                        _mm_alignr_epi8::<1>(_mm_set1_epi8(b'a' as i8), v1),
                        at128,
                        tilde128,
                        w128,
                        col128,
                        sl128,
                    );
                    (
                        l0 | ((l1 >> shift) << 16),
                        s0 | ((s1 >> shift) << 16),
                        h0 | ((h1 >> shift) << 16),
                        g0 | ((g1 >> shift) << 16),
                    )
                }
            }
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

// =========================================================================
// classify_line_and_stop: AVX2 -> SSSE3 -> SSE2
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
    // SAFETY: `func` was chosen via runtime CPU feature detection.
    unsafe { func(bytes, out_line, out_stop) }
}

unsafe fn classify_line_and_stop_sse2(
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

    // SAFETY: SSE2 is baseline on x86-64.
    let (nl, cr, zero) = unsafe {
        (
            _mm_set1_epi8(b'\n' as i8),
            _mm_set1_epi8(b'\r' as i8),
            _mm_setzero_si128(),
        )
    };

    let src_base = bytes.as_ptr();
    let dst_line = out_line.as_mut_ptr();
    let dst_stop = out_stop.as_mut_ptr();

    for b in 0..full_blocks {
        // SAFETY: `b < full_blocks` guarantees `b * 64 + 64 <= len` and `b < out_*.len()`.
        unsafe {
            let p = src_base.add(b * 64);
            let v0 = load128_ptr(p);
            let v1 = load128_ptr(p.add(16));
            let v2 = load128_ptr(p.add(32));
            let v3 = load128_ptr(p.add(48));
            *dst_line.add(b) = line_end_bits_128(v0, nl, cr, zero)
                | (line_end_bits_128(v1, nl, cr, zero) << 16)
                | (line_end_bits_128(v2, nl, cr, zero) << 32)
                | (line_end_bits_128(v3, nl, cr, zero) << 48);
            *dst_stop.add(b) = line_stop_bits_sse2(v0)
                | (line_stop_bits_sse2(v1) << 16)
                | (line_stop_bits_sse2(v2) << 32)
                | (line_stop_bits_sse2(v3) << 48);
        }
    }

    if full_blocks < blocks {
        let rem = len - full_blocks * 64;
        let (l, s) = if len >= 64 {
            let shift = 64 - rem;
            // SAFETY: `len >= 64`.
            unsafe {
                let p = src_base.add(len - 64);
                let v0 = load128_ptr(p);
                let v1 = load128_ptr(p.add(16));
                let v2 = load128_ptr(p.add(32));
                let v3 = load128_ptr(p.add(48));
                let l = line_end_bits_128(v0, nl, cr, zero)
                    | (line_end_bits_128(v1, nl, cr, zero) << 16)
                    | (line_end_bits_128(v2, nl, cr, zero) << 32)
                    | (line_end_bits_128(v3, nl, cr, zero) << 48);
                let s = line_stop_bits_sse2(v0)
                    | (line_stop_bits_sse2(v1) << 16)
                    | (line_stop_bits_sse2(v2) << 32)
                    | (line_stop_bits_sse2(v3) << 48);
                (l >> shift, s >> shift)
            }
        } else if len >= 16 {
            let mut l = 0u64;
            let mut s = 0u64;
            let mut off = 0usize;
            while off + 16 <= len {
                // SAFETY: `off + 16 <= len`.
                let v = unsafe { load128_ptr(src_base.add(off)) };
                l |= line_end_bits_128(v, nl, cr, zero) << off;
                s |= line_stop_bits_sse2(v) << off;
                off += 16;
            }
            if off < len {
                let shift = 16 - (len - off);
                // SAFETY: `len >= 16`.
                let v = unsafe { load128_ptr(src_base.add(len - 16)) };
                l |= (line_end_bits_128(v, nl, cr, zero) >> shift) << off;
                s |= (line_stop_bits_sse2(v) >> shift) << off;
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

#[target_feature(enable = "ssse3")]
unsafe fn classify_line_and_stop_ssse3(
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

    #[allow(unused_unsafe)]
    // SAFETY: static tables are 16 bytes; SSE2 is baseline.
    let (stop_lo, stop_hi, nl, cr, zero, nibble) = unsafe {
        (
            load128_ptr(CM_LINE_STOP_SET.low.as_ptr()),
            load128_ptr(CM_LINE_STOP_SET.high.as_ptr()),
            _mm_set1_epi8(b'\n' as i8),
            _mm_set1_epi8(b'\r' as i8),
            _mm_setzero_si128(),
            _mm_set1_epi8(0x0F),
        )
    };

    let src_base = bytes.as_ptr();
    let dst_line = out_line.as_mut_ptr();
    let dst_stop = out_stop.as_mut_ptr();

    for b in 0..full_blocks {
        // SAFETY: `b < full_blocks` guarantees `b * 64 + 64 <= len` and `b < out_*.len()`.
        unsafe {
            let p = src_base.add(b * 64);
            let v0 = load128_ptr(p);
            let v1 = load128_ptr(p.add(16));
            let v2 = load128_ptr(p.add(32));
            let v3 = load128_ptr(p.add(48));
            *dst_line.add(b) = line_end_bits_128(v0, nl, cr, zero)
                | (line_end_bits_128(v1, nl, cr, zero) << 16)
                | (line_end_bits_128(v2, nl, cr, zero) << 32)
                | (line_end_bits_128(v3, nl, cr, zero) << 48);
            *dst_stop.add(b) = set_bits_128(v0, stop_lo, stop_hi, nibble, zero)
                | (set_bits_128(v1, stop_lo, stop_hi, nibble, zero) << 16)
                | (set_bits_128(v2, stop_lo, stop_hi, nibble, zero) << 32)
                | (set_bits_128(v3, stop_lo, stop_hi, nibble, zero) << 48);
        }
    }

    if full_blocks < blocks {
        let rem = len - full_blocks * 64;
        let (l, s) = if len >= 64 {
            let shift = 64 - rem;
            // SAFETY: `len >= 64` and caller promises SSSE3.
            unsafe {
                let p = src_base.add(len - 64);
                let v0 = load128_ptr(p);
                let v1 = load128_ptr(p.add(16));
                let v2 = load128_ptr(p.add(32));
                let v3 = load128_ptr(p.add(48));
                let l = line_end_bits_128(v0, nl, cr, zero)
                    | (line_end_bits_128(v1, nl, cr, zero) << 16)
                    | (line_end_bits_128(v2, nl, cr, zero) << 32)
                    | (line_end_bits_128(v3, nl, cr, zero) << 48);
                let s = set_bits_128(v0, stop_lo, stop_hi, nibble, zero)
                    | (set_bits_128(v1, stop_lo, stop_hi, nibble, zero) << 16)
                    | (set_bits_128(v2, stop_lo, stop_hi, nibble, zero) << 32)
                    | (set_bits_128(v3, stop_lo, stop_hi, nibble, zero) << 48);
                (l >> shift, s >> shift)
            }
        } else if len >= 16 {
            let mut l = 0u64;
            let mut s = 0u64;
            let mut off = 0usize;
            while off + 16 <= len {
                // SAFETY: `off + 16 <= len` and caller promises SSSE3.
                unsafe {
                    let v = load128_ptr(src_base.add(off));
                    l |= line_end_bits_128(v, nl, cr, zero) << off;
                    s |= set_bits_128(v, stop_lo, stop_hi, nibble, zero) << off;
                }
                off += 16;
            }
            if off < len {
                let shift = 16 - (len - off);
                // SAFETY: `len >= 16` and caller promises SSSE3.
                unsafe {
                    let v = load128_ptr(src_base.add(len - 16));
                    l |= (line_end_bits_128(v, nl, cr, zero) >> shift) << off;
                    s |= (set_bits_128(v, stop_lo, stop_hi, nibble, zero) >> shift) << off;
                }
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

#[target_feature(enable = "avx2")]
unsafe fn classify_line_and_stop_avx2(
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

    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let (stop_lo, stop_hi, nl, cr, zero, nibble) = unsafe {
        (
            broadcast_table_avx2(&CM_LINE_STOP_SET.low),
            broadcast_table_avx2(&CM_LINE_STOP_SET.high),
            _mm256_set1_epi8(b'\n' as i8),
            _mm256_set1_epi8(b'\r' as i8),
            _mm256_setzero_si256(),
            _mm256_set1_epi8(0x0F),
        )
    };

    let src_base = bytes.as_ptr();
    let dst_line = out_line.as_mut_ptr();
    let dst_stop = out_stop.as_mut_ptr();

    for b in 0..full_blocks {
        // SAFETY: `b < full_blocks` guarantees `b * 64 + 64 <= len` and `b < out_*.len()`.
        unsafe {
            let p = src_base.add(b * 64);
            let v0 = load256_ptr(p);
            let v1 = load256_ptr(p.add(32));
            *dst_line.add(b) =
                line_end_bits_256(v0, nl, cr, zero) | (line_end_bits_256(v1, nl, cr, zero) << 32);
            *dst_stop.add(b) = set_bits_256(v0, stop_lo, stop_hi, nibble, zero)
                | (set_bits_256(v1, stop_lo, stop_hi, nibble, zero) << 32);
        }
    }

    if full_blocks < blocks {
        let rem = len - full_blocks * 64;
        let (l, s) = if len >= 64 {
            let shift = 64 - rem;
            // SAFETY: `len >= 64` and caller promises AVX2.
            unsafe {
                let p = src_base.add(len - 64);
                let v0 = load256_ptr(p);
                let v1 = load256_ptr(p.add(32));
                let l = line_end_bits_256(v0, nl, cr, zero)
                    | (line_end_bits_256(v1, nl, cr, zero) << 32);
                let s = set_bits_256(v0, stop_lo, stop_hi, nibble, zero)
                    | (set_bits_256(v1, stop_lo, stop_hi, nibble, zero) << 32);
                (l >> shift, s >> shift)
            }
        } else if len >= 32 {
            let shift = 64 - len;
            // SAFETY: `32 <= len < 64` and caller promises AVX2.
            unsafe {
                let v0 = load256_ptr(src_base);
                let v1 = load256_ptr(src_base.add(len - 32));
                let l = line_end_bits_256(v0, nl, cr, zero)
                    | ((line_end_bits_256(v1, nl, cr, zero) >> shift) << 32);
                let s = set_bits_256(v0, stop_lo, stop_hi, nibble, zero)
                    | ((set_bits_256(v1, stop_lo, stop_hi, nibble, zero) >> shift) << 32);
                (l, s)
            }
        } else if len >= 16 {
            #[allow(unused_unsafe)]
            // SAFETY: `16 <= len < 32` and caller promises AVX2 (VEX-encoded 128-bit ops).
            unsafe {
                let slo128 = load128_ptr_avx2(CM_LINE_STOP_SET.low.as_ptr());
                let shi128 = load128_ptr_avx2(CM_LINE_STOP_SET.high.as_ptr());
                let nl128 = _mm_set1_epi8(b'\n' as i8);
                let cr128 = _mm_set1_epi8(b'\r' as i8);
                let z128 = _mm_setzero_si128();
                let nib128 = _mm_set1_epi8(0x0F);
                let v0 = load128_ptr_avx2(src_base);
                let l0 = line_end_bits_128_avx2(v0, nl128, cr128, z128);
                let s0 = set_bits_128_avx2(v0, slo128, shi128, nib128, z128);
                if len == 16 {
                    (l0, s0)
                } else {
                    let shift = 32 - len;
                    let v1 = load128_ptr_avx2(src_base.add(len - 16));
                    let l1 = line_end_bits_128_avx2(v1, nl128, cr128, z128);
                    let s1 = set_bits_128_avx2(v1, slo128, shi128, nib128, z128);
                    (l0 | ((l1 >> shift) << 16), s0 | ((s1 >> shift) << 16))
                }
            }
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
    // SAFETY: `func` was chosen via CPU feature detection; `bytes.len() >= 17`.
    unsafe { func(bytes, from) }
}

unsafe fn find_gfm_autolink_bigram_sse2(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    if from >= len || len - from < 2 {
        return len;
    }
    // SAFETY: SSE2 is baseline on x86-64.
    let (ch_w, ch_colon, ch_slash) = unsafe {
        (
            _mm_set1_epi8(b'w' as i8),
            _mm_set1_epi8(b':' as i8),
            _mm_set1_epi8(b'/' as i8),
        )
    };
    let src_base = bytes.as_ptr();
    let mut at = from;
    while len - at >= 17 {
        // SAFETY: `at + 17 <= len`.
        let hits = unsafe {
            let p = src_base.add(at);
            let v = load128_ptr(p);
            let v_next = load128_ptr(p.add(1));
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
        // SAFETY: `len >= 17`.
        let hits = unsafe {
            let p = src_base.add(tail);
            let v = load128_ptr(p);
            let v_next = load128_ptr(p.add(1));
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
    let src_base = bytes.as_ptr();
    if len < 33 {
        #[allow(unused_unsafe)]
        // SAFETY: caller promises AVX2.
        let (ch_w, ch_colon, ch_slash) = unsafe {
            (
                _mm_set1_epi8(b'w' as i8),
                _mm_set1_epi8(b':' as i8),
                _mm_set1_epi8(b'/' as i8),
            )
        };
        let mut at = from;
        while len - at >= 17 {
            #[allow(unused_unsafe)]
            // SAFETY: `at + 17 <= len` and caller promises AVX2.
            let hits = unsafe {
                let p = src_base.add(at);
                let v = load128_ptr_avx2(p);
                let v_next = load128_ptr_avx2(p.add(1));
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
            #[allow(unused_unsafe)]
            // SAFETY: `len >= 17` and caller promises AVX2.
            let hits = unsafe {
                let p = src_base.add(tail);
                let v = load128_ptr_avx2(p);
                let v_next = load128_ptr_avx2(p.add(1));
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
            let p = src_base.add(at);
            let v = load256_ptr(p);
            let v_next = load256_ptr(p.add(1));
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
        // SAFETY: `len >= 33` and caller promises AVX2.
        let hits = unsafe {
            let p = src_base.add(tail);
            let v = load256_ptr(p);
            let v_next = load256_ptr(p.add(1));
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
    // SAFETY: `func` was chosen via CPU feature detection.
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
    // SAFETY: `func` was chosen via CPU feature detection.
    unsafe { func(bytes, from) }
}

unsafe fn find_table_pipe_sse2(bytes: &[u8], from: usize) -> usize {
    let len = bytes.len();
    // SAFETY: SSE2 is baseline on x86-64.
    let (ch_pipe, ch_bs) = unsafe { (_mm_set1_epi8(b'|' as i8), _mm_set1_epi8(b'\\' as i8)) };
    let src_base = bytes.as_ptr();
    let mut at = from;
    let mut carry = 0u64;

    while len - at >= 16 {
        // SAFETY: `at + 16 <= len`.
        let (pipe, bs) = unsafe {
            let v = load128_ptr(src_base.add(at));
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
    let src_base = bytes.as_ptr();
    let mut at = from;
    let mut carry = 0u64;

    while len - at >= 64 {
        // SAFETY: `at + 64 <= len` and caller promises AVX2.
        let (pipe, bs) = unsafe {
            let p = src_base.add(at);
            let v0 = load256_ptr(p);
            let v1 = load256_ptr(p.add(32));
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
            let v = load256_ptr(src_base.add(at));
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
        // SAFETY: `at + 16 <= len` and caller promises AVX2.
        let (pipe, bs) = unsafe {
            let v = load128_ptr_avx2(src_base.add(at));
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
    // SAFETY: SSE2 is baseline on x86-64.
    let (ch_pipe, ch_bs, ch_nl) = unsafe {
        (
            _mm_set1_epi8(b'|' as i8),
            _mm_set1_epi8(b'\\' as i8),
            _mm_set1_epi8(b'\n' as i8),
        )
    };
    let src_base = bytes.as_ptr();
    let mut at = from;
    let mut carry = 0u64;
    let mut saw_escaped = false;

    while len - at >= 16 {
        // SAFETY: `at + 16 <= len`.
        let (pipe, bs, nl) = unsafe {
            let v = load128_ptr(src_base.add(at));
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
    let src_base = bytes.as_ptr();
    let mut at = from;
    let mut carry = 0u64;
    let mut saw_escaped = false;

    while len - at >= 64 {
        // SAFETY: `at + 64 <= len` and caller promises AVX2.
        let (pipe, bs, nl) = unsafe {
            let p = src_base.add(at);
            let v0 = load256_ptr(p);
            let v1 = load256_ptr(p.add(32));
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
            let v = load256_ptr(src_base.add(at));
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
        // SAFETY: `at + 16 <= len` and caller promises AVX2.
        let (pipe, bs, nl) = unsafe {
            let v = load128_ptr_avx2(src_base.add(at));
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
    // SAFETY: `func` was chosen via runtime CPU feature detection.
    unsafe { func(bytes, out) }
}

unsafe fn html_special_masks_sse2(bytes: &[u8], out: &mut [u64]) -> usize {
    let len = bytes.len();
    let blocks = len.div_ceil(64).min(out.len());
    if blocks == 0 {
        return 0;
    }
    let full_blocks = blocks.min(len / 64);

    // SAFETY: SSE2 is baseline on x86-64.
    let (mask_qamp, cmp_qamp, mask_ang, cmp_ang) = unsafe {
        (
            _mm_set1_epi8(!0x04u8 as i8),
            _mm_set1_epi8(b'"' as i8),
            _mm_set1_epi8(!0x02u8 as i8),
            _mm_set1_epi8(b'<' as i8),
        )
    };

    let src_base = bytes.as_ptr();
    let dst_base = out.as_mut_ptr();

    for b in 0..full_blocks {
        // SAFETY: `b < full_blocks` guarantees `b * 64 + 64 <= len` and `b < out.len()`.
        unsafe {
            let p = src_base.add(b * 64);
            *dst_base.add(b) =
                html_special_bits_128(load128_ptr(p), mask_qamp, cmp_qamp, mask_ang, cmp_ang)
                    | (html_special_bits_128(
                        load128_ptr(p.add(16)),
                        mask_qamp,
                        cmp_qamp,
                        mask_ang,
                        cmp_ang,
                    ) << 16)
                    | (html_special_bits_128(
                        load128_ptr(p.add(32)),
                        mask_qamp,
                        cmp_qamp,
                        mask_ang,
                        cmp_ang,
                    ) << 32)
                    | (html_special_bits_128(
                        load128_ptr(p.add(48)),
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
                let raw =
                    html_special_bits_128(load128_ptr(p), mask_qamp, cmp_qamp, mask_ang, cmp_ang)
                        | (html_special_bits_128(
                            load128_ptr(p.add(16)),
                            mask_qamp,
                            cmp_qamp,
                            mask_ang,
                            cmp_ang,
                        ) << 16)
                        | (html_special_bits_128(
                            load128_ptr(p.add(32)),
                            mask_qamp,
                            cmp_qamp,
                            mask_ang,
                            cmp_ang,
                        ) << 32)
                        | (html_special_bits_128(
                            load128_ptr(p.add(48)),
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
                let v = unsafe { load128_ptr(src_base.add(off)) };
                m |= html_special_bits_128(v, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << off;
                off += 16;
            }
            if off < len {
                let shift = 16 - (len - off);
                // SAFETY: `len >= 16`.
                let v = unsafe { load128_ptr(src_base.add(len - 16)) };
                m |= (html_special_bits_128(v, mask_qamp, cmp_qamp, mask_ang, cmp_ang) >> shift)
                    << off;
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

#[target_feature(enable = "avx2")]
unsafe fn html_special_masks_avx2(bytes: &[u8], out: &mut [u64]) -> usize {
    let len = bytes.len();
    let blocks = len.div_ceil(64).min(out.len());
    if blocks == 0 {
        return 0;
    }
    let full_blocks = blocks.min(len / 64);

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

    let src_base = bytes.as_ptr();
    let dst_base = out.as_mut_ptr();

    for b in 0..full_blocks {
        // SAFETY: `b < full_blocks` guarantees `b * 64 + 64 <= len` and `b < out.len()`.
        unsafe {
            let p = src_base.add(b * 64);
            *dst_base.add(b) =
                html_special_bits_256(load256_ptr(p), mask_qamp, cmp_qamp, mask_ang, cmp_ang)
                    | (html_special_bits_256(
                        load256_ptr(p.add(32)),
                        mask_qamp,
                        cmp_qamp,
                        mask_ang,
                        cmp_ang,
                    ) << 32);
        }
    }

    if full_blocks < blocks {
        let rem = len - full_blocks * 64;
        let mask = if len >= 64 {
            let shift = 64 - rem;
            // SAFETY: `len >= 64` and caller promises AVX2.
            unsafe {
                let p = src_base.add(len - 64);
                let raw =
                    html_special_bits_256(load256_ptr(p), mask_qamp, cmp_qamp, mask_ang, cmp_ang)
                        | (html_special_bits_256(
                            load256_ptr(p.add(32)),
                            mask_qamp,
                            cmp_qamp,
                            mask_ang,
                            cmp_ang,
                        ) << 32);
                raw >> shift
            }
        } else if len >= 32 {
            let shift = 64 - len;
            // SAFETY: `32 <= len < 64` and caller promises AVX2.
            unsafe {
                let m0 = html_special_bits_256(
                    load256_ptr(src_base),
                    mask_qamp,
                    cmp_qamp,
                    mask_ang,
                    cmp_ang,
                );
                let m1 = html_special_bits_256(
                    load256_ptr(src_base.add(len - 32)),
                    mask_qamp,
                    cmp_qamp,
                    mask_ang,
                    cmp_ang,
                );
                m0 | ((m1 >> shift) << 32)
            }
        } else if len >= 16 {
            #[allow(unused_unsafe)]
            // SAFETY: `16 <= len < 32` and caller promises AVX2 (VEX-encoded 128-bit ops).
            unsafe {
                let mq = _mm_set1_epi8(!0x04u8 as i8);
                let cq = _mm_set1_epi8(b'"' as i8);
                let ma = _mm_set1_epi8(!0x02u8 as i8);
                let ca = _mm_set1_epi8(b'<' as i8);
                let m0 = html_special_bits_128_avx2(load128_ptr_avx2(src_base), mq, cq, ma, ca);
                if len == 16 {
                    m0
                } else {
                    let shift = 32 - len;
                    let m1 = html_special_bits_128_avx2(
                        load128_ptr_avx2(src_base.add(len - 16)),
                        mq,
                        cq,
                        ma,
                        ca,
                    );
                    m0 | ((m1 >> shift) << 16)
                }
            }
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
    // SAFETY: `func` was chosen via runtime CPU feature detection.
    unsafe { func(bytes, out_unescaped_pipe, out_has_escaped) }
}

unsafe fn table_pipe_masks_sse2(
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

    // SAFETY: SSE2 is baseline on x86-64.
    let (ch_pipe, ch_bs) = unsafe { (_mm_set1_epi8(b'|' as i8), _mm_set1_epi8(b'\\' as i8)) };

    let src_base = bytes.as_ptr();
    let dst_base = out_unescaped_pipe.as_mut_ptr();
    let mut carry = 0u64;
    let mut any_escaped = 0u64;

    for b in 0..full_blocks {
        // SAFETY: `b < full_blocks` guarantees `b * 64 + 64 <= len` and `b < out.len()`.
        let (pipe, bs) = unsafe {
            let p = src_base.add(b * 64);
            let v0 = load128_ptr(p);
            let v1 = load128_ptr(p.add(16));
            let v2 = load128_ptr(p.add(32));
            let v3 = load128_ptr(p.add(48));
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
                let v0 = load128_ptr(p);
                let v1 = load128_ptr(p.add(16));
                let v2 = load128_ptr(p.add(32));
                let v3 = load128_ptr(p.add(48));
                let p_raw = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v0, ch_pipe)) as u16)
                    | (u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v1, ch_pipe)) as u16) << 16)
                    | (u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v2, ch_pipe)) as u16) << 32)
                    | (u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v3, ch_pipe)) as u16) << 48);
                let b_raw = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v0, ch_bs)) as u16)
                    | (u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v1, ch_bs)) as u16) << 16)
                    | (u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v2, ch_bs)) as u16) << 32)
                    | (u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v3, ch_bs)) as u16) << 48);
                (p_raw >> shift, b_raw >> shift)
            }
        } else if len >= 16 {
            let mut pipe = 0u64;
            let mut bs = 0u64;
            let mut off = 0usize;
            while off + 16 <= len {
                // SAFETY: `off + 16 <= len`.
                unsafe {
                    let v = load128_ptr(src_base.add(off));
                    pipe |= u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v, ch_pipe)) as u16) << off;
                    bs |= u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v, ch_bs)) as u16) << off;
                }
                off += 16;
            }
            if off < len {
                let shift = 16 - (len - off);
                // SAFETY: `len >= 16`.
                unsafe {
                    let v = load128_ptr(src_base.add(len - 16));
                    pipe |= (u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v, ch_pipe)) as u16)
                        >> shift)
                        << off;
                    bs |= (u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v, ch_bs)) as u16) >> shift)
                        << off;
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

#[target_feature(enable = "avx2")]
unsafe fn table_pipe_masks_avx2(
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

    #[allow(unused_unsafe)]
    // SAFETY: caller promises AVX2.
    let (ch_pipe, ch_bs) = unsafe { (_mm256_set1_epi8(b'|' as i8), _mm256_set1_epi8(b'\\' as i8)) };

    let src_base = bytes.as_ptr();
    let dst_base = out_unescaped_pipe.as_mut_ptr();
    let mut carry = 0u64;
    let mut any_escaped = 0u64;

    for b in 0..full_blocks {
        // SAFETY: `b < full_blocks` guarantees `b * 64 + 64 <= len` and `b < out.len()`.
        let (pipe, bs) = unsafe {
            let p = src_base.add(b * 64);
            let v0 = load256_ptr(p);
            let v1 = load256_ptr(p.add(32));
            let p0 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v0, ch_pipe)) as u32);
            let p1 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v1, ch_pipe)) as u32);
            let b0 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v0, ch_bs)) as u32);
            let b1 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v1, ch_bs)) as u32);
            (p0 | (p1 << 32), b0 | (b1 << 32))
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
            // SAFETY: `len >= 64` and caller promises AVX2.
            unsafe {
                let p = src_base.add(len - 64);
                let v0 = load256_ptr(p);
                let v1 = load256_ptr(p.add(32));
                let p_raw = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v0, ch_pipe)) as u32)
                    | (u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v1, ch_pipe)) as u32)
                        << 32);
                let b_raw = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v0, ch_bs)) as u32)
                    | (u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v1, ch_bs)) as u32) << 32);
                (p_raw >> shift, b_raw >> shift)
            }
        } else if len >= 32 {
            let shift = 64 - len;
            // SAFETY: `32 <= len < 64` and caller promises AVX2.
            unsafe {
                let v0 = load256_ptr(src_base);
                let v1 = load256_ptr(src_base.add(len - 32));
                let p0 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v0, ch_pipe)) as u32);
                let p1 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v1, ch_pipe)) as u32);
                let b0 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v0, ch_bs)) as u32);
                let b1 = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(v1, ch_bs)) as u32);
                (p0 | ((p1 >> shift) << 32), b0 | ((b1 >> shift) << 32))
            }
        } else if len >= 16 {
            #[allow(unused_unsafe)]
            // SAFETY: `16 <= len < 32` and caller promises AVX2 (VEX-encoded 128-bit ops).
            unsafe {
                let p128 = _mm_set1_epi8(b'|' as i8);
                let b128 = _mm_set1_epi8(b'\\' as i8);
                let v0 = load128_ptr_avx2(src_base);
                let mut pipe = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v0, p128)) as u16);
                let mut bs = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v0, b128)) as u16);
                if len > 16 {
                    let shift = 32 - len;
                    let v1 = load128_ptr_avx2(src_base.add(len - 16));
                    pipe |= (u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v1, p128)) as u16)
                        >> shift)
                        << 16;
                    bs |= (u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(v1, b128)) as u16) >> shift)
                        << 16;
                }
                (pipe, bs)
            }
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

// =========================================================================
// escape_html_into: AVX2 (2 × 32B) -> SSE2 (4 × 16B)
// =========================================================================

#[cfg(feature = "alloc")]
type EscapeHtmlFn = unsafe fn(&str, &mut alloc::string::String);

#[cfg(feature = "alloc")]
static ESCAPE_HTML_INTO: OnceLock<EscapeHtmlFn> = OnceLock::new();

#[cfg(feature = "alloc")]
#[inline]
pub(crate) fn escape_html_into(src: &str, out: &mut alloc::string::String) {
    let func = *ESCAPE_HTML_INTO.get_or_init(|| {
        if std::is_x86_feature_detected!("avx2") {
            escape_html_into_avx2
        } else {
            escape_html_into_sse2
        }
    });
    // SAFETY: `func` was chosen via runtime CPU feature detection.
    unsafe { func(src, out) }
}

#[cfg(feature = "alloc")]
unsafe fn escape_html_into_sse2(src: &str, out: &mut alloc::string::String) {
    use crate::escape::{BLOCK_SLACK, drain_block_64, drain_tail_exact, grow_utf8_safe};

    let bytes = src.as_bytes();
    let src_len = bytes.len();
    let src_base = bytes.as_ptr();

    // SAFETY: SSE2 is baseline on x86-64.
    let (mask_qamp, cmp_qamp, mask_ang, cmp_ang) = unsafe {
        (
            _mm_set1_epi8(!0x04u8 as i8),
            _mm_set1_epi8(b'"' as i8),
            _mm_set1_epi8(!0x02u8 as i8),
            _mm_set1_epi8(b'<' as i8),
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
            let v0 = load128_ptr(p);
            let v1 = load128_ptr(p.add(16));
            let v2 = load128_ptr(p.add(32));
            let v3 = load128_ptr(p.add(48));
            let mask = html_special_bits_128(v0, mask_qamp, cmp_qamp, mask_ang, cmp_ang)
                | (html_special_bits_128(v1, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 16)
                | (html_special_bits_128(v2, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 32)
                | (html_special_bits_128(v3, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 48);
            if mask == 0 {
                let d = dst_base.add(out_len);
                _mm_storeu_si128(d.cast(), v0);
                _mm_storeu_si128(d.add(16).cast(), v1);
                _mm_storeu_si128(d.add(32).cast(), v2);
                _mm_storeu_si128(d.add(48).cast(), v3);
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
                let raw =
                    html_special_bits_128(load128_ptr(p), mask_qamp, cmp_qamp, mask_ang, cmp_ang)
                        | (html_special_bits_128(
                            load128_ptr(p.add(16)),
                            mask_qamp,
                            cmp_qamp,
                            mask_ang,
                            cmp_ang,
                        ) << 16)
                        | (html_special_bits_128(
                            load128_ptr(p.add(32)),
                            mask_qamp,
                            cmp_qamp,
                            mask_ang,
                            cmp_ang,
                        ) << 32)
                        | (html_special_bits_128(
                            load128_ptr(p.add(48)),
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
                let v = unsafe { load128_ptr(src_base.add(off)) };
                m |= html_special_bits_128(v, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << off;
                off += 16;
            }
            if off < tail_len {
                let shift = 16 - (tail_len - off);
                // SAFETY: `tail_len >= 16`.
                let v = unsafe { load128_ptr(src_base.add(tail_len - 16)) };
                m |= (html_special_bits_128(v, mask_qamp, cmp_qamp, mask_ang, cmp_ang) >> shift)
                    << off;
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

#[cfg(feature = "alloc")]
#[target_feature(enable = "avx2")]
unsafe fn escape_html_into_avx2(src: &str, out: &mut alloc::string::String) {
    use crate::escape::{BLOCK_SLACK, drain_block_64, drain_tail_exact, grow_utf8_safe};

    let bytes = src.as_bytes();
    let src_len = bytes.len();
    let src_base = bytes.as_ptr();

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
        // SAFETY: `src_pos + 64 <= src_len`, `out_len + BLOCK_SLACK <= cap`, and caller promises AVX2.
        unsafe {
            let p = src_base.add(src_pos);
            let v0 = load256_ptr(p);
            let v1 = load256_ptr(p.add(32));
            let mask = html_special_bits_256(v0, mask_qamp, cmp_qamp, mask_ang, cmp_ang)
                | (html_special_bits_256(v1, mask_qamp, cmp_qamp, mask_ang, cmp_ang) << 32);
            if mask == 0 {
                let d = dst_base.add(out_len);
                _mm256_storeu_si256(d.cast(), v0);
                _mm256_storeu_si256(d.add(32).cast(), v1);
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
            // SAFETY: `src_len >= 64` and caller promises AVX2.
            unsafe {
                let p = src_base.add(src_len - 64);
                let raw =
                    html_special_bits_256(load256_ptr(p), mask_qamp, cmp_qamp, mask_ang, cmp_ang)
                        | (html_special_bits_256(
                            load256_ptr(p.add(32)),
                            mask_qamp,
                            cmp_qamp,
                            mask_ang,
                            cmp_ang,
                        ) << 32);
                raw >> shift
            }
        } else if tail_len >= 32 {
            let shift = 64 - tail_len;
            // SAFETY: `32 <= tail_len < 64` and caller promises AVX2.
            unsafe {
                let m0 = html_special_bits_256(
                    load256_ptr(src_base),
                    mask_qamp,
                    cmp_qamp,
                    mask_ang,
                    cmp_ang,
                );
                let m1 = html_special_bits_256(
                    load256_ptr(src_base.add(tail_len - 32)),
                    mask_qamp,
                    cmp_qamp,
                    mask_ang,
                    cmp_ang,
                );
                m0 | ((m1 >> shift) << 32)
            }
        } else if tail_len >= 16 {
            #[allow(unused_unsafe)]
            // SAFETY: `16 <= tail_len < 32` and caller promises AVX2 (VEX-encoded 128-bit ops).
            unsafe {
                let mq = _mm_set1_epi8(!0x04u8 as i8);
                let cq = _mm_set1_epi8(b'"' as i8);
                let ma = _mm_set1_epi8(!0x02u8 as i8);
                let ca = _mm_set1_epi8(b'<' as i8);
                let m0 = html_special_bits_128_avx2(load128_ptr_avx2(src_base), mq, cq, ma, ca);
                if tail_len == 16 {
                    m0
                } else {
                    let shift = 32 - tail_len;
                    let m1 = html_special_bits_128_avx2(
                        load128_ptr_avx2(src_base.add(tail_len - 16)),
                        mq,
                        cq,
                        ma,
                        ca,
                    );
                    m0 | ((m1 >> shift) << 16)
                }
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TileMaskMode, TileMasksMut};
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

        let mut sse2_cm = (
            vec![0u64; needed],
            vec![0u64; needed],
            vec![0u64; needed],
            vec![u64::MAX; needed],
        );
        let mut sse2_gfm = (
            vec![0u64; needed],
            vec![0u64; needed],
            vec![0u64; needed],
            vec![0u64; needed],
        );
        let mut sse2_l = vec![0u64; needed];
        let mut sse2_s = vec![0u64; needed];
        let mut sse2_html = vec![0u64; needed];
        let mut sse2_pipe = vec![0u64; needed];
        let mut sse2_esc = false;

        // SAFETY: SSE2 is guaranteed on x86-64.
        unsafe {
            assert_eq!(
                classify_tile_64_sse2(
                    &bytes,
                    &mut sse2_cm.0,
                    &mut sse2_cm.1,
                    &mut sse2_cm.2,
                    &mut sse2_cm.3,
                    false
                ),
                needed
            );
            assert_eq!(
                classify_tile_64_sse2(
                    &bytes,
                    &mut sse2_gfm.0,
                    &mut sse2_gfm.1,
                    &mut sse2_gfm.2,
                    &mut sse2_gfm.3,
                    true
                ),
                needed
            );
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

        let mut pub_cm = (
            vec![0u64; needed],
            vec![0u64; needed],
            vec![0u64; needed],
            vec![u64::MAX; needed],
        );
        let mut pub_gfm = (
            vec![0u64; needed],
            vec![0u64; needed],
            vec![0u64; needed],
            vec![0u64; needed],
        );
        let mut pub_l = vec![0u64; needed];
        let mut pub_s = vec![0u64; needed];
        let mut pub_html = vec![0u64; needed];
        let mut pub_pipe = vec![0u64; needed];
        let mut pub_esc = false;
        let mut out_cm =
            TileMasksMut::four_mask(&mut pub_cm.0, &mut pub_cm.1, &mut pub_cm.2, &mut pub_cm.3);
        let mut out_gfm = TileMasksMut::four_mask(
            &mut pub_gfm.0,
            &mut pub_gfm.1,
            &mut pub_gfm.2,
            &mut pub_gfm.3,
        );
        assert_eq!(
            crate::classify_tile_64(&bytes, &mut out_cm, TileMaskMode::FourMaskCm),
            needed
        );
        assert_eq!(
            crate::classify_tile_64(&bytes, &mut out_gfm, TileMaskMode::FourMaskGfm),
            needed
        );
        assert_eq!(
            crate::classify_line_and_stop(&bytes, &mut pub_l, &mut pub_s),
            needed
        );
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
            let mut ssse3_cm = (
                vec![0u64; needed],
                vec![0u64; needed],
                vec![0u64; needed],
                vec![u64::MAX; needed],
            );
            let mut ssse3_gfm = (
                vec![0u64; needed],
                vec![0u64; needed],
                vec![0u64; needed],
                vec![0u64; needed],
            );
            let mut ssse3_l = vec![0u64; needed];
            let mut ssse3_s = vec![0u64; needed];
            // SAFETY: SSSE3 was just detected at runtime.
            unsafe {
                assert_eq!(
                    classify_tile_64_ssse3(
                        &bytes,
                        &mut ssse3_cm.0,
                        &mut ssse3_cm.1,
                        &mut ssse3_cm.2,
                        &mut ssse3_cm.3,
                        false
                    ),
                    needed
                );
                assert_eq!(
                    classify_tile_64_ssse3(
                        &bytes,
                        &mut ssse3_gfm.0,
                        &mut ssse3_gfm.1,
                        &mut ssse3_gfm.2,
                        &mut ssse3_gfm.3,
                        true
                    ),
                    needed
                );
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
            let mut avx2_cm = (
                vec![0u64; needed],
                vec![0u64; needed],
                vec![0u64; needed],
                vec![u64::MAX; needed],
            );
            let mut avx2_gfm = (
                vec![0u64; needed],
                vec![0u64; needed],
                vec![0u64; needed],
                vec![0u64; needed],
            );
            let mut avx2_l = vec![0u64; needed];
            let mut avx2_s = vec![0u64; needed];
            let mut avx2_html = vec![0u64; needed];
            let mut avx2_pipe = vec![0u64; needed];
            let mut avx2_esc = false;
            // SAFETY: AVX2 was just detected at runtime.
            unsafe {
                assert_eq!(
                    classify_tile_64_avx2(
                        &bytes,
                        &mut avx2_cm.0,
                        &mut avx2_cm.1,
                        &mut avx2_cm.2,
                        &mut avx2_cm.3,
                        false
                    ),
                    needed
                );
                assert_eq!(
                    classify_tile_64_avx2(
                        &bytes,
                        &mut avx2_gfm.0,
                        &mut avx2_gfm.1,
                        &mut avx2_gfm.2,
                        &mut avx2_gfm.3,
                        true
                    ),
                    needed
                );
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

        #[cfg(feature = "alloc")]
        {
            let quotes67 = "\"".repeat(67);
            let mut seam = "\"".repeat(62);
            seam.push('😀');
            seam.push_str("\"&<>\"\"");
            for sample in [quotes67.as_str(), seam.as_str(), "plain <a & \"b\"> end"] {
                let mut want = alloc::string::String::new();
                crate::escape::escape_html_into_scalar(sample, &mut want);

                let mut got_sse2 = alloc::string::String::with_capacity(400);
                // SAFETY: SSE2 is guaranteed on x86-64.
                unsafe { escape_html_into_sse2(sample, &mut got_sse2) };
                assert_eq!(got_sse2, want);

                if std::is_x86_feature_detected!("avx2") {
                    let mut got_avx2 = alloc::string::String::with_capacity(400);
                    // SAFETY: AVX2 was just detected at runtime.
                    unsafe { escape_html_into_avx2(sample, &mut got_avx2) };
                    assert_eq!(got_avx2, want);
                }
            }
        }
    }
}
