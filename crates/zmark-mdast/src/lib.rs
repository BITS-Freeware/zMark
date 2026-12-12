//! The mdast export: a zMark document as the tree shape the reference
//! JavaScript implementation (`mdast-util-from-markdown`, the parser behind
//! remark) produces for the same source.
//!
//! The export is pure tree-in, tree-out: it reads a source string and its
//! parsed [`zmark_core::Document`] and builds mdast-shaped nodes with
//! `position` points mapped from the source bytes through a line index.
//! Nothing here parses; nothing here does I/O. The tests compare the
//! serialized trees byte for byte against the reference implementation's
//! trees for every CommonMark spec example and a set of focused probes.
//!
//! The reference behaviors that the zMark tree alone does not show — the
//! merged text runs across soft line breaks, the `spread` flags, the
//! `code` value's trailing newline, the definition and reference node
//! shapes — are derived here from the tree and the source, and each is
//! pinned by a fixture or a unit test.
//!
//! Extension nodes export as remark's nodes where remark has a utility
//! for them (tables, strikethrough, task items, footnotes, front matter
//! and math), and otherwise as nodes whose `data` names the HTML zMark
//! renders (decision 0055). The fixtures compare the GFM, footnotes,
//! front matter and math spec files with remark's trees, and
//! `tests/differences.json` lists every case that differs, with a
//! label and a reason.

mod json;
#[doc(hidden)]
pub mod json_writer;
pub mod nodes;
mod render;

pub use json::{Json, Number};
pub use nodes::Mdast;
pub use render::{to_json, to_mdast};

/// A `position` point as mdast serializes it: 1-based `line`, 1-based
/// `column` counted in UTF-16 code units since the line start, and the
/// 0-based `offset` in UTF-16 code units into the whole source.
///
/// The reference implementation sees the source as a JavaScript string, so
/// offsets and columns count UTF-16 code units: one for a BMP character,
/// two for a surrogate pair. Tabs are one column; they are not expanded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Point {
    /// The 1-based line number.
    pub line: u32,
    /// The 1-based column in UTF-16 code units.
    pub column: u32,
    /// The 0-based offset in UTF-16 code units.
    pub offset: u32,
}

/// A `position` object: the `start` and `end` points of a node's source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Position {
    /// Where the node starts, at its first source character.
    pub start: Point,
    /// Where the node ends, one past its last source character.
    pub end: Point,
}

/// Maps byte offsets in one source to [`Point`]s.
///
/// Lines are separated by the spec's line endings: `\n`, `\r\n` or a lone
/// `\r`. The index records where each line starts in bytes and in UTF-16
/// code units, plus the UTF-16 offset at every 64th byte (a checkpoint), so
/// a point is a binary search plus a scan of at most one checkpoint's
/// stretch. Scanning from the line's start instead made a long line
/// with many nodes quadratic.
pub struct LineIndex {
    /// The byte offset where each line starts; `starts[0]` is 0. A source
    /// ending with a line ending records the empty final line's start.
    starts: Vec<usize>,
    /// The UTF-16 offset where each line starts, parallel to `starts`.
    utf16_starts: Vec<u32>,
    /// The UTF-16 offset of the character boundary at or before each
    /// multiple of [`CHECKPOINT`] bytes.
    checkpoints: Vec<u32>,
}

/// The stretch of source, in bytes, between two UTF-16 checkpoints.
const CHECKPOINT: usize = 64;

/// The character boundary at or before byte `at`.
/// `at`, taken back to the source's end and then to the start of the
/// character it falls inside.
pub(crate) fn clamp_to_boundary(src: &str, at: usize) -> usize {
    floor_boundary(src, at.min(src.len()))
}

fn floor_boundary(src: &str, mut at: usize) -> usize {
    while !src.is_char_boundary(at) {
        at -= 1;
    }
    at
}

impl LineIndex {
    /// Indexes `src`.
    #[must_use]
    pub fn new(src: &str) -> Self {
        let bytes = src.as_bytes();
        let mut starts = vec![0usize];
        let mut utf16_starts = vec![0u32];
        let mut utf16 = 0u32;
        let mut i = 0usize;
        while i < bytes.len() {
            let byte = bytes[i];
            if byte == b'\n' {
                i += 1;
                utf16 += 1;
            } else if byte == b'\r' {
                let steps = if bytes.get(i + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
                i += steps;
                utf16 += steps as u32;
            } else {
                // One UTF-16 code unit per BMP character, two per
                // surrogate pair; the chunk to the next line ending is
                // valid UTF-8, so char boundaries are intact.
                let line_end = bytes[i..]
                    .iter()
                    .position(|b| matches!(b, b'\n' | b'\r'))
                    .map_or(bytes.len(), |at| i + at);
                utf16 += src[i..line_end].chars().map(char::len_utf16).sum::<usize>() as u32;
                i = line_end;
                continue;
            }
            starts.push(i);
            utf16_starts.push(utf16);
        }
        let mut checkpoints = Vec::with_capacity(bytes.len() / CHECKPOINT + 1);
        let mut boundary = 0usize;
        let mut units = 0u32;
        for block in 0..=bytes.len() / CHECKPOINT {
            let next = floor_boundary(src, block * CHECKPOINT);
            units += utf16_len(&src[boundary..next]);
            boundary = next;
            checkpoints.push(units);
        }
        LineIndex {
            starts,
            utf16_starts,
            checkpoints,
        }
    }

    /// The point for the byte offset `at`. An offset past the source's
    /// end is taken at the end, and one inside a character at the
    /// character's start: the parser keeps every span on character
    /// boundaries, but an extension can set any span it likes, and an
    /// export must not panic on it.
    #[must_use]
    pub fn point(&self, src: &str, at: usize) -> Point {
        let at = clamp_to_boundary(src, at);
        let line = match self.starts.binary_search(&at) {
            Ok(found) => found,
            Err(insert) => insert - 1,
        };
        let block = at / CHECKPOINT;
        let absolute =
            self.checkpoints[block] + utf16_len(&src[floor_boundary(src, block * CHECKPOINT)..at]);
        let column_units = absolute - self.utf16_starts[line];
        // The reference drops a leading byte order mark before it counts
        // anything, so points past one sit one code unit earlier.
        let bom = u32::from(src.starts_with('\u{feff}') && at >= '\u{feff}'.len_utf8());
        Point {
            line: line as u32 + 1,
            column: column_units + 1 - if line == 0 { bom } else { 0 },
            offset: self.utf16_starts[line] + column_units - bom,
        }
    }

    /// The index of the line whose start is the greatest one at or before
    /// `at`.
    pub(crate) fn line_containing(&self, at: usize) -> usize {
        match self.starts.binary_search(&at) {
            Ok(found) => found,
            Err(insert) => insert - 1,
        }
    }

    /// The byte offset where line `index` starts.
    pub(crate) fn line_start(&self, index: usize) -> usize {
        self.starts[index]
    }

    /// How many lines the index holds.
    pub(crate) fn line_count(&self) -> usize {
        self.starts.len()
    }
}

/// The UTF-16 code-unit length of a string slice.
fn utf16_len(s: &str) -> u32 {
    s.chars().map(char::len_utf16).sum::<usize>() as u32
}

/// The `position` for the byte span `[start, end)` of `src`.
pub(crate) fn position_for(src: &str, lines: &LineIndex, start: usize, end: usize) -> Position {
    Position {
        start: lines.point(src, start),
        end: lines.point(src, end),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The point by the definition: count the line's UTF-16 units from
    /// its start, the way the index did before its checkpoints.
    fn naive(src: &str, at: usize) -> Point {
        let mut line_start = 0usize;
        let mut line = 1u32;
        let bytes = src.as_bytes();
        let mut i = 0usize;
        while i < at {
            match bytes[i] {
                b'\n' => {
                    line += 1;
                    line_start = i + 1;
                }
                b'\r' if bytes.get(i + 1) != Some(&b'\n') => {
                    line += 1;
                    line_start = i + 1;
                }
                _ => {}
            }
            i += 1;
        }
        let bom = u32::from(src.starts_with('\u{feff}') && at >= 3);
        let column = utf16_len(&src[line_start..at]);
        Point {
            line,
            column: column + 1 - if line == 1 { bom } else { 0 },
            offset: utf16_len(&src[..at]) - bom,
        }
    }

    #[test]
    fn points_match_the_definition_at_every_boundary() {
        let line = "plain ascii é 中文 😀 and more text to cross checkpoints, ".repeat(5);
        for src in [
            line.clone(),
            format!("{line}\n{line}\r\n{line}\r{line}"),
            format!("\u{feff}{line}\n{line}"),
            "😀".repeat(100),
            String::new(),
        ] {
            let index = LineIndex::new(&src);
            for at in (0..=src.len()).filter(|at| src.is_char_boundary(*at)) {
                assert_eq!(index.point(&src, at), naive(&src, at), "at {at} in {src:?}");
            }
        }
    }

    #[test]
    fn points_off_the_boundaries_are_taken_back_to_one() {
        let src = "a\u{e9}b\n\u{1f600}\n";
        let index = LineIndex::new(src);
        // Inside `é` (bytes 1..3) and inside the emoji (bytes 5..9).
        assert_eq!(index.point(src, 2), naive(src, 1));
        assert_eq!(index.point(src, 7), naive(src, 5));
        // Past the end.
        assert_eq!(index.point(src, src.len() + 5), naive(src, src.len()));
    }
}
