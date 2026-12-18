//! Mapping a leaf block's text buffer back to source offsets.
//!
//! A leaf block's inline text is a buffer: per-line content joined with
//! newlines, built after each line's block prefixes were consumed, with
//! partially consumed tabs turned into spaces and NUL bytes replaced by
//! U+FFFD. The inline phase gives its nodes spans in the source by
//! mapping buffer ranges back through a [`SpanMap`].
//!
//! Most buffers are a stretch of the source as it stands: a paragraph
//! whose lines follow one another with nothing dropped between them, a
//! heading's text. Those map by adding the stretch's start, and the
//! parser records nothing for them (decision 0077). Only a buffer the
//! source does not hold as one stretch gets a [`TextMap`]: one anchor
//! per line, saying where the line's bytes sit in the buffer and where
//! they came from. The maps of one parse live in a [`TextMaps`] pool,
//! filed under the text node that holds the buffer, so text a hook
//! moves to another block keeps its mapping.

use crate::arena::NodeId;
use crate::span::Span;

/// One line's placement inside a leaf block's text buffer.
///
/// Buffer bytes `buf_start .. buf_start + line_len` map to source bytes
/// starting at `src_start` and ending at `src_end` (the offset one past
/// the line's ending, so the join byte maps to the ending's last byte).
/// Within the line the mapping is linear, except that the first
/// `tab_span` buffer bytes all stand for the tab byte at `src_start` —
/// the synthesized spaces of a partially consumed tab — and that a NUL
/// replacement gives each U+FFFD byte its NUL's own source offset, which
/// `nul_map` lists per buffer byte.
#[derive(Debug, Clone)]
pub(crate) struct LineAnchor {
    /// The buffer offset of the line's first byte, joins included on the
    /// left, its own content excluded from `src_end`.
    pub(crate) buf_start: usize,
    /// The source offset the tab's synthesized spaces map to: the tab
    /// byte when the line has a partially consumed tab, else the line's
    /// first mapped byte.
    pub(crate) src_start: usize,
    /// The source offset the line's first non-tab buffer byte maps to.
    pub(crate) lin_start: usize,
    /// How many buffer bytes are synthesized spaces of a partially
    /// consumed tab, all mapping to `src_start`.
    pub(crate) tab_span: u16,
    /// The source offset just past the line's ending.
    pub(crate) src_end: usize,
    /// Per-buffer-byte source offsets when the line was rebuilt with NUL
    /// replacements; `None` keeps the linear mapping.
    pub(crate) nul_map: Option<Box<[usize]>>,
}

impl LineAnchor {
    /// An anchor for a line whose buffer bytes are a plain slice of the
    /// source from `src_start` to `src_end`.
    pub(crate) fn whole_line(buf_start: usize, src_start: usize, src_end: usize) -> Self {
        LineAnchor {
            buf_start,
            src_start,
            lin_start: src_start,
            tab_span: 0,
            src_end,
            nul_map: None,
        }
    }
}

/// The buffer-to-source map of one inline text buffer that is not a
/// stretch of the source.
#[derive(Debug, Clone, Default)]
pub(crate) struct TextMap {
    anchors: Vec<LineAnchor>,
    /// The buffer length the anchors cover, joins included.
    next: usize,
}

impl TextMap {
    /// The map of a buffer that names each of its bytes' source offset:
    /// `sources[i]` is where `text`'s byte `i` came from. Text the parser
    /// rebuilt from a block's text (trimmed, unescaped) maps this way.
    /// Each line keeps its bytes' offsets; a joining newline maps to its
    /// own.
    pub(crate) fn from_offsets(text: &str, sources: &[usize]) -> TextMap {
        debug_assert_eq!(text.len(), sources.len());
        let mut map = TextMap::default();
        let mut line_start = 0usize;
        for line in text.split('\n') {
            let line_end = line_start + line.len();
            // The byte past the line: its join, or for the last line the
            // offset just past the last byte.
            let past = match sources.get(line_end) {
                Some(&join) => join + 1,
                None => sources[..line_end].last().map_or(0, |&last| last + 1),
            };
            let first = sources
                .get(line_start)
                .copied()
                .unwrap_or(past.saturating_sub(1));
            let anchor = LineAnchor {
                buf_start: 0,
                src_start: first,
                lin_start: first,
                tab_span: 0,
                src_end: past,
                nul_map: Some(sources[line_start..line_end].into()),
            };
            if line_start == 0 {
                map.record(line.len(), anchor);
            } else {
                map.record_after_join(line.len(), anchor);
            }
            line_start = line_end + 1;
        }
        map
    }

    /// Empties the map, keeping its anchor list's capacity for the
    /// next buffer that uses it.
    pub(crate) fn clear(&mut self) {
        self.anchors.clear();
        self.next = 0;
    }

    /// Records the lines of `text`, a buffer that is the source's
    /// stretch starting at `base`: what a paragraph gathered before the
    /// first line that did not follow on. Every line but the last ends
    /// with the buffer's own `\n`; the last one's ending is read from
    /// the source.
    pub(crate) fn record_stretch(&mut self, text: &str, base: usize, source: &str) {
        debug_assert!(self.anchors.is_empty());
        let bytes = text.as_bytes();
        let mut line_start = 0usize;
        loop {
            let line_end = crate::scan::find_any(bytes, line_start, *b"\n");
            let src_end = if line_end < bytes.len() {
                base + line_end + 1
            } else {
                let at = base + line_end;
                let source = source.as_bytes();
                at + match source.get(at) {
                    Some(b'\r') => 1 + usize::from(source.get(at + 1) == Some(&b'\n')),
                    Some(b'\n') => 1,
                    _ => 0,
                }
            };
            let anchor = LineAnchor::whole_line(0, base + line_start, src_end);
            if line_start == 0 {
                self.record(line_end - line_start, anchor);
            } else {
                self.record_after_join(line_end - line_start, anchor);
            }
            if line_end == bytes.len() {
                break;
            }
            line_start = line_end + 1;
        }
    }

    /// Records one appended line of `text_len` buffer bytes at the
    /// buffer's end.
    pub(crate) fn record(&mut self, text_len: usize, anchor: LineAnchor) {
        self.anchors.push(LineAnchor {
            buf_start: self.next,
            ..anchor
        });
        self.next += text_len;
    }

    /// Records one appended line of `text_len` buffer bytes after the
    /// joining newline: the join shifts the line's buffer start by one.
    pub(crate) fn record_after_join(&mut self, text_len: usize, anchor: LineAnchor) {
        self.next += 1;
        self.record(text_len, anchor);
    }

    /// The source span of the buffer range `[start, end)`: the source
    /// offset of the range's first byte through the offset past its last
    /// byte.
    pub(crate) fn map_span(&self, start: usize, end: usize) -> Span {
        if end <= start {
            return Span::empty(self.byte_before(start));
        }
        // The span starts at the range's first byte's own offset, which at
        // a line join sits past the whitespace the join dropped, exactly
        // where the reference puts the node.
        if self.anchors.is_empty() {
            return Span::new(0, 1);
        }
        let first = self.line_of(start);
        // The last byte sits on the first byte's line or a later one,
        // most often the same or the next: step forward from there.
        let mut last = first;
        while self
            .anchors
            .get(last + 1)
            .is_some_and(|next| next.buf_start < end)
        {
            last += 1;
        }
        Span::new(self.map_on(first, start), self.map_on(last, end - 1) + 1)
    }

    /// The source offset of the byte just before buffer offset `o`,
    /// where offsets sit between characters.
    pub(crate) fn byte_before(&self, o: usize) -> usize {
        if o == 0 {
            return self.first_src();
        }
        self.map_byte(o - 1) + 1
    }

    /// Drops the buffer's first `consumed` bytes: consumed leading
    /// reference definitions. Anchors inside the consumed region go away;
    /// an anchor straddling the cut is rebased to the buffer start.
    pub(crate) fn shift(&mut self, consumed: usize) {
        if consumed == 0 || consumed >= self.next {
            if consumed >= self.next {
                self.anchors.clear();
                self.next = 0;
            }
            return;
        }
        // Line lengths before the cut, since rebasing an anchor must not
        // disturb the neighbour positions the lengths read from.
        let lens: Vec<usize> = (0..self.anchors.len())
            .map(|index| self.line_len_at(index))
            .collect();
        let mut index = 0usize;
        self.anchors.retain_mut(|anchor| {
            let line_len = lens[index];
            index += 1;
            if anchor.buf_start >= consumed {
                anchor.buf_start -= consumed;
                true
            } else if anchor.buf_start + line_len > consumed {
                // The cut falls inside this line: keep the tail.
                let cut = consumed - anchor.buf_start;
                if cut <= usize::from(anchor.tab_span) {
                    anchor.tab_span -= cut as u16;
                } else {
                    let past_tab = cut - usize::from(anchor.tab_span);
                    anchor.src_start = anchor.lin_start + past_tab;
                    anchor.lin_start = anchor.src_start;
                    anchor.tab_span = 0;
                }
                if let Some(nul_map) = &mut anchor.nul_map {
                    *nul_map = nul_map[cut..].into();
                    if let Some(&first) = nul_map.first() {
                        anchor.src_start = first;
                    }
                }
                anchor.buf_start = 0;
                true
            } else {
                false
            }
        });
        self.next -= consumed;
    }

    /// The line's buffer length, joins excluded, for the anchor at
    /// `index`: the next anchor's start minus this one's, minus the join
    /// byte; the last line runs to the buffer's end.
    fn line_len_at(&self, index: usize) -> usize {
        match self.anchors.get(index + 1) {
            Some(next) => next.buf_start - self.anchors[index].buf_start - 1,
            None => self.next - self.anchors[index].buf_start,
        }
    }

    /// The source offset of the buffer byte at `o`.
    pub(crate) fn map_byte(&self, o: usize) -> usize {
        if self.anchors.is_empty() {
            return 0;
        }
        self.map_on(self.line_of(o), o)
    }

    /// The index of the anchor of the line that holds buffer byte `o`;
    /// the anchors must not be empty.
    fn line_of(&self, o: usize) -> usize {
        match self.anchors.partition_point(|anchor| anchor.buf_start <= o) {
            0 => 0,
            i => i - 1,
        }
    }

    /// The source offset of buffer byte `o`, which the line at anchor
    /// `index` holds (see [`line_of`](Self::line_of)).
    fn map_on(&self, index: usize, o: usize) -> usize {
        let anchor = &self.anchors[index];
        let within = o - anchor.buf_start;
        let line_len = self.line_len_at(index);
        if within >= line_len {
            // The newline joining this line to the next: the ending's
            // last byte.
            return anchor.src_end - 1;
        }
        if let Some(nul_map) = &anchor.nul_map {
            return nul_map.get(within).copied().unwrap_or(anchor.src_start);
        }
        if within < usize::from(anchor.tab_span) {
            anchor.src_start
        } else {
            anchor.lin_start + within - usize::from(anchor.tab_span)
        }
    }

    /// The source offset of the buffer's first byte.
    pub(crate) fn first_src(&self) -> usize {
        self.map_byte(0)
    }
}

/// How one inline text buffer's bytes map back to the source.
#[derive(Debug, Clone, Copy)]
pub(crate) enum SpanMap<'m> {
    /// The buffer is the source's stretch starting at this offset.
    Linear(usize),
    /// The buffer's lines map through a text map's anchors.
    Anchors(&'m TextMap),
    /// Several buffers joined end to end, each given with where it
    /// starts in the joined buffer and its own map.
    Parts(&'m [(usize, SpanMap<'m>)]),
}

impl SpanMap<'_> {
    /// The source span of the buffer range `[start, end)`: the source
    /// offset of the range's first byte through the offset past its
    /// last byte. An empty range sits just past the byte before it.
    #[inline]
    pub(crate) fn map_span(&self, start: usize, end: usize) -> Span {
        match *self {
            SpanMap::Linear(base) => Span::new(base + start, base + end.max(start)),
            _ => self.map_span_mapped(start, end),
        }
    }

    /// [`map_span`](Self::map_span) for a buffer that is not one
    /// stretch of the source, kept out of line so the stretch's case
    /// stays small where it is inlined.
    #[inline(never)]
    fn map_span_mapped(&self, start: usize, end: usize) -> Span {
        match *self {
            SpanMap::Linear(base) => Span::new(base + start, base + end.max(start)),
            SpanMap::Anchors(map) => map.map_span(start, end),
            SpanMap::Parts(_) => {
                if end <= start {
                    let at = match start {
                        0 => self.map_byte(0),
                        _ => self.map_byte(start - 1) + 1,
                    };
                    return Span::empty(at);
                }
                Span::new(self.map_byte(start), self.map_byte(end - 1) + 1)
            }
        }
    }

    /// The source offset of the buffer byte at `o`.
    pub(crate) fn map_byte(&self, o: usize) -> usize {
        match *self {
            SpanMap::Linear(base) => base + o,
            SpanMap::Anchors(map) => map.map_byte(o),
            SpanMap::Parts(parts) => {
                let index = match parts.partition_point(|part| part.0 <= o) {
                    0 => return o,
                    i => i - 1,
                };
                let (start, map) = parts[index];
                map.map_byte(o - start)
            }
        }
    }
}

/// The handle of one text map in a parse's [`TextMaps`].
pub(crate) type MapId = std::num::NonZeroU32;

/// The text maps of one parse.
///
/// A map is taken from the pool for a buffer the moment the buffer
/// stops being a stretch of the source, and is filed under the buffer's
/// text node once that node exists. The pool keeps every map's anchor
/// list between parses, so a reused scratch allocates none.
#[derive(Debug, Default)]
pub(crate) struct TextMaps {
    /// Per text node, the handle of its map as a number, zero for
    /// none. Grown only as far as the last node that has a map.
    of: Vec<u32>,
    /// The pool; the first `used` are this parse's.
    maps: Vec<TextMap>,
    used: usize,
}

impl TextMaps {
    /// An empty map from the pool.
    pub(crate) fn fresh(&mut self) -> MapId {
        match self.maps.get_mut(self.used) {
            Some(map) => map.clear(),
            None => self.maps.push(TextMap::default()),
        }
        self.used += 1;
        u32::try_from(self.used)
            .ok()
            .and_then(MapId::new)
            .expect("a parse has fewer text maps than nodes")
    }

    /// The map behind a handle.
    pub(crate) fn get(&self, id: MapId) -> &TextMap {
        &self.maps[id.get() as usize - 1]
    }

    /// The map behind a handle, to change it.
    pub(crate) fn get_mut(&mut self, id: MapId) -> &mut TextMap {
        &mut self.maps[id.get() as usize - 1]
    }

    /// Gives a map back when its buffer came to nothing. The pool
    /// reuses it at once if it was the last one handed out.
    pub(crate) fn release(&mut self, id: MapId) {
        if id.get() as usize == self.used {
            self.used -= 1;
        }
    }

    /// Files the map behind `id` under the text node `text`.
    pub(crate) fn assign(&mut self, text: NodeId, id: MapId) {
        let index = text.index();
        if self.of.len() <= index {
            self.of.resize(index + 1, 0);
        }
        self.of[index] = id.get();
    }

    /// The map filed under the text node `text`, if it has one.
    pub(crate) fn of(&self, text: NodeId) -> Option<&TextMap> {
        let id = MapId::new(*self.of.get(text.index())?)?;
        Some(self.get(id))
    }

    /// Forgets every map, keeping the pool's storage for the next
    /// parse.
    pub(crate) fn reset(&mut self) {
        self.of.clear();
        self.used = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setext_span_after_consumed_defs() {
        let mut map = TextMap::default();
        map.record(7, LineAnchor::whole_line(0, 0, 8));
        map.record_after_join(4, LineAnchor::whole_line(0, 8, 13));
        assert_eq!(map.map_span(8, 12), Span::new(8, 12));
    }
}
