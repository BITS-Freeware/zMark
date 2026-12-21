//! The GFM autolinks built-in extension: bare `www` domains, full URLs
//! with a safe scheme, and email addresses become links.
//!
//! The `w` and `:` matchers run at those trigger bytes and scan the raw
//! subject to the end of the line, swallowing every byte they accept —
//! including ordinary characters that would otherwise start emphasis,
//! code spans or entities, which the specification's examples show
//! inside matched URLs. The email matcher is a post-process pass over
//! runs of adjacent text nodes. All three port the reference's
//! `extensions/autolink.c` exactly, including its punctuation trimming
//! and its guards against pathological input, except where the email
//! scan restarts at a second `@` (see `scan_emails`) and in which text
//! nodes the email pass merges (see `Autolink::split_run`).

use std::borrow::Cow;
use zmark_core::arena::NodeId;
use zmark_core::extension::{Extension, InlineTriggerCtx, TextLink, TreeCtx};
use zmark_core::node::{LinkData, Node};
use zmark_core::span::Span;
use zmark_core::unicode::{is_punct_or_symbol, is_space};

/// The GFM autolinks extension.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Autolink;

/// The autolink extension's name.
pub const NAME: &str = "autolink";

/// ASCII whitespace, the class the matchers' byte tests use
/// (`cmark_isspace`: space, tab, newline, carriage return — vertical
/// tab and form feed are ordinary bytes to it).
fn is_space_byte(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

/// Decodes the UTF-8 character at the start of `data`, as the
/// reference's `cmark_utf8proc_iterate` does over a valid subject.
/// Returns `None` where the iterate reports an encoding error, which
/// counts as an invalid host character.
fn decode_char(data: &[u8]) -> Option<(char, usize)> {
    let first = *data.first()?;
    let len = match first {
        0x00..=0x7F => 1,
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => return None,
    };
    if data.len() < len {
        return None;
    }
    let text = std::str::from_utf8(&data[..len]).ok()?;
    let ch = text.chars().next()?;
    Some((ch, len))
}

/// Whether the character at the start of `data` counts as a valid host
/// character: neither whitespace nor punctuation nor a symbol
/// (`is_valid_hostchar`).
fn is_valid_hostchar(data: &[u8]) -> bool {
    match decode_char(data) {
        Some((ch, _)) => !is_space(ch) && !is_punct_or_symbol(ch),
        None => false,
    }
}

/// Whether the URL starts with a safe scheme followed by a valid host
/// character: http, https or ftp, compared case-insensitively as the
/// reference's `strncasecmp` (`sd_autolink_issafe`).
fn sd_autolink_issafe(url: &[u8]) -> bool {
    for scheme in [
        b"http://".as_slice(),
        b"https://".as_slice(),
        b"ftp://".as_slice(),
    ] {
        if url.len() > scheme.len()
            && url[..scheme.len()].eq_ignore_ascii_case(scheme)
            && is_valid_hostchar(&url[scheme.len()..])
        {
            return true;
        }
    }
    false
}

/// The reference's `check_domain`: how much of the slice's start is a
/// domain body. Tracks the underscore rule that rejects URLs with an
/// underscore in one of their last two segments — unless the URL has
/// more than ten segments, where the reference accepts anyway to keep
/// the check linear against denial of service. `allow_short` selects
/// the scheme-URL form, whose host needs no dot.
///
/// The reference scans the rest of the whole subject, not of the line,
/// and stops one byte before its end; the caller extends the match to
/// the line end afterwards. `data` is the rest of the line, and `size`
/// the reference's length: one more than the line when a line break
/// follows, which no host character can be, so the scan stops there
/// as the reference's does. On the subject's last line the line's last
/// byte is left out, and on any other it is scanned.
fn check_domain(data: &[u8], size: usize, allow_short: bool) -> usize {
    let mut np = 0usize;
    let mut uscore1 = 0usize;
    let mut uscore2 = 0usize;
    let mut i = 1usize;
    while i < size.saturating_sub(1) {
        if data.get(i) == Some(&b'\\') && i < size - 2 {
            i += 1;
        }
        let Some(&byte) = data.get(i) else {
            // The line break after the line.
            break;
        };
        if byte == b'_' {
            uscore2 += 1;
        } else if byte == b'.' {
            uscore1 = uscore2;
            uscore2 = 0;
            np += 1;
        } else if !is_valid_hostchar(&data[i..]) && byte != b'-' {
            break;
        }
        i += 1;
    }

    if (uscore1 > 0 || uscore2 > 0) && np <= 10 {
        return 0;
    }

    if allow_short {
        // A scheme URL's host needs no dot; the length of the valid
        // sequence is enough, one byte included.
        return i.min(size);
    }
    // A valid domain needs at least a dot.
    if np > 0 { i } else { 0 }
}

/// The reference's `autolink_delim`: trims the matched end. Balanced
/// trailing parentheses stay; each unbalanced closer costs one
/// character; the sentence punctuation `?!,.:*_'";` is cut; and a
/// trailing `&name;` entity is cut whole. A `<` inside the match ends
/// it there.
fn autolink_delim(data: &[u8], mut link_end: usize, in_extension_bracket: bool) -> usize {
    let mut closing = 0usize;
    let mut opening = 0usize;
    let mut square = 0usize;

    for (i, byte) in data.iter().enumerate().take(link_end) {
        match byte {
            b'<' => {
                link_end = i;
                break;
            }
            b'(' => opening += 1,
            b')' => closing += 1,
            // Inside an extension's bracket, such as an inline note,
            // an unbalanced `]` closes the bracket, so the URL ends
            // before it (decision 0082). Balanced pairs, as in an IPv6
            // host, stay in.
            b'[' if in_extension_bracket => square += 1,
            b']' if in_extension_bracket => {
                if square == 0 {
                    link_end = i;
                    break;
                }
                square -= 1;
            }
            _ => {}
        }
    }

    while link_end > 0 {
        match data[link_end - 1] {
            b')' => {
                // Any number of matching brackets at the end stays;
                // each extra closer costs one character.
                if closing <= opening {
                    return link_end;
                }
                closing -= 1;
                link_end -= 1;
            }
            b'?' | b'!' | b'.' | b',' | b':' | b'*' | b'_' | b'~' | b'\'' | b'"' => {
                link_end -= 1;
            }
            b';' => {
                let mut new_end = link_end - 2;
                while new_end > 0 && data[new_end].is_ascii_alphabetic() {
                    new_end -= 1;
                }
                if new_end < link_end - 2 && data[new_end] == b'&' {
                    link_end = new_end;
                } else {
                    link_end -= 1;
                }
            }
            _ => return link_end,
        }
    }

    link_end
}

/// The `w` trigger: matches `www.` domains, links them as `http://...`
/// and extends the match to the end of the line (`www_match`).
fn www_match(ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
    // The match may start at the subject's beginning, after whitespace,
    // or after any of the characters the reference scans specially;
    // otherwise it declines. A newline before the trigger passes, as
    // the reference's NUL-terminated line buffers do.
    match ctx.preceding() {
        None => {}
        Some(b'*' | b'_' | b'~' | b'(') => {}
        Some(byte) if is_space_byte(byte) => {}
        _ => return,
    }

    let data = ctx.rest_of_line();
    if data.len() < 4 || !data.starts_with(b"www.") {
        return;
    }

    let size = data.len() + usize::from(ctx.line_break_follows());
    let mut link_end = check_domain(data, size, false);
    if link_end == 0 {
        return;
    }

    while link_end < data.len() && !is_space_byte(data[link_end]) && data[link_end] != b'<' {
        link_end += 1;
    }

    link_end = autolink_delim(data, link_end, ctx.in_extension_bracket());
    if link_end == 0 {
        return;
    }

    let url = format!("http://{}", String::from_utf8_lossy(&data[..link_end]));
    ctx.emit_link(0, link_end, url);
}

/// The `:` trigger: matches a scheme URL whose rewind crosses only
/// ASCII letters and whose scheme is one the reference accepts
/// (`url_match`).
fn url_match(ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
    let data = ctx.rest_of_line();
    if data.len() < 4 || data[1] != b'/' || data[2] != b'/' {
        return;
    }

    let before = ctx.line_prefix();
    let max_rewind = before.len();
    let mut rewind = 0usize;
    while rewind < max_rewind && before[max_rewind - rewind - 1].is_ascii_alphabetic() {
        rewind += 1;
    }

    // The safety check reads the scheme, `://` and one character, so
    // it needs at most the rewind plus a few bytes of the line; copying
    // the whole rest of the line here made a long line of `://`
    // candidates quadratic.
    let rewound = &before[max_rewind - rewind..];
    let mut head = Vec::with_capacity(rewind + 8);
    head.extend_from_slice(rewound);
    head.extend_from_slice(&data[..data.len().min(8)]);
    if !sd_autolink_issafe(&head) {
        return;
    }

    let mut link_end = 3; // "://"
    let size = data.len() + usize::from(ctx.line_break_follows());
    let domain_len = check_domain(&data[link_end..], size - link_end, true);
    if domain_len == 0 {
        return;
    }

    link_end += domain_len;
    while link_end < data.len() && !is_space_byte(data[link_end]) && data[link_end] != b'<' {
        link_end += 1;
    }

    link_end = autolink_delim(data, link_end, ctx.in_extension_bracket());
    if link_end == 0 {
        return;
    }

    let mut full = Vec::with_capacity(rewind + link_end);
    full.extend_from_slice(rewound);
    full.extend_from_slice(&data[..link_end]);
    let url = String::from_utf8_lossy(&full).into_owned();
    ctx.emit_link(rewind, link_end, url);
}

/// Whether the text before an `@` spells `protocol` and ends exactly
/// at the rewound run (`validate_protocol`). `window` is the candidate
/// window's first byte, `at` the `@`'s index, and `rewind` the length
/// of the run the rewind scan accepted before the colon.
fn validate_protocol(
    protocol: &[u8],
    data: &[u8],
    window: usize,
    at: usize,
    rewind: usize,
) -> bool {
    let len = protocol.len();
    if len > at - rewind - window {
        return false;
    }

    if data[at - rewind - len..at - rewind] != *protocol {
        return false;
    }

    if len == at - rewind - window {
        return true;
    }

    // The character before the protocol must not be alphanumeric.
    let prev = data[at - rewind - len - 1];
    !prev.is_ascii_alphanumeric()
}

/// Whether `bytes` holds an `@`, read eight bytes at a time: the pass
/// asks this of every text node, and most are short and hold none.
fn holds_at(bytes: &[u8]) -> bool {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    let mut words = bytes.chunks_exact(8);
    for chunk in &mut words {
        // The lane that holds an `@` becomes zero, and the
        // subtraction's borrow marks it.
        let lanes = u64::from_le_bytes(chunk.try_into().expect("eight bytes")) ^ (LO * 0x40);
        if lanes.wrapping_sub(LO) & !lanes & HI != 0 {
            return true;
        }
    }
    words.remainder().contains(&b'@')
}

/// One found email span: where it starts and ends in the text node and
/// the URL it links to.
struct EmailSpan {
    start: usize,
    end: usize,
    url: String,
}

/// Scans one text node's content for email addresses, the reference's
/// `postprocess_text`, and returns the spans in order. Each span's
/// text is the rewound local part, the `@` and the domain, trimmed the
/// same way the URL matchers trim.
fn scan_emails(content: &[u8]) -> Vec<EmailSpan> {
    let total = content.len();
    let mut spans = Vec::new();
    // `start` is where the unscanned suffix begins; `offset` skips
    // rejected candidates inside it. Their sum plus a candidate's
    // length never passes the node's end, mirroring the reference's
    // `start`/`remaining` walk.
    let mut start = 0usize;
    let mut offset = 0usize;

    loop {
        if offset >= total - start {
            break;
        }

        let Some(at_offset) = content[start + offset..total]
            .iter()
            .position(|byte| *byte == b'@')
        else {
            break;
        };
        let mut max_rewind = at_offset;

        // The reference's `found_at` label: a second `@` inside a
        // candidate restarts here with the new anchor. Each candidate
        // starts with fresh state, which the reference does not do: its
        // jump back keeps the period count and the `mailto:`/`xmpp:`
        // flags of the abandoned candidate, so `x@y.d@p` linked `y.d@p`
        // although its domain has no period, and `mailto:x@y.z@e.fg`
        // linked `y.z@e.fg` with no scheme in its `href`. Both break the
        // GFM specification's rules for an email address.
        'found_at: loop {
            let window = start + offset;
            let at = window + max_rewind;
            let mut rewind = 0usize;
            let mut auto_mailto = true;
            let mut is_xmpp = false;
            while rewind < max_rewind {
                let byte = content[at - rewind - 1];
                if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'+' | b'-' | b'_') {
                    rewind += 1;
                    continue;
                }
                if byte == b':' {
                    if validate_protocol(b"mailto:", content, window, at, rewind) {
                        auto_mailto = false;
                        rewind += 1;
                        continue;
                    }
                    if validate_protocol(b"xmpp:", content, window, at, rewind) {
                        auto_mailto = false;
                        is_xmpp = true;
                        rewind += 1;
                        continue;
                    }
                }
                break;
            }

            if rewind == 0 {
                offset += max_rewind + 1;
                break 'found_at;
            }

            // The forward scan runs to the node's end; a second `@`
            // restarts with it as the anchor.
            let mut link_end = 1usize;
            let mut np = 0usize;
            let mut retry = false;
            while link_end < total - at {
                let byte = content[at + link_end];
                if byte.is_ascii_alphanumeric() {
                    link_end += 1;
                    continue;
                }
                if byte == b'@' {
                    offset += max_rewind + 1;
                    max_rewind = link_end - 1;
                    retry = true;
                    break;
                } else if byte == b'.'
                    && link_end < total - at - 1
                    && content[at + link_end + 1].is_ascii_alphanumeric()
                {
                    np += 1;
                    link_end += 1;
                } else if byte == b'/' && is_xmpp {
                    link_end += 1;
                } else if byte != b'-' && byte != b'_' {
                    break;
                } else {
                    link_end += 1;
                }
            }

            if retry {
                continue 'found_at;
            }

            let last = content[at + link_end - 1];
            if link_end < 2 || np == 0 || (!last.is_ascii_alphabetic() && last != b'.') {
                offset += max_rewind + link_end;
                break 'found_at;
            }

            let trimmed = autolink_delim(&content[at..], link_end, false);
            if trimmed == 0 {
                offset += max_rewind + 1;
                break 'found_at;
            }

            let begin = at - rewind;
            let end = at + trimmed;
            let mut url = String::new();
            if auto_mailto {
                url.push_str("mailto:");
            }
            url.push_str(&String::from_utf8_lossy(&content[begin..end]));
            spans.push(EmailSpan {
                start: begin,
                end,
                url,
            });

            start = at + trimmed;
            offset = 0;
            break 'found_at;
        }
    }

    spans
}

impl Autolink {
    /// Scans the tree's text for email addresses, skipping everything
    /// inside a link: an address already in a link stays as it is.
    /// Images are descended into; their alt text renders as text, so an
    /// address there links too. The walk keeps its own work list, so it
    /// handles nesting of any depth without growing the call stack.
    fn scan_tree(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>, root: NodeId) {
        let mut pending = vec![(root, false)];
        while let Some((id, inside_link)) = pending.pop() {
            let in_link = inside_link || matches!(ctx.arena.kind(id), Node::Link(_));
            // An address needs an `@`, so a node whose text children
            // hold none has nothing to split; only its other children
            // need a visit. Most nodes are such, and they cost no
            // allocation.
            let children = ctx.arena.children(id);
            let has_at = !in_link
                && children.iter().any(|&child| {
                    matches!(ctx.arena.kind(child), Node::Text(text) if holds_at(text.as_bytes()))
                });
            if !has_at {
                let before = pending.len();
                // A node without children has nothing to visit; inside
                // a link nothing is split, but the walk goes on.
                pending.extend(
                    children
                        .iter()
                        .filter(|&&child| !ctx.arena.children(child).is_empty())
                        .map(|&child| (child, in_link)),
                );
                pending[before..].reverse();
                continue;
            }
            for child in self.split_children(ctx, id, in_link).into_iter().rev() {
                pending.push((child, in_link));
            }
        }
    }

    /// Links the email addresses in one node's runs of adjacent text
    /// children, rebuilding its child list once, and returns the
    /// children that still need a visit: every one that is not text
    /// (inside a link, every child).
    fn split_children(
        &self,
        ctx: &mut TreeCtx<'_, '_, '_, '_>,
        id: NodeId,
        in_link: bool,
    ) -> Vec<NodeId> {
        let children: Vec<NodeId> = ctx.arena.children(id).to_vec();
        let is_text = |ctx: &TreeCtx<'_, '_, '_, '_>, child: NodeId| {
            matches!(ctx.arena.kind(child), Node::Text(_))
        };
        let mut visit: Vec<NodeId> = Vec::new();
        let mut rebuilt: Vec<NodeId> = Vec::with_capacity(children.len());
        let mut split_any = false;
        let mut index = 0usize;
        while index < children.len() {
            let child = children[index];
            if in_link || !is_text(ctx, child) {
                visit.push(child);
                rebuilt.push(child);
                index += 1;
                continue;
            }
            let mut end = index + 1;
            while end < children.len() && is_text(ctx, children[end]) {
                end += 1;
            }
            let run = &children[index..end];
            if let Some(nodes) = self.split_run(ctx, run) {
                split_any = true;
                rebuilt.extend(nodes);
            } else {
                rebuilt.extend_from_slice(run);
            }
            index = end;
        }
        if split_any {
            ctx.arena.set_children(id, rebuilt);
        }
        visit
    }

    /// Links the email addresses in one run of adjacent text nodes and
    /// returns the nodes that replace the run, or `None` when it holds
    /// no address.
    ///
    /// The run is scanned as one text, as the reference scans it after
    /// `cmark_consolidate_text_nodes`, so an address split across nodes
    /// links whole. Only the nodes an address touches are merged; every
    /// other node of the run stays as it was, with its own span and
    /// content, for the passes that follow (decision 0067). Merging the
    /// whole run, as the reference does, lost that: smart typography's
    /// pass could no longer find the replacements it makes and undoes
    /// inside a loaded extension's node.
    fn split_run(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>, run: &[NodeId]) -> Option<Vec<NodeId>> {
        // The run's text, and where each node starts in it; the last
        // entry is the text's end.
        let mut joined = String::new();
        let mut starts = Vec::with_capacity(run.len() + 1);
        for &piece in run {
            starts.push(joined.len());
            if let Node::Text(text) = ctx.arena.kind(piece) {
                joined.push_str(text);
            }
        }
        starts.push(joined.len());
        let emails = scan_emails(joined.as_bytes());
        if emails.is_empty() {
            return None;
        }

        let mut out = Vec::with_capacity(run.len() + 2 * emails.len());
        let mut piece = 0usize;
        let mut email = 0usize;
        while email < emails.len() {
            // Nodes that end at or before the address stay as they are.
            while starts[piece + 1] <= emails[email].start {
                out.push(run[piece]);
                piece += 1;
            }
            // The group: every node an address touches, and the
            // addresses that share one of those nodes.
            let first = piece;
            let mut last_email = email;
            let mut stop = first;
            loop {
                while stop < run.len() && starts[stop] < emails[last_email].end {
                    stop += 1;
                }
                if last_email + 1 < emails.len() && emails[last_email + 1].start < starts[stop] {
                    last_email += 1;
                } else {
                    break;
                }
            }
            let offset = starts[first];
            if stop - first > 1 {
                let text = joined[offset..starts[stop]].to_owned();
                ctx.arena.set_kind(run[first], Node::Text(Cow::Owned(text)));
                for &other in &run[first + 1..stop] {
                    let span = ctx.arena.span(other);
                    ctx.arena.extend_span(run[first], span);
                }
            }
            out.extend(self.split_text(
                ctx,
                run[first],
                &emails[email..=last_email],
                offset,
                offset == 0,
            ));
            piece = stop;
            email = last_email + 1;
        }
        out.extend_from_slice(&run[piece..]);
        Some(out)
    }

    /// Splits one text node at the given email matches, whose offsets
    /// are `offset` bytes past the node's start, and returns the nodes
    /// that replace it in its parent. The node keeps the text before
    /// the first match; each match's link and the text up to the next
    /// match follow it, the reference's node splitting in
    /// `postprocess_text`. An empty first fragment stays when the
    /// match starts its run (`keep_empty`), as the reference's
    /// zero-length chunk does; after another node of the run, that
    /// node is the text before the match, as in the reference's merged
    /// node.
    fn split_text(
        &self,
        ctx: &mut TreeCtx<'_, '_, '_, '_>,
        id: NodeId,
        emails: &[EmailSpan],
        offset: usize,
        keep_empty: bool,
    ) -> Vec<NodeId> {
        let content = match ctx.arena.kind(id) {
            Node::Text(text) => text.to_string(),
            _ => return Vec::new(),
        };
        let span = ctx.arena.span(id);
        // Each piece gets its own source span where its two ends can be
        // placed in the source. The text is the source byte for byte
        // up to the first thing that changed it (an escape, a character
        // reference, a replaced NUL) and again after the last, so an
        // end inside the stretch the two share at the front counts from
        // the span's start and one inside the stretch they share at the
        // back counts from its end. A piece with an end in between
        // keeps the whole node's span. Equal lengths are not enough to
        // call the whole text exact: changes that grow and shrink it
        // can cancel out.
        let original = ctx
            .source
            .get(span.start..span.end)
            .unwrap_or("")
            .as_bytes();
        let text = content.as_bytes();
        let front = text
            .iter()
            .zip(original)
            .take_while(|(ours, theirs)| ours == theirs)
            .count();
        let back = text
            .iter()
            .rev()
            .zip(original.iter().rev())
            .take_while(|(ours, theirs)| ours == theirs)
            .count();
        let place = |at: usize| {
            if at <= front {
                Some(span.start + at)
            } else if text.len() - at <= back {
                Some(span.end - (text.len() - at))
            } else {
                None
            }
        };
        let piece = |start: usize, end: usize| match (place(start), place(end)) {
            (Some(from), Some(to)) if from <= to => Span::new(from, to),
            _ => span,
        };
        let first_start = emails[0].start - offset;
        let mut pieces = Vec::with_capacity(2 * emails.len() + 1);
        if first_start > 0 || keep_empty {
            let prefix = content[..first_start].to_owned();
            ctx.arena.set_kind(id, Node::Text(Cow::Owned(prefix)));
            ctx.arena.set_span(id, piece(0, first_start));
            pieces.push(id);
        }
        for (index, email) in emails.iter().enumerate() {
            let (start, end) = (email.start - offset, email.end - offset);
            let link = ctx.arena.alloc(
                Node::Link(Box::new(LinkData {
                    url: Cow::Owned(email.url.clone()),
                    title: None,
                    image: false,
                    reference: None,
                })),
                piece(start, end),
            );
            let text = content[start..end].to_owned();
            let text_id = ctx
                .arena
                .alloc(Node::Text(Cow::Owned(text)), piece(start, end));
            ctx.arena.push_child(link, text_id);
            pieces.push(link);

            let next_start = emails
                .get(index + 1)
                .map_or(content.len(), |next| next.start - offset);
            if end < next_start {
                let after = ctx.arena.alloc(
                    Node::Text(Cow::Owned(content[end..next_start].to_owned())),
                    piece(end, next_start),
                );
                pieces.push(after);
            }
        }
        pieces
    }
}

impl Extension for Autolink {
    fn incremental(&self) -> zmark_core::extension::Incremental {
        // The post-processing pass rewrites text inside each block from
        // that block alone.
        zmark_core::extension::Incremental::BlockLocalPass
    }

    fn block_start_bytes(&self) -> Option<&[u8]> {
        // Inline matches and a tree pass only.
        Some(&[])
    }

    fn inline_from_scan(&self) -> bool {
        // The triggers act on the text they are given and keep
        // nothing; the pass reads only the leaves whose text holds the
        // `@` it marks.
        true
    }

    fn link_from_scan(&self) -> bool {
        // All the pass does to a leaf is link the email addresses in
        // its runs of text, which `text_links` finds the same way.
        true
    }

    fn text_links(&self, text: &str, links: &mut Vec<TextLink>) {
        for email in scan_emails(text.as_bytes()) {
            links.push(TextLink::new(email.start..email.end, email.url));
        }
    }

    fn name(&self) -> &str {
        NAME
    }

    fn inline_triggers(&self) -> &[u8] {
        // `w` starts a www domain; `:` starts a scheme URL. Email
        // addresses need no trigger: the post-process pass finds them,
        // in the blocks whose text holds the `@` it marks.
        b"w:"
    }

    fn inline_trigger_follow(&self, byte: u8) -> &[u8] {
        // What each matcher reads first: `www.` from the `w`, `://`
        // from the colon. A `w` or a colon anywhere else is plain text
        // and need not end the text run it is in.
        match byte {
            b'w' => b"ww.",
            b':' => b"//",
            _ => &[],
        }
    }

    fn inline_skip_bytes(&self) -> &[u8] {
        // `w` and `:` are ordinary characters to the emphasis flanking
        // rules: the reference steps over the characters of emphasis
        // extensions only (strikethrough's `~`), never the autolink's.
        &[]
    }

    fn inline_trigger(&self, ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        // Both match kinds decline inside a link or image bracket, so
        // a bare URL in link syntax stays literal.
        if ctx.in_bracket() {
            return;
        }
        match ctx.byte() {
            b':' => url_match(ctx),
            b'w' => www_match(ctx),
            _ => {}
        }
    }

    fn text_marks(&self) -> &[u8] {
        // An email address holds an `@`; text without one has nothing
        // for the pass.
        b"@"
    }

    fn post_process(&self, ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        // Every text node with an `@` is in a marked leaf, when the
        // parse vouches for the list; the walk visits those alone.
        match ctx.marked_leaves() {
            Some(leaves) => {
                for &leaf in leaves {
                    self.scan_tree(ctx, leaf);
                }
            }
            None => self.scan_tree(ctx, ctx.root),
        }
    }
}
