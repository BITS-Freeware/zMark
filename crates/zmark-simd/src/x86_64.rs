//! SSE2 on little-endian x86-64 (guarded by `target_feature = "sse2"`
//! and `target_endian = "little"` in `lib.rs`), and SSSE3, found at run
//! time, for sets.

use core::arch::x86_64::{
    __m128i, _mm_and_si128, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128,
    _mm_set1_epi8, _mm_setzero_si128, _mm_shuffle_epi8, _mm_srli_epi16,
};

/// Sixteen bytes of `bytes` from `at`, as a vector.
#[inline(always)]
fn load(bytes: &[u8], at: usize) -> __m128i {
    let window = &bytes[at..at + 16];
    // SAFETY: `window` is sixteen readable bytes, and an unaligned load
    // reads exactly those. SSE2 is part of every x86-64 processor.
    unsafe { _mm_loadu_si128(window.as_ptr().cast()) }
}

/// One bit for each lane of `v` that is `\n`, `\r` or zero.
#[inline(always)]
fn line_end_bits(v: __m128i) -> u64 {
    // SAFETY: SSE2 is part of every x86-64 processor.
    let lanes = unsafe {
        let newline = _mm_cmpeq_epi8(v, _mm_set1_epi8(b'\n' as i8));
        let carriage = _mm_cmpeq_epi8(v, _mm_set1_epi8(b'\r' as i8));
        let nul = _mm_cmpeq_epi8(v, _mm_setzero_si128());
        _mm_movemask_epi8(_mm_or_si128(_mm_or_si128(newline, carriage), nul))
    };
    u64::from(lanes as u16)
}

/// One bit for each lane of `v` that is `&`, `<`, `>` or `"`.
///
/// `"` and `&` differ in one bit, and so do `<` and `>`; with that bit
/// cleared, each pair is one comparison.
#[inline(always)]
fn html_special_bits(v: __m128i) -> u64 {
    // SAFETY: SSE2 is part of every x86-64 processor.
    let lanes = unsafe {
        let quote_or_amp = _mm_cmpeq_epi8(
            _mm_and_si128(v, _mm_set1_epi8(!0x04u8 as i8)),
            _mm_set1_epi8(b'"' as i8),
        );
        let angle = _mm_cmpeq_epi8(
            _mm_and_si128(v, _mm_set1_epi8(!0x02u8 as i8)),
            _mm_set1_epi8(b'<' as i8),
        );
        _mm_movemask_epi8(_mm_or_si128(quote_or_amp, angle))
    };
    u64::from(lanes as u16)
}

#[inline]
pub(crate) fn find_line_end(bytes: &[u8], from: usize) -> usize {
    crate::search!(bytes, from, 0, v => line_end_bits(load(bytes, v)))
}

#[inline]
pub(crate) fn find_html_special(bytes: &[u8], from: usize) -> usize {
    crate::search!(bytes, from, 0, v => html_special_bits(load(bytes, v)))
}

/// Whether the processor has SSSE3, which every x86-64 processor made
/// since 2011 has. The standard library asks the processor once and
/// keeps the answer.
#[inline]
pub(crate) fn has_ssse3() -> bool {
    std::is_x86_feature_detected!("ssse3")
}

/// One bit for each lane of `v` in the set whose tables are `low` and
/// `high` (see [`crate::ByteSet`]).
///
/// # Safety
///
/// The processor must have SSSE3.
#[inline]
#[target_feature(enable = "ssse3")]
unsafe fn set_bits(v: __m128i, low: __m128i, high: __m128i) -> u64 {
    // Older compilers count these calls as unsafe; newer ones see the
    // feature this function enables and do not.
    #[allow(unused_unsafe)]
    // SAFETY: the caller promises SSSE3, and SSE2 is part of every
    // x86-64 processor.
    let lanes = unsafe {
        let nibble = _mm_set1_epi8(0x0F);
        let by_low = _mm_shuffle_epi8(low, _mm_and_si128(v, nibble));
        let by_high = _mm_shuffle_epi8(high, _mm_and_si128(_mm_srli_epi16::<4>(v), nibble));
        let miss = _mm_cmpeq_epi8(_mm_and_si128(by_low, by_high), _mm_setzero_si128());
        !_mm_movemask_epi8(miss)
    };
    u64::from(lanes as u16)
}

/// [`crate::ByteSet::find`] for a set that fits its tables.
///
/// # Safety
///
/// The processor must have SSSE3, and `bytes` must be at least sixteen
/// bytes long.
#[inline]
#[target_feature(enable = "ssse3")]
pub(crate) unsafe fn find_in_set(
    low: &[u8; 16],
    high: &[u8; 16],
    bytes: &[u8],
    from: usize,
) -> usize {
    let (low, high) = (load(low, 0), load(high, 0));
    // SAFETY: the caller promises SSSE3.
    crate::search!(bytes, from, 0, v => unsafe { set_bits(load(bytes, v), low, high) })
}
