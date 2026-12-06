//! A whole-tree pass that runs again over a tree it already settled
//! changes nothing (decision 0068). An incremental update runs the
//! whole-tree passes over the mounted prefix again and reports as
//! changed only the blocks whose nodes differ afterwards, so a pass
//! that rebuilt equal nodes would mark unchanged blocks as changed.

use zmark_core::extension::{Options, TreeCtx};
use zmark_core::parser::parse_with;

const SOURCES: &[&str] = &[
    // A broken reference renders as the literal text it was written as.
    "text[^n]\n\n  indented para\n\n# Heading\n\ntext[^n]\n",
    "A[^b] and[^a] then[^b] and[^zz].\n\n[^a]: Note a.\n\n    [^n]: nested\n\n[^b]: Note b.\n\n[^u]: unused\n",
    "# Intro\n\n## Intro\n\n> # Quoted *Head*\n\n- # In a list\n\nSetext\n===\n",
    "---\ntitle: x\n---\n\n| a | b |\n|---|---|\n| [^x] | ~~y~~ |\n\n[^x]: note\n\nwww.example.com\n",
];

#[test]
fn a_second_run_writes_nothing() {
    let mut options = Options::new();
    for extension in zmark_ext::by_name("all").expect("the built-in set") {
        options.extension(extension);
    }
    for source in SOURCES {
        let mut document = parse_with(source, &options);
        document.arena.track_changes();
        let mut problems = Vec::new();
        for extension in options.extensions() {
            let mut ctx = TreeCtx {
                arena: &mut document.arena,
                root: document.root,
                source,
                options: &options,
                problems: &mut problems,
            };
            extension.post_process(&mut ctx);
        }
        let changes = document.arena.take_changes();
        assert!(changes.is_empty(), "{source:?}: {changes:?}");
        assert_eq!(problems, document.problems, "{source:?}");
    }
}
