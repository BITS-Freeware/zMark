//! Serial `CodeHighlighter` parity and error-latching tests across
//! `basic_html::render_with`, `stage1` (all `GfmMask` subsets), and
//! non-`stage1` `native-gfm` (`GfmMask::ALL`).

use std::sync::{Arc, Mutex};

use zmark_core::Session;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{CodeHighlighter, Options};
use zmark_core::parser::parse_with;

type CallLog = Arc<Mutex<Vec<(String, String)>>>;

struct StatefulFailingHighlighter {
    calls: CallLog,
    error: Mutex<Option<String>>,
}

impl StatefulFailingHighlighter {
    fn new(calls: CallLog) -> Self {
        Self {
            calls,
            error: Mutex::new(None),
        }
    }
}

impl CodeHighlighter for StatefulFailingHighlighter {
    fn highlight(&self, code: &str, language: &str) -> Option<String> {
        self.calls
            .lock()
            .unwrap()
            .push((language.to_owned(), code.to_owned()));
        match language {
            "rust" => Some(format!("<span class=\"hl-rs\">{code}</span>")),
            "decline" => None,
            "fail1" => {
                let mut slot = self.error.lock().unwrap();
                slot.get_or_insert_with(|| format!("first failure on {language}"));
                None
            }
            "fail2" => {
                let mut slot = self.error.lock().unwrap();
                slot.get_or_insert_with(|| format!("second failure on {language}"));
                None
            }
            _ => Some(format!("<hl data-lang=\"{language}\">{code}</hl>")),
        }
    }

    fn instance(&self) -> Option<Arc<dyn CodeHighlighter>> {
        Some(Arc::new(Self::new(Arc::clone(&self.calls))))
    }

    fn take_error(&self) -> Option<String> {
        self.error.lock().unwrap().take()
    }
}

const HIGHLIGHT_DOC: &str = "\
# Highlighting & GFM

| a | b |
| - | - |
| ~~s~~ | a@b.co |

- [x] task ~~done~~

```rust
let a = 1;
```

```decline
plain <escaped> & code
```

```fail1
boom <1> & first
```

> ```rust
> let quoted = 2;
> ```
>
> ```fail2
> boom <2> & second
> ```

```
no info string
```

    indented code block

```rust
this fenced block is deliberately longer than the thirty byte limit for max_highlight_bytes
```
";

fn options_for_mask(mask: u8, limit: Option<usize>) -> (Options, CallLog) {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let hl = Arc::new(StatefulFailingHighlighter::new(Arc::clone(&calls)));
    let mut opts = Options::new();
    for bit in 0..5 {
        if (mask & (1u8 << bit)) != 0 {
            let ext = match bit {
                0 => zmark_ext::tables(),
                1 => zmark_ext::strikethrough(),
                2 => zmark_ext::autolink(),
                3 => zmark_ext::tasklist(),
                4 => zmark_ext::tagfilter(),
                _ => unreachable!(),
            };
            opts.extension(ext);
        }
    }
    opts.highlighter(hl);
    if let Some(bytes) = limit {
        opts.max_highlight_bytes(bytes);
    }
    (opts, calls)
}

#[test]
fn stateful_failing_highlighter_matches_tree_across_gfm_masks_and_limits() {
    let masks: [u8; 6] = [
        0b0_0000, // NONE (plain CommonMark)
        0b0_0001, // TABLES only (Cm2Mask)
        0b0_1001, // TABLES | TASKLIST (Cm2Mask)
        0b0_0110, // STRIKETHROUGH | AUTOLINK (Gfm4Mask)
        0b1_0001, // TABLES | TAGFILTER (Cm2Mask)
        0b1_1111, // ALL
    ];

    let mut session = Session::new();

    for &mask in &masks {
        for limit in [None, Some(30usize)] {
            // 1. Tree oracle (`parse_with` + `render_with`).
            let (tree_opts, tree_calls) = options_for_mask(mask, limit);
            let doc = parse_with(HIGHLIGHT_DOC, &tree_opts);
            let expected_html = render_with(&doc, &tree_opts);
            let expected_calls = tree_calls.lock().unwrap().clone();
            let expected_err = tree_opts.code_highlighter().and_then(|h| h.take_error());
            assert_eq!(
                expected_err.as_deref(),
                Some("first failure on fail1"),
                "first error must win"
            );
            assert_eq!(
                expected_calls.len(),
                if limit.is_some() { 5 } else { 6 },
                "exact single-invocation count (limit={limit:?})"
            );

            // 2. `Session::to_html`.
            let (sess_opts, sess_calls) = options_for_mask(mask, limit);
            #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
            let before_native = session.native_gfm_call_count();

            let sess_html = session
                .to_html(HIGHLIGHT_DOC, &sess_opts)
                .expect("session ok")
                .to_owned();
            let got_sess_calls = sess_calls.lock().unwrap().clone();
            let got_sess_err = sess_opts.code_highlighter().and_then(|h| h.take_error());

            assert_eq!(
                sess_html, expected_html,
                "Session::to_html HTML mismatch mask={mask:#07b} limit={limit:?}"
            );
            assert_eq!(
                got_sess_calls, expected_calls,
                "Session::to_html invocation order/count mismatch mask={mask:#07b} limit={limit:?}"
            );
            assert_eq!(
                got_sess_err, expected_err,
                "Session::to_html error latch mismatch mask={mask:#07b} limit={limit:?}"
            );

            #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
            {
                let expect_native = if zmark_core::native_gfm::HAS_STAGE1 {
                    mask != 0
                } else {
                    mask == 0b1_1111
                };
                if expect_native {
                    assert_eq!(
                        session.native_gfm_call_count(),
                        before_native + 1,
                        "expected native fast path with CodeHighlighter for mask={mask:#07b}"
                    );
                } else {
                    assert_eq!(
                        session.native_gfm_call_count(),
                        before_native,
                        "unexpected native fast path for mask={mask:#07b}"
                    );
                }
            }

            // 3. One-off `zmark_core::to_html`.
            let (one_opts, one_calls) = options_for_mask(mask, limit);
            let one_html = zmark_core::to_html(HIGHLIGHT_DOC, &one_opts).expect("one-off ok");
            assert_eq!(
                one_html, expected_html,
                "to_html HTML mismatch mask={mask:#07b} limit={limit:?}"
            );
            assert_eq!(
                *one_calls.lock().unwrap(),
                expected_calls,
                "to_html invocation mismatch mask={mask:#07b} limit={limit:?}"
            );
            assert_eq!(
                one_opts.code_highlighter().and_then(|h| h.take_error()),
                expected_err
            );
        }
    }
}
