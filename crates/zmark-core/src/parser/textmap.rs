//! Mapping a leaf block's text buffer back to source offsets.
//!
//! A leaf block's inline text is a buffer: per-line content joined with
//! newlines, built after each line's block prefixes and indentation were
//! consumed, with NUL bytes replaced by U+FFFD. The inline phase gives its nodes spans in the source by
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
/// Within the line the mapping is linear, except that a NUL replacement
/// gives each U+FFFD byte its NUL's own source offset, which `nul_map`
/// lists per buffer byte.
#[derive(Debug, Clone)]
pub(crate) struct LineAnchor {
    /// The buffer offset of the line's first byte, joins included on the
    /// left, its own content excluded from `src_end`.
    pub(crate) buf_start: usize,
    /// The source offset of the line's first byte.
    pub(crate) src_start: usize,
    /// The source offset just past the line's ending.
    pub(crate) src_end: usize,
    /// Per-buffer-byte source offsets when the line was rebuilt with NUL
    /// replacements; `None` keeps the linear mapping.
    pub(crate) nul_map: Option<Box<[usize]>>,
    /// Paragraph-indentation bytes skipped after container prefixes on
    /// continuation lines (used to preserve literal whitespace inside
    /// multi-line link definition labels).
    #[cfg(feature = "_raw-def-labels")]
    pub(crate) leading_ws: usize,
}

impl LineAnchor {
    /// An anchor for a line whose buffer bytes are a plain slice of the
    /// source from `src_start` to `src_end`. Recording it places it in
    /// the buffer.
    pub(crate) fn whole_line(src_start: usize, src_end: usize) -> Self {
        LineAnchor {
            buf_start: 0,
            src_start,
            src_end,
            nul_map: None,
            #[cfg(feature = "_raw-def-labels")]
            leading_ws: 0,
        }
    }

    /// An anchor for a line that lists its bytes' source offsets, up to
    /// the end of its ending at `src_end`.
    pub(crate) fn listed(offsets: Box<[usize]>, src_end: usize) -> Self {
        LineAnchor {
            src_start: offsets.first().copied().unwrap_or_default(),
            nul_map: Some(offsets),
            ..LineAnchor::whole_line(0, src_end)
        }
    }
}

/// The buffer-to-source map of one inline text buffer that is not a
/// stretch of the source.
#[derive(Debug, Clone, Default)]
pub(crate) struct TextMap {
    anchors: Vec<LineAnchor>,
}

impl TextMap {
    /// The map of a buffer that lists its bytes' source offsets, newlines
    /// included: `offsets[i]` is where byte `i` came from.
    pub(crate) fn from_offsets(offsets: Vec<usize>) -> TextMap {
        let past = offsets.last().map_or(1, |last| last + 1);
        let mut map = TextMap::default();
        map.record(0, LineAnchor::listed(offsets.into(), past));
        map
    }

    /// Empties the map, keeping its anchor list's capacity for the
    /// next buffer that uses it.
    pub(crate) fn clear(&mut self) {
        self.anchors.clear();
    }

    /// Records the lines of `text`, a buffer that is the source's
    /// stretch starting at `base`: what a paragraph gathered before the
    /// first line that did not follow on. A line's ending is read from
    /// the source, since the last one's is not in the buffer.
    pub(crate) fn record_stretch(&mut self, text: &str, base: usize, source: &str) {
        debug_assert!(self.anchors.is_empty());
        let mut line_start = 0usize;
        for line in text.split('\n') {
            let start = base + line_start;
            let end = start + line.len();
            let ending = match source.as_bytes()[end..] {
                [b'\r', b'\n', ..] => 2,
                [b'\r' | b'\n', ..] => 1,
                _ => 0,
            };
            self.record(line_start, LineAnchor::whole_line(start, end + ending));
            line_start += line.len() + 1;
        }
    }

    /// Records the line whose first byte is the buffer's at `buf_start`,
    /// after the lines before it and the newlines that join them.
    pub(crate) fn record(&mut self, buf_start: usize, anchor: LineAnchor) {
        self.anchors.push(LineAnchor {
            buf_start,
            ..anchor
        });
    }

    /// The source span of the buffer range `[start, end)`: the source
    /// offset of the range's first byte through the offset past its last
    /// byte. Kept out of line, so that the case of a buffer that is one
    /// stretch of the source stays small where it is inlined.
    #[inline(never)]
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
        // most often the same or the next: fast-check those two, then
        // binary-search the tail so multi-line spans stay logarithmic.
        let last = if self
            .anchors
            .get(first + 1)
            .is_none_or(|next| next.buf_start >= end)
        {
            first
        } else if self
            .anchors
            .get(first + 2)
            .is_none_or(|next| next.buf_start >= end)
        {
            first + 1
        } else {
            first + 2 + Self::line_of_in(&self.anchors[first + 2..], end - 1)
        };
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

    /// Drops the buffer's first `consumed` bytes, the leading reference
    /// definitions, and the lines that held them. A definition runs to
    /// the end of a line, so the cut falls between two lines.
    pub(crate) fn shift(&mut self, consumed: usize) {
        debug_assert!(self.anchors.iter().any(|line| line.buf_start == consumed));
        self.anchors.retain(|line| line.buf_start >= consumed);
        for line in &mut self.anchors {
            line.buf_start -= consumed;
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
        Self::line_of_in(&self.anchors, o)
    }

    /// The index within `anchors` of the line that holds buffer byte `o`;
    /// `anchors` must not be empty.
    fn line_of_in(anchors: &[LineAnchor], o: usize) -> usize {
        match anchors.partition_point(|anchor| anchor.buf_start <= o) {
            0 => 0,
            i => i - 1,
        }
    }

    /// The source offset of buffer byte `o`, which the line at anchor
    /// `index` holds (see [`line_of`](Self::line_of)).
    fn map_on(&self, index: usize, o: usize) -> usize {
        let anchor = &self.anchors[index];
        let joins = |next: &LineAnchor| next.buf_start == o + 1;
        if self.anchors.get(index + 1).is_some_and(joins) {
            // The newline joining this line to the next: the ending's
            // last byte.
            return anchor.src_end - 1;
        }
        let within = o - anchor.buf_start;
        if let Some(nul_map) = &anchor.nul_map {
            return nul_map.get(within).copied().unwrap_or(anchor.src_start);
        }
        anchor.src_start + within
    }

    /// The source offset of the buffer's first byte.
    pub(crate) fn first_src(&self) -> usize {
        self.map_byte(0)
    }

    /// Source byte range of paragraph-indentation whitespace skipped
    /// immediately before the line anchored at `buf_start`, advancing the
    /// monotonic `cursor` through the sorted anchor list in amortized O(1).
    #[cfg(feature = "_raw-def-labels")]
    pub(crate) fn leading_ws_at_cursor(
        &self,
        buf_start: usize,
        cursor: &mut usize,
    ) -> Option<(usize, usize)> {
        while *cursor < self.anchors.len() && self.anchors[*cursor].buf_start < buf_start {
            *cursor += 1;
        }
        let anchor = self.anchors.get(*cursor)?;
        if anchor.buf_start != buf_start {
            return None;
        }
        (anchor.leading_ws > 0 && anchor.src_start >= anchor.leading_ws)
            .then_some((anchor.src_start - anchor.leading_ws, anchor.src_start))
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
            SpanMap::Anchors(map) => map.map_span(start, end),
            SpanMap::Parts(_) => self.map_span_over_parts(start, end),
        }
    }

    /// [`map_span`](Self::map_span) for several buffers joined, which
    /// only a leaf a hook built has. A hook can join them in any order,
    /// so a range over two may end before the place it starts at: it
    /// gets an empty span there.
    #[cold]
    fn map_span_over_parts(&self, start: usize, end: usize) -> Span {
        let first = self.map_byte(start);
        let past = end
            .checked_sub(1)
            .map_or(first, |last| self.map_byte(last) + 1);
        Span::new(first, past.max(first))
    }

    /// The source offset of the buffer byte at `o`.
    pub(crate) fn map_byte(&self, o: usize) -> usize {
        match *self {
            SpanMap::Linear(base) => base + o,
            SpanMap::Anchors(map) => map.map_byte(o),
            SpanMap::Parts(parts) => {
                let up_to = parts.partition_point(|part| part.0 <= o);
                match parts[..up_to].last() {
                    Some((start, map)) => map.map_byte(o - start),
                    None => o,
                }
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

#[cfg(not(target_arch = "wasm32"))]
impl TextMaps {
    /// Total heap backing capacity retained by this text-map pool, in bytes.
    #[must_use]
    pub(crate) fn retained_bytes(&self) -> usize {
        let anchors_inner = self.maps.iter().fold(0usize, |acc, m| {
            acc.saturating_add(
                m.anchors
                    .capacity()
                    .saturating_mul(core::mem::size_of::<LineAnchor>()),
            )
        });
        self.of
            .capacity()
            .saturating_mul(core::mem::size_of::<u32>())
            .saturating_add(
                self.maps
                    .capacity()
                    .saturating_mul(core::mem::size_of::<TextMap>()),
            )
            .saturating_add(anchors_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_reset_pool_still_counts_the_maps_it_keeps() {
        use core::mem::size_of;
        let mut maps = TextMaps::default();
        let empty = maps.retained_bytes();
        let id = maps.fresh();
        for line in 0..8usize {
            maps.get_mut(id)
                .record(line * 4, LineAnchor::whole_line(line * 6, line * 6 + 5));
        }
        let anchors = maps.get(id).anchors.capacity();
        assert!(anchors >= 8);
        // A reset keeps the map and its anchors' room for the next
        // parse, so they still count.
        maps.reset();
        let kept = size_of::<TextMap>() + anchors * size_of::<LineAnchor>();
        assert!(
            maps.retained_bytes() >= empty + kept,
            "{} retained, {empty} empty, {kept} for the map",
            maps.retained_bytes()
        );
    }

    #[test]
    fn setext_span_after_consumed_defs() {
        let mut map = TextMap::default();
        map.record(0, LineAnchor::whole_line(0, 8));
        map.record(8, LineAnchor::whole_line(8, 13));
        assert_eq!(map.map_span(8, 12), Span::new(8, 12));
    }

    #[test]
    fn map_span_matches_linear_lookup_across_many_lines() {
        let mut map = TextMap::default();
        // 32 quoted lines, each 4 bytes in buffer (3 content + join)
        // and 6 bytes in source (`> abc\n`).
        for line in 0..32usize {
            let buf_start = line * 4;
            let src_start = line * 6 + 2;
            let src_end = (line + 1) * 6;
            map.record(buf_start, LineAnchor::whole_line(src_start, src_end));
        }
        let total = 32 * 4 - 1;
        for start in 0..total {
            for end in [
                start + 1,
                (start + 2).min(total),
                (start + 4).min(total),
                (start + 8).min(total),
                (start + 12).min(total),
                total,
            ] {
                let expected = Span::new(map.map_byte(start), map.map_byte(end - 1) + 1);
                assert_eq!(map.map_span(start, end), expected, "{start}..{end}");
            }
        }
    }
}
