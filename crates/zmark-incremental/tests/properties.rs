//! Property tests for the incremental update: for every pair of
//! sources and every editor-like edit chain, `Editor::update` either
//! produces a document value-identical to a full parse or falls back
//! to a full parse (trivially identical); a mismatch is a bug. The
//! oracle is the lockstep tree walk from the differential corpus,
//! shared through the corpus's test binary — this file cross-checks
//! the random cases against it.

use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use zmark_core::debug::print as dump_tree;
use zmark_core::extension::Options;
use zmark_core::parser::{parse_document, parse_with};
use zmark_incremental::Editor;

/// Fixed proptest seed, the pattern of `zmark-core/tests/properties.rs`
/// (decision 0041): the seed only stabilizes the safety-net; the
/// deterministic differential corpus carries the real coverage.
const PROPTEST_SEED: u64 = 2026_1123;

/// The tree-and-collections comparison of `tests/differential.rs`
/// (`assert_same`), duplicated here so this file has no cross-test
/// dependency: kinds, attributes, ownership and child counts in a
/// lockstep walk, plus defs, the definition map and problems. Arena
/// sizes are never compared (full parses legitimately keep unreachable
/// block-phase text nodes).
fn assert_same(
    actual: &zmark_core::parser::Document<'_>,
    expected: &zmark_core::parser::Document<'_>,
) {
    assert_eq!(
        dump_tree(&actual.arena, actual.root),
        dump_tree(&expected.arena, expected.root),
        "incremental tree differs from the full parse's tree"
    );
    let mut stack = vec![(actual.root, expected.root)];
    while let Some((a, e)) = stack.pop() {
        assert_eq!(actual.arena.kind(a), expected.arena.kind(e));
        assert_eq!(actual.arena.attrs(a), expected.arena.attrs(e));
        assert_eq!(actual.arena.extension_of(a), expected.arena.extension_of(e));
        let a_kids = actual.arena.children(a);
        let e_kids = expected.arena.children(e);
        assert_eq!(a_kids.len(), e_kids.len());
        for (a_child, e_child) in a_kids.iter().zip(e_kids.iter()) {
            stack.push((*a_child, *e_child));
        }
    }
    assert_eq!(actual.defs, expected.defs, "definitions differ");
    assert_eq!(
        actual.link_defs, expected.link_defs,
        "definition maps differ"
    );
    assert_eq!(actual.problems, expected.problems, "problems differ");
}

/// Splits a document into paragraph blocks (any nonblank text run
/// separated by blank lines) so edits land at block boundaries or
/// inside blocks, whichever the strategy picks.
fn paragraphs(src: &str) -> Vec<String> {
    src.split("\n\n").map(str::to_string).collect()
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        rng_seed: RngSeed::Fixed(PROPTEST_SEED),
        ..ProptestConfig::default()
    })]

    /// One edit per update: the previous document's source, the new
    /// source, nothing else. The update may fall back; it may never
    /// disagree with a full parse.
    #[test]
    fn one_edit_never_disagrees_with_a_full_parse(
        blocks in proplist("[a-zA-Z0-9 ,.:;*_-]{0,20}", 1..8),
        edit_kind in 0usize..4,
        edit_index in any::<usize>(),
        word in "[a-zA-Z]{0,12}",
    ) {
        let old = blocks.join("\n\n");
        let mut parts = paragraphs(&old);
        let at = if parts.is_empty() { 0 } else { edit_index % parts.len() };
        let new = match edit_kind {
            // Append a line inside the chosen paragraph.
            0 => {
                if parts.is_empty() { old.clone() } else {
                    let joined = format!("{}\n{}", parts[at], word);
                    parts[at] = joined;
                    parts.join("\n\n")
                }
            }
            // Replace the chosen paragraph's first word.
            1 => {
                if parts.is_empty() { old.clone() } else {
                    parts[at] = word.clone() + parts[at].strip_prefix(word.as_str()).unwrap_or(&parts[at]);
                    parts.join("\n\n")
                }
            }
            // Delete the chosen paragraph.
            2 => {
                parts.remove(at);
                parts.join("\n\n")
            }
            // Insert a new paragraph before the chosen one.
            _ => {
                parts.insert(at, word.clone());
                parts.join("\n\n")
            }
        };
        if new == old {
            return Ok(());
        }
        let editor = Editor::new(Options::new());
        let previous = parse_document(&old);
        let (document, changed) = editor.update(&previous, &old, &new);
        assert_same(&document, &parse_document(&new));
        let (owned, owned_changed) = editor.update_owned(parse_document(&old), &old, &new);
        assert_same(&owned, &document);
        prop_assert_eq!(owned_changed, changed);
    }

    /// A chain of edits: every link must be value-identical to the
    /// full parse of its source, which is what an editor session
    /// requires of every intermediate state.
    #[test]
    fn an_edit_chain_matches_at_every_step(
        blocks in proplist("[a-zA-Z0-9 ,.:;]{1,16}", 2..5),
        words in proplist("[a-zA-Z]{0,10}", 1..6),
        edit_index in any::<usize>(),
    ) {
        let mut sources = vec![blocks.join("\n\n")];
        for word in words {
            let mut parts = paragraphs(sources.last().expect("nonempty"));
            if parts.is_empty() {
                parts.push(word);
            } else {
                let at = edit_index % parts.len();
                parts[at] = format!("{} {}", parts[at], word);
            }
            sources.push(parts.join("\n\n"));
        }
        let editor = Editor::new(Options::new());
        let mut previous = parse_document(&sources[0]);
        let mut owned = parse_document(&sources[0]);
        for pair in sources.windows(2) {
            if pair[1] == pair[0] {
                continue;
            }
            let (document, _) = editor.update(&previous, &pair[0], &pair[1]);
            assert_same(&document, &parse_document(&pair[1]));
            let (next, _) = editor.update_owned(owned, &pair[0], &pair[1]);
            assert_same(&next, &document);
            owned = next;
            previous = document;
        }
    }
}

/// A strategy producing `Vec<String>`: `size` whitespace-free-ish
/// lines built from the regex, with repetitions allowed. Distinct
/// from `any::<Vec<String>>()` so the sources stay small and the
/// failures shrink to readable paragraph sets.
fn proplist(regex: &str, size: std::ops::Range<usize>) -> impl Strategy<Value = Vec<String>> {
    proptest::collection::vec(regex, size)
}

/// The editor option set of `tests/extensions.rs` with footnotes: every
/// block-local built-in, every pass kind included.
fn editor_options() -> Options {
    let mut options = Options::new();
    for name in [
        "front_matter",
        "gfm",
        "footnotes",
        "math",
        "wiki_links",
        "highlight",
        "heading_identifiers",
        "description_lists",
    ] {
        for extension in zmark_ext::by_name(name).expect("a built-in name") {
            options.extension(extension);
        }
    }
    options
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        rng_seed: RngSeed::Fixed(PROPTEST_SEED),
        ..ProptestConfig::default()
    })]

    /// Edit chains over block-structure syntax, with the editor's
    /// extensions registered (decision 0050) and without: fences,
    /// quotes, lists, table rows, math, wiki links, definitions,
    /// footnotes and headings in random lines, each step inserting or deleting one
    /// line.
    #[test]
    fn a_syntax_edit_chain_matches_at_every_step(
        lines in proplist("( {0,4}|\t)(```|~~~|\\$\\$|> |- |\\* |1\\. |- \\[ \\] |# |\\| |: |<div>|\\[x\\]: /u)?[a-c ~=|\\[\\]$*_<>:^-]{0,8}", 2..12),
        steps in proptest::collection::vec((any::<usize>(), any::<bool>(), "(```|\\$\\$|<!--|-->|---|\\+\\+\\+|===|\\|---\\||\\| a \\||> x|- y|  - y|: z|# a|\\[\\[w\\]\\]|\\[y\\]: /v|\\[\\^1\\]: n|\\[\\^2\\]: m|x\\[\\^1\\] y\\[\\^2\\]|    code|<div>|)"), 1..8),
    ) {
        let mut current: Vec<String> = lines;
        let mut sources = vec![current.join("\n") + "\n"];
        for (at, insert, text) in steps {
            if insert || current.is_empty() {
                let at = at % (current.len() + 1);
                current.insert(at, text);
            } else {
                let at = at % current.len();
                current.remove(at);
            }
            sources.push(current.join("\n") + "\n");
        }
        // The same chain in plain CommonMark: the syntax-rich lines
        // reach block-boundary cases the paragraph generators above
        // never produce.
        for options in [editor_options(), Options::new()] {
            let editor = Editor::new(options.clone());
            let mut previous = parse_with(&sources[0], &options);
            let mut owned = parse_with(&sources[0], &options);
            for pair in sources.windows(2) {
                let (document, changed) = editor.update(&previous, &pair[0], &pair[1]);
                assert_same(&document, &parse_with(&pair[1], &options));
                // The owned chain moves its nodes along instead.
                let (next, owned_changed) = editor.update_owned(owned, &pair[0], &pair[1]);
                assert_same(&next, &document);
                prop_assert_eq!(owned_changed, changed);
                owned = next;
                // The next step builds on this update's own output.
                previous = document;
            }
        }
    }
}
