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

use std::borrow::Cow;

/// Text gathered from a block's lines, borrowed from the source while
/// it is a stretch of it.
#[derive(Debug)]
pub(crate) struct Gathered<'a>(Cow<'a, str>);

impl Default for Gathered<'_> {
    /// Empty and borrowed, so the first piece from the source is
    /// borrowed too (`Cow`'s own default is an owned empty string).
    fn default() -> Self {
        Gathered(Cow::Borrowed(""))
    }
}

impl<'a> Gathered<'a> {
    /// Text starting as `piece`.
    pub(crate) fn from_piece(source: &'a str, piece: &str) -> Self {
        let mut text = Gathered::default();
        text.push_str(source, piece);
        text
    }

    /// Appends `piece`. A borrowed text stays borrowed when the source's
    /// bytes after it are `piece`'s, whether or not `piece` itself
    /// points into the source.
    pub(crate) fn push_str(&mut self, source: &'a str, piece: &str) {
        if piece.is_empty() {
            return;
        }
        if let Cow::Borrowed(text) = &mut self.0 {
            if text.is_empty() {
                if let Some(slice) = within(piece, source) {
                    *text = slice;
                    return;
                }
            } else if let Some(start) = within(text, source).map(|slice| offset(slice, source)) {
                let end = start + text.len();
                if source.as_bytes()[end..].starts_with(piece.as_bytes()) {
                    if let Some(longer) = source.get(start..end + piece.len()) {
                        *text = longer;
                        return;
                    }
                }
            }
        }
        self.0.to_mut().push_str(piece);
    }

    /// Appends one character.
    pub(crate) fn push(&mut self, source: &'a str, ch: char) {
        let mut buf = [0u8; 4];
        self.push_str(source, ch.encode_utf8(&mut buf));
    }

    /// Takes the text, leaving the gatherer empty.
    pub(crate) fn take(&mut self) -> Cow<'a, str> {
        std::mem::replace(&mut self.0, Cow::Borrowed(""))
    }
}

impl std::ops::Deref for Gathered<'_> {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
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

/// Where `slice`, a slice of `source`, starts in it.
fn offset(slice: &str, source: &str) -> usize {
    slice.as_ptr() as usize - source.as_ptr() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn following_lines_stay_borrowed() {
        let source = "one\ntwo\n  three\n";
        let mut text = Gathered::from_piece(source, &source[0..3]);
        text.push(source, '\n');
        text.push_str(source, &source[4..7]);
        let taken = text.take();
        assert!(matches!(taken, Cow::Borrowed("one\ntwo")));
        assert!(within(&taken, source).is_some());
    }

    #[test]
    fn a_skipped_prefix_copies_once() {
        let source = "one\n  two\n";
        let mut text = Gathered::from_piece(source, &source[0..3]);
        text.push(source, '\n');
        text.push_str(source, &source[6..9]);
        assert!(matches!(text.take(), Cow::Owned(ref owned) if owned == "one\ntwo"));
    }

    #[test]
    fn a_piece_from_elsewhere_extends_when_the_bytes_agree() {
        let source = "a\nb";
        let other = String::from("\nb");
        let mut text = Gathered::from_piece(source, &source[..1]);
        text.push_str(source, &other);
        assert!(matches!(text.take(), Cow::Borrowed("a\nb")));
        let mut text = Gathered::from_piece(source, &other);
        assert!(matches!(text.take(), Cow::Owned(_)));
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
