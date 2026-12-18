//! Text a block gathers line by line (decision 0068).
//!
//! A paragraph, a code block and an HTML block build their text from
//! their lines. Most of the time those lines follow one another in the
//! source with nothing between them that the text leaves out, so the
//! text is a stretch of the source and needs no copy. [`Gathered`] keeps
//! it as that stretch while every appended piece is the source's next
//! bytes, and copies it out at the first piece that is not: a line
//! whose container prefix or indentation was stripped, a tab expanded
//! to spaces, a `\r\n` joined as `\n`. The content is the same either
//! way; only where it lives differs.
//!
//! Lines arrive by their source offsets, so whether one follows on is
//! a comparison of two numbers, and a text that stayed a stretch knows
//! where in the source it starts (decision 0077). The parser reads
//! that to map the text's bytes back to the source without a line by
//! line record.

use std::borrow::Cow;

/// The room a copied text keeps past a newline for the line that
/// follows it, so a short line appends without growing the copy.
const LINE_ROOM: usize = 64;

/// Text gathered from a block's lines, borrowed from the source while
/// it is a stretch of it.
#[derive(Debug)]
pub(crate) struct Gathered<'a> {
    text: Cow<'a, str>,
    /// Where a borrowed, non-empty text starts in the source. The
    /// parser appends source lines by their offsets, so whether a line
    /// follows the text is one comparison, not a look at its bytes.
    start: usize,
}

impl Default for Gathered<'_> {
    /// Empty and borrowed, so the first piece from the source is
    /// borrowed too (`Cow`'s own default is an owned empty string).
    fn default() -> Self {
        Gathered {
            text: Cow::Borrowed(""),
            start: 0,
        }
    }
}

impl<'a> Gathered<'a> {
    /// Where the text starts in the source, when it is a stretch of
    /// the source: borrowed and not empty.
    pub(crate) fn source_start(&self) -> Option<usize> {
        match &self.text {
            Cow::Borrowed(text) if !text.is_empty() => Some(self.start),
            _ => None,
        }
    }

    /// Whether the text is still a stretch of the source, or empty and
    /// free to become one.
    pub(crate) fn is_borrowed(&self) -> bool {
        matches!(self.text, Cow::Borrowed(_))
    }

    /// Appends the source's bytes `from..to`, a line's content. A
    /// borrowed text stays borrowed when it ends where the piece
    /// starts. Returns whether the text is still borrowed.
    pub(crate) fn push_source(&mut self, source: &'a str, from: usize, to: usize) -> bool {
        if from == to {
            return self.is_borrowed();
        }
        if let Cow::Borrowed(text) = &mut self.text {
            if text.is_empty() {
                if let Some(slice) = source.get(from..to) {
                    *text = slice;
                    self.start = from;
                    return true;
                }
            } else if self.start + text.len() == from {
                if let Some(longer) = source.get(self.start..to) {
                    *text = longer;
                    return true;
                }
            }
        }
        match source.get(from..to) {
            Some(piece) => self.owned(piece.len()).push_str(piece),
            None => {
                let piece = String::from_utf8_lossy(&source.as_bytes()[from..to]);
                self.owned(piece.len()).push_str(&piece);
            }
        }
        false
    }

    /// The text as an owned string with room for `extra` more bytes. A
    /// borrowed text is copied into a string sized for itself and those
    /// bytes, so the piece that ends the stretch, most often a block's
    /// second line, is appended without growing the copy again.
    fn owned(&mut self, extra: usize) -> &mut String {
        if let Cow::Borrowed(text) = self.text {
            let mut owned = String::with_capacity(text.len() + extra);
            owned.push_str(text);
            self.text = Cow::Owned(owned);
        }
        let owned = self.text.to_mut();
        owned.reserve(extra);
        owned
    }

    /// Appends the newline that ends a line whose content ended at
    /// source offset `at`. A borrowed text stays borrowed when it ends
    /// at `at`, or is empty, and the source has a `\n` there. Returns
    /// whether the text is still borrowed.
    pub(crate) fn push_newline(&mut self, source: &'a str, at: usize) -> bool {
        if let Cow::Borrowed(text) = &mut self.text {
            if source.as_bytes().get(at) == Some(&b'\n') {
                if text.is_empty() {
                    // A newline is one byte, so both ends are boundaries.
                    *text = &source[at..at + 1];
                    self.start = at;
                    return true;
                }
                if self.start + text.len() == at {
                    *text = &source[self.start..at + 1];
                    return true;
                }
            }
        }
        // A line follows the newline: room for a short one.
        self.owned(1 + LINE_ROOM).push('\n');
        false
    }

    /// Appends the newline that joins the text's last line to the
    /// next. A borrowed text stays borrowed when the source has a `\n`
    /// where it ends. Returns whether the text is still borrowed.
    pub(crate) fn push_join(&mut self, source: &'a str) -> bool {
        if let Cow::Borrowed(text) = &mut self.text {
            if !text.is_empty() {
                let end = self.start + text.len();
                if source.as_bytes().get(end) == Some(&b'\n') {
                    *text = &source[self.start..end + 1];
                    return true;
                }
            }
        }
        self.owned(1 + LINE_ROOM).push('\n');
        false
    }

    /// Appends a piece that is not the source's own bytes in place: a
    /// line rebuilt around an expanded tab or a replaced NUL. The text
    /// is a copy from here on.
    pub(crate) fn push_copied(&mut self, piece: &str) {
        self.owned(piece.len()).push_str(piece);
    }

    /// Appends one whole line and its `\n`, as a code block's or an
    /// HTML block's literal takes them: the source's `len` bytes at
    /// `from`, or `rebuilt` when the line's bytes are not the source's
    /// in place.
    pub(crate) fn push_line(
        &mut self,
        source: &'a str,
        from: usize,
        len: usize,
        rebuilt: Option<&str>,
    ) {
        match rebuilt {
            Some(piece) => {
                let owned = self.owned(piece.len() + 1 + LINE_ROOM);
                owned.push_str(piece);
                owned.push('\n');
            }
            None => {
                self.push_source(source, from, from + len);
                self.push_newline(source, from + len);
            }
        }
    }

    /// Takes the text, leaving the gatherer empty.
    pub(crate) fn take(&mut self) -> Cow<'a, str> {
        std::mem::replace(&mut self.text, Cow::Borrowed(""))
    }
}

impl std::ops::Deref for Gathered<'_> {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

/// Drops `text`'s first `len` bytes; a borrowed text stays borrowed.
pub(crate) fn drop_front(text: &mut Cow<'_, str>, len: usize) {
    match text {
        Cow::Borrowed(slice) => *slice = &slice[len..],
        Cow::Owned(owned) => {
            owned.drain(..len);
        }
    }
}

/// Shortens `text` to its first `len` bytes; a borrowed text stays
/// borrowed.
pub(crate) fn truncate(text: &mut Cow<'_, str>, len: usize) {
    match text {
        Cow::Borrowed(slice) => *slice = &slice[..len],
        Cow::Owned(owned) => owned.truncate(len),
    }
}

/// `text` as a slice of `source`, when it is one: the same address
/// range, found by position alone, so no bytes are compared.
pub(crate) fn within<'s>(text: &str, source: &'s str) -> Option<&'s str> {
    let at = (text.as_ptr() as usize).checked_sub(source.as_ptr() as usize)?;
    let slice = source.get(at..at.checked_add(text.len())?)?;
    (slice.as_ptr() == text.as_ptr()).then_some(slice)
}

/// `text` with the lifetime of `source`: borrowed when it is a slice of
/// `source`, copied otherwise.
pub(crate) fn rebase<'s>(text: Cow<'_, str>, source: &'s str) -> Cow<'s, str> {
    match within(&text, source) {
        Some(slice) => Cow::Borrowed(slice),
        None => Cow::Owned(text.into_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn following_lines_stay_borrowed() {
        let source = "one\ntwo\n  three\n";
        let mut text = Gathered::default();
        assert!(text.push_source(source, 0, 3));
        assert!(text.push_join(source));
        assert!(text.push_source(source, 4, 7));
        assert_eq!(text.source_start(), Some(0));
        let taken = text.take();
        assert!(matches!(taken, Cow::Borrowed("one\ntwo")));
        assert!(within(&taken, source).is_some());
    }

    #[test]
    fn a_skipped_prefix_copies_once() {
        let source = "one\n  two\n";
        let mut text = Gathered::default();
        assert!(text.push_source(source, 0, 3));
        assert!(text.push_join(source));
        // The next line's content starts past its indentation.
        assert!(!text.push_source(source, 6, 9));
        assert!(!text.is_borrowed());
        assert_eq!(text.source_start(), None);
        assert!(matches!(text.take(), Cow::Owned(ref owned) if owned == "one\ntwo"));
    }

    #[test]
    fn a_text_starting_anywhere_knows_its_start() {
        let source = "> one\n> two";
        let mut text = Gathered::default();
        assert_eq!(text.source_start(), None);
        // An empty piece leaves an empty text free to start later.
        assert!(text.push_source(source, 1, 1));
        assert_eq!(text.source_start(), None);
        assert!(text.push_source(source, 2, 5));
        assert_eq!(text.source_start(), Some(2));
        // A piece from further on does not follow on.
        let mut text = Gathered::default();
        assert!(text.push_source(source, 2, 4));
        assert!(!text.push_source(source, 8, 9));
        assert_eq!(&*text, "ont");
    }

    #[test]
    fn a_join_needs_the_sources_newline() {
        let source = "one\r\ntwo\rthree";
        let mut text = Gathered::default();
        assert!(text.push_source(source, 0, 3));
        // A carriage return is not the joining newline.
        assert!(!text.push_join(source));
        assert!(!text.push_source(source, 5, 8));
        assert!(matches!(text.take(), Cow::Owned(ref owned) if owned == "one\ntwo"));
        // Neither is the end of the source.
        let mut text = Gathered::default();
        assert!(text.push_source(source, 9, 14));
        assert!(!text.push_join(source));
        assert_eq!(&*text, "three\n");
    }

    #[test]
    fn line_ends_stay_borrowed_where_the_line_stopped() {
        let source = "one\n  \ntwo\r\n";
        // An empty text borrows a newline of its own.
        let mut text = Gathered::default();
        assert!(text.push_newline(source, 3));
        assert_eq!(text.source_start(), Some(3));
        assert!(matches!(text.take(), Cow::Borrowed("\n")));
        // A line end follows only the content that stopped at it.
        let mut text = Gathered::default();
        assert!(text.push_source(source, 0, 3));
        assert!(text.push_newline(source, 3));
        assert!(!text.push_newline(source, 6));
        assert!(matches!(text.take(), Cow::Owned(ref owned) if owned == "one\n\n"));
        let mut text = Gathered::default();
        assert!(text.push_source(source, 7, 10));
        assert!(!text.push_newline(source, 10));
        assert!(matches!(text.take(), Cow::Owned(ref owned) if owned == "two\n"));
    }

    #[test]
    fn a_rebuilt_piece_copies() {
        let source = "\tone";
        let mut text = Gathered::default();
        text.push_copied("  one");
        assert!(!text.is_borrowed());
        assert!(!text.push_source(source, 1, 4));
        assert!(matches!(text.take(), Cow::Owned(ref owned) if owned == "  oneone"));
        // Taking leaves the gatherer empty and free to borrow again.
        let mut text = Gathered::default();
        text.push_copied("x");
        let _ = text.take();
        assert!(text.is_borrowed());
        assert!(text.push_source(source, 1, 4));
    }

    #[test]
    fn a_piece_off_a_char_boundary_copies_lossily() {
        let source = "é!";
        let mut text = Gathered::default();
        assert!(!text.push_source(source, 1, 3));
        assert_eq!(&*text, "\u{fffd}!");
    }

    #[test]
    fn edits_keep_a_borrow() {
        let source = "[x]: /u\nrest";
        let mut text: Cow<'_, str> = Cow::Borrowed(source);
        drop_front(&mut text, 8);
        truncate(&mut text, 3);
        assert!(matches!(text, Cow::Borrowed("res")));
        let mut owned: Cow<'_, str> = Cow::Owned(source.to_owned());
        drop_front(&mut owned, 8);
        truncate(&mut owned, 3);
        assert_eq!(owned, "res");
        assert_eq!(within("elsewhere", source), None);
    }
}
