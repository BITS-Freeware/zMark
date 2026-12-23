//! A cursor over one line with tab-aware virtual columns.
//!
//! Tabs advance to the next multiple of four columns. When only part of a
//! tab's columns are consumed (for example, one column after a `>` marker),
//! the cursor stays on the tab byte and records how many columns of it
//! remain; those become spaces when the line's content is taken.

use std::cell::Cell;

/// A cursor over a line of source text.
#[derive(Debug, Clone)]
pub(crate) struct Cursor<'t> {
    /// The line's bytes, without its line ending.
    line: &'t [u8],
    /// The byte position within the line.
    pos: usize,
    /// The virtual column at `pos`, with tabs expanded to tab stops of four.
    col: usize,
    /// Columns still to be consumed of the tab at `pos`, when `pos` sits on a
    /// partially consumed tab. Zero when `pos` is not on a tab or the tab was
    /// not partially consumed.
    partial_tab: usize,
    /// The last whitespace run [`find_nonspace`](Self::find_nonspace)
    /// crossed: where it started, and the position and column of the
    /// byte after it. Every container on a line asks for the next
    /// non-space byte; without this, deep indentation is scanned once
    /// per container, which is quadratic in the depth on every line.
    nonspace: Cell<Option<(usize, usize, usize)>>,
}

impl<'t> Cursor<'t> {
    /// Creates a cursor at the start of `line`.
    pub(crate) fn new(line: &'t [u8]) -> Self {
        Cursor {
            line,
            pos: 0,
            col: 0,
            partial_tab: 0,
            nonspace: Cell::new(None),
        }
    }

    /// The next byte, without advancing.
    pub(crate) fn peek(&self) -> Option<u8> {
        self.line.get(self.pos).copied()
    }

    /// The byte `n` positions ahead, without advancing.
    pub(crate) fn peek_at(&self, n: usize) -> Option<u8> {
        self.line.get(self.pos + n).copied()
    }

    /// Whether the cursor is at the end of the line.
    pub(crate) fn at_end(&self) -> bool {
        self.pos >= self.line.len()
    }

    /// The current byte position within the line.
    pub(super) fn pos(&self) -> usize {
        self.pos
    }

    /// The current virtual column.
    pub(crate) fn col(&self) -> usize {
        self.col
    }

    /// Advances one byte. A tab advances to the next tab stop of four.
    pub(super) fn bump(&mut self) {
        if self.pos >= self.line.len() {
            return;
        }
        if self.line[self.pos] == b'\t' {
            self.col = (self.col / 4 + 1) * 4;
        } else {
            self.col += 1;
        }
        self.pos += 1;
        self.partial_tab = 0;
    }

    /// Skips spaces and tabs.
    pub(super) fn skip_spaces(&mut self) {
        while matches!(self.peek(), Some(b' ') | Some(b'\t')) {
            self.bump();
        }
    }

    /// The position and virtual column of the next byte that is not a space
    /// or tab, counting from the cursor.
    pub(crate) fn find_nonspace(&self) -> (usize, usize) {
        // Anywhere inside a run already crossed, the answer is the same:
        // the bytes up to its end are spaces and tabs, and the column
        // after them is the natural one, whatever part of a tab the
        // cursor stands in.
        if let Some((start, pos, col)) = self.nonspace.get() {
            if start <= self.pos && self.pos < pos {
                return (pos, col);
            }
        }
        let mut pos = self.pos;
        let mut col = self.col;
        while let Some(&b) = self.line.get(pos) {
            if b == b'\t' {
                col = (col / 4 + 1) * 4;
            } else if b == b' ' {
                col += 1;
            } else {
                break;
            }
            pos += 1;
        }
        if pos > self.pos {
            self.nonspace.set(Some((self.pos, pos, col)));
        }
        (pos, col)
    }

    /// Whether only spaces and tabs remain from the cursor.
    pub(super) fn blank_from_here(&self) -> bool {
        let (pos, _) = self.find_nonspace();
        pos >= self.line.len()
    }

    /// Advances exactly `n` virtual columns.
    ///
    /// Returns false if the line ends first. When the advance lands inside a
    /// tab, the cursor stays on the tab byte and records the remaining
    /// columns, which the content-taking methods turn into spaces.
    pub(crate) fn advance_cols(&mut self, n: usize) -> bool {
        let mut left = n;
        while left > 0 {
            let Some(&b) = self.line.get(self.pos) else {
                return false;
            };
            if b == b'\t' {
                let chars_to_tab = 4 - self.col % 4;
                if chars_to_tab > left {
                    self.col += left;
                    self.partial_tab = chars_to_tab - left;
                    return true;
                }
                self.col += chars_to_tab;
                self.pos += 1;
                left -= chars_to_tab;
                self.partial_tab = 0;
            } else {
                self.pos += 1;
                self.col += 1;
                left -= 1;
                self.partial_tab = 0;
                // A character is one column, however many bytes it
                // takes: the cursor never stops inside one.
                self.finish_char();
            }
        }
        true
    }

    /// Steps over the continuation bytes of a UTF-8 character the
    /// cursor stands inside, without counting a column for them, so a
    /// count a hook gave in bytes or columns never leaves the cursor
    /// inside a character. Every position past the cursor is then a
    /// boundary of the line, and the line maps back to the source one
    /// character at a time.
    pub(crate) fn finish_char(&mut self) {
        while self.line.get(self.pos).is_some_and(|&b| b & 0xC0 == 0x80) {
            self.pos += 1;
        }
    }

    /// Moves the cursor to the first non-space byte from here.
    pub(crate) fn skip_to_content(&mut self) {
        let (pos, col) = self.find_nonspace();
        self.pos = pos;
        self.col = col;
        self.partial_tab = 0;
    }

    /// Advances `n` bytes, tracking the column the way
    /// [`advance_cols`](Self::advance_cols) does; a tab inside the run
    /// moves to the tab's own column end. Used by hooks that matched a
    /// marker by byte length.
    pub(crate) fn advance_bytes(&mut self, n: usize) {
        for _ in 0..n {
            if self.at_end() {
                return;
            }
            if self.line[self.pos] == b'\t' {
                let chars_to_tab = 4 - self.col % 4;
                self.col += chars_to_tab;
                self.pos += 1;
                self.partial_tab = 0;
            } else {
                // A character is one column here too: its first byte
                // counts, and the bytes that continue it do not.
                self.col += usize::from(self.line[self.pos] & 0xC0 != 0x80);
                self.pos += 1;
            }
        }
        self.finish_char();
    }

    /// The line's bytes, without its line ending.
    pub(crate) fn line(&self) -> &'t [u8] {
        self.line
    }

    /// The number of bytes left from the cursor to the line's end.
    pub(crate) fn rest_len(&self) -> usize {
        self.line.len() - self.pos
    }

    /// Whether the rest of the line is a plain slice of the line's bytes.
    /// A partially consumed tab makes `rest` synthesize its bytes instead,
    /// so source offsets no longer describe it.
    pub(super) fn rest_is_slice(&self) -> bool {
        self.partial_tab == 0
    }

    /// How many columns of a partially consumed tab remain, and thus how
    /// many spaces the rest of the line is prefixed with.
    pub(super) fn partial_tab(&self) -> usize {
        self.partial_tab
    }

    /// Moves the cursor to byte `pos` at virtual column `col`, clearing any
    /// partially consumed tab.
    pub(super) fn set_pos_col(&mut self, pos: usize, col: usize) {
        self.pos = pos;
        self.col = col;
        self.partial_tab = 0;
    }

    /// Advances `n` bytes, tabs expanding to tab stops of four, and
    /// stops at the end of the line. The count can come from a host
    /// (up to `u32::MAX`), so the walk is bounded by the line, not by
    /// the count.
    pub(super) fn bump_n(&mut self, n: usize) {
        for _ in 0..n.min(self.line.len().saturating_sub(self.pos)) {
            self.bump();
        }
    }

    /// Advances to the end of the line. Without a tab in the rest of
    /// the line, the column moves on by its length in one step.
    pub(super) fn bump_all(&mut self) {
        let rest = self.line.get(self.pos..).unwrap_or_default();
        if rest.contains(&b'\t') {
            while !self.at_end() {
                self.bump();
            }
        } else if !rest.is_empty() {
            self.col += rest.len();
            self.pos = self.line.len();
            self.partial_tab = 0;
        }
    }

    /// Consumes only spaces and tabs, up to `n` virtual columns, leaving the
    /// cursor on the first other byte. Used to strip a block's fixed
    /// indentation from content lines without eating content.
    pub(super) fn skip_up_to_cols(&mut self, n: usize) {
        let mut left = n;
        while left > 0 {
            match self.peek() {
                Some(b' ') => {
                    self.bump();
                    left -= 1;
                }
                Some(b'\t') => {
                    let to_tab = 4 - self.col % 4;
                    if to_tab > left {
                        self.advance_cols(left);
                        left = 0;
                    } else {
                        self.bump();
                        left -= to_tab;
                    }
                }
                _ => break,
            }
        }
    }

    /// The rest of the line from the cursor, with a partially consumed tab
    /// at the cursor turned into its remaining columns of spaces.
    pub(super) fn rest(&self) -> Vec<u8> {
        if self.partial_tab > 0 {
            let mut out = Vec::with_capacity(self.line.len() - self.pos + self.partial_tab);
            out.extend(std::iter::repeat_n(b' ', self.partial_tab));
            out.extend_from_slice(&self.line[self.pos + 1..]);
            out
        } else {
            self.line[self.pos..].to_vec()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Cursor;

    #[test]
    fn advancing_bytes_ends_at_the_columns_of_the_text_before_it() {
        for line in ["a\tb\t\tc", "\t\ta", " \té\té\t", "é€\t𝄞a", "a", ""] {
            for start in 0..12 {
                for bytes in 1..=line.len() + 2 {
                    let mut cursor = Cursor::new(line.as_bytes());
                    // Within the line, and maybe inside a tab.
                    cursor.advance_cols(start);
                    let mut end = (cursor.pos() + bytes).min(line.len());
                    while !line.is_char_boundary(end) {
                        end += 1;
                    }
                    let column = line[..end].chars().fold(0, |column, c| match c {
                        '\t' => (column / 4 + 1) * 4,
                        _ => column + 1,
                    });
                    cursor.advance_bytes(bytes);
                    assert_eq!(
                        (cursor.pos(), cursor.partial_tab),
                        (end, 0),
                        "{line:?} from column {start}, {bytes} bytes on"
                    );
                    if !line.is_empty() {
                        assert_eq!(cursor.col(), column, "{line:?}, {start}, {bytes}");
                    }
                }
            }
        }
    }

    #[test]
    fn bump_all_ends_where_bumping_each_byte_ends() {
        let lines: [&[u8]; 6] = [b"", b"abc", b"a\tb", b"\t\tx", b"  \t", b"x y z\t"];
        for line in lines {
            for start in 0..=line.len() {
                // From a partly consumed tab as well as from a byte.
                for cols in [0, 1] {
                    let mut one = Cursor::new(line);
                    one.bump_n(start);
                    one.advance_cols(cols);
                    let mut each = Cursor::new(line);
                    each.bump_n(start);
                    each.advance_cols(cols);
                    one.bump_all();
                    while !each.at_end() {
                        each.bump();
                    }
                    assert_eq!(
                        (one.pos(), one.col(), one.partial_tab),
                        (each.pos(), each.col(), each.partial_tab),
                        "{line:?} from {start}, {cols} columns on"
                    );
                }
            }
        }
    }
}
