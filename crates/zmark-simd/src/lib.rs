//! Vector scans for zMark: the next line ending, the next byte HTML
//! text must escape, and the next byte of a set, sixteen bytes at a
//! time.
//!
//! The zMark core forbids `unsafe` code, and stable Rust still needs it
//! to load a vector or call a vector instruction. So the vector code
//! lives here, in an optional crate the core uses only when its `simd`
//! feature is on (decision 0087). Every function has the same answer as
//! a byte-at-a-time search, which is what the core does without this
//! crate and what this crate does where it has no vector code.
//!
//! - **x86-64 (little-endian, with SSE2):** SSE2 for line endings and
//!   HTML escapes; SSSE3, found at run time, for sets.
//! - **AArch64 (little-endian, with NEON):** NEON.
//! - **Everywhere else**, including WebAssembly, big-endian targets, or
//!   builds with SSE2/NEON disabled: a byte at a time.
//!
//! A search reads the slice sixteen bytes at a time from `from`; the
//! last, shorter piece is read as the slice's final sixteen bytes, with
//! the bytes before `from` left out. A slice shorter than sixteen bytes
//! is searched a byte at a time.
//!
//! ```
//! let text = b"one line\nanother";
//! assert_eq!(zmark_simd::find_line_end(text, 0), 8);
//! assert_eq!(zmark_simd::find_html_special(b"a <b> c", 0), 2);
//!
//! let mut table = [false; 256];
//! table[usize::from(b'*')] = true;
//! let set = zmark_simd::ByteSet::new(&table);
//! assert_eq!(set.find(b"plain *emphasis*", 0), 6);
//! ```

#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]

#[cfg(all(
    target_arch = "x86_64",
    target_feature = "sse2",
    target_endian = "little"
))]
extern crate std;

/// Searches `$bytes`, which is at least sixteen bytes long, sixteen
/// bytes at a time from `$from`. `$bits` gives, for the window that
/// starts at `$at`, `1 << $shift` bits for each byte of the window,
/// all set where the byte is a hit and clear where it is not.
#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
    )
))]
macro_rules! search {
    ($bytes:expr, $from:expr, $shift:expr, $at:ident => $bits:expr) => {{
        let len = $bytes.len();
        let from: usize = $from;
        'search: {
            let mut at = from;
            while at <= len - 16 {
                let $at = at;
                let hits: u64 = $bits;
                if hits != 0 {
                    break 'search at + (hits.trailing_zeros() >> $shift) as usize;
                }
                at += 16;
            }
            if at < len {
                // The last bytes, read as the slice's final sixteen, with
                // the ones before `at` shifted out.
                let $at = len - 16;
                let hits: u64 = $bits >> ((at - (len - 16)) << $shift);
                if hits != 0 {
                    break 'search at + (hits.trailing_zeros() >> $shift) as usize;
                }
            }
            len
        }
    }};
}
#[cfg(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
    )
))]
pub(crate) use search;

#[cfg(all(
    target_arch = "aarch64",
    target_feature = "neon",
    target_endian = "little"
))]
mod aarch64;
#[cfg(all(
    target_arch = "x86_64",
    target_feature = "sse2",
    target_endian = "little"
))]
mod x86_64;

/// Whether this target has vector searches: little-endian x86-64 with
/// SSE2 and little-endian AArch64 with NEON do. On any other target
/// every search here goes a byte at a time, and a caller with a faster
/// search of its own should keep using it.
pub const VECTORS: bool = cfg!(all(
    target_endian = "little",
    any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_feature = "neon"),
    )
));

/// The position of the first line ending or NUL at or after `from`:
/// the first `\n`, `\r` or zero byte, or `bytes.len()` when none is.
#[inline]
pub fn find_line_end(bytes: &[u8], from: usize) -> usize {
    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "sse2",
        target_endian = "little"
    ))]
    if bytes.len() >= 16 {
        return x86_64::find_line_end(bytes, from);
    }
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))]
    if bytes.len() >= 16 {
        return aarch64::find_line_end(bytes, from);
    }
    scalar(bytes, from, |byte| matches!(byte, b'\n' | b'\r' | 0))
}

/// The position of the first byte at or after `from` that HTML text
/// must escape (`&`, `<`, `>` or `"`), or `bytes.len()` when none is.
#[inline]
pub fn find_html_special(bytes: &[u8], from: usize) -> usize {
    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "sse2",
        target_endian = "little"
    ))]
    if bytes.len() >= 16 {
        return x86_64::find_html_special(bytes, from);
    }
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))]
    if bytes.len() >= 16 {
        return aarch64::find_html_special(bytes, from);
    }
    scalar(bytes, from, |byte| {
        matches!(byte, b'&' | b'<' | b'>' | b'"')
    })
}

/// A set of bytes, with the two sixteen-entry tables a vector lookup
/// reads.
///
/// A byte is split into its high and low four bits, and each half
/// picks an entry of its table; the byte is in the set when the two
/// entries share a bit. Each bit stands for one group of high halves
/// whose bytes have the same low halves, so eight bits cover any set
/// whose bytes fall into at most eight such groups. A set with more is
/// searched a byte at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteSet {
    /// Whether each byte is in the set.
    table: [bool; 256],
    /// For each low half, the groups whose bytes have it.
    low: [u8; 16],
    /// For each high half, its group's bit, or zero.
    high: [u8; 16],
    /// Whether the set fits the tables.
    fits: bool,
}

impl ByteSet {
    /// The set of the bytes `table` marks.
    pub const fn new(table: &[bool; 256]) -> Self {
        // For each high half, the low halves of the set's bytes.
        let mut rows = [0u16; 16];
        let mut byte = 0;
        while byte < 256 {
            if table[byte] {
                rows[byte >> 4] |= 1 << (byte & 15);
            }
            byte += 1;
        }
        let mut groups = [0u16; 8];
        let mut count = 0;
        let mut low = [0u8; 16];
        let mut high = [0u8; 16];
        let mut fits = true;
        let mut half = 0;
        while half < 16 {
            let row = rows[half];
            if row != 0 {
                let mut group = 0;
                while group < count && groups[group] != row {
                    group += 1;
                }
                if group == count {
                    if count == groups.len() {
                        fits = false;
                        break;
                    }
                    groups[count] = row;
                    count += 1;
                }
                high[half] = 1 << group;
                let mut lo = 0;
                while lo < 16 {
                    if row & (1 << lo) != 0 {
                        low[lo] |= 1 << group;
                    }
                    lo += 1;
                }
            }
            half += 1;
        }
        if !fits {
            low = [0; 16];
            high = [0; 16];
        }
        ByteSet {
            table: *table,
            low,
            high,
            fits,
        }
    }

    /// Whether `byte` is in the set.
    #[inline]
    pub const fn contains(&self, byte: u8) -> bool {
        self.table[byte as usize]
    }

    /// The position of the first byte at or after `from` that is in the
    /// set, or `bytes.len()` when none is.
    #[inline]
    pub fn find(&self, bytes: &[u8], from: usize) -> usize {
        #[cfg(all(
            target_arch = "x86_64",
            target_feature = "sse2",
            target_endian = "little"
        ))]
        if self.fits && bytes.len() >= 16 && x86_64::has_ssse3() {
            // SAFETY: the processor has SSSE3, as just checked.
            return unsafe { x86_64::find_in_set(&self.low, &self.high, bytes, from) };
        }
        #[cfg(all(
            target_arch = "aarch64",
            target_feature = "neon",
            target_endian = "little"
        ))]
        if self.fits && bytes.len() >= 16 {
            return aarch64::find_in_set(&self.low, &self.high, bytes, from);
        }
        scalar(bytes, from, |byte| self.table[usize::from(byte)])
    }
}

/// The byte-at-a-time search every vector search must agree with.
#[inline]
fn scalar(bytes: &[u8], from: usize, hit: impl Fn(u8) -> bool) -> usize {
    match bytes.get(from..) {
        Some(rest) => rest
            .iter()
            .position(|&byte| hit(byte))
            .map_or(bytes.len(), |at| from + at),
        None => bytes.len(),
    }
}
