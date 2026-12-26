//! Stateful failing `CodeHighlighter` parity and error-latching isolation
//! through `zmark_ffi::safe::render_html` (`html_once`) vs `OwnedDocument::render_html`.

use std::sync::{Arc, Mutex};

use zmark_ffi::safe::{Options, OwnedDocument, render_html};

const DOC: &str = "\
| ~~s~~ | a@b.co |
| - | - |
| 1 | 2 |

```rust
let x = 1;
```

```decline
<raw> & text
```

```fail1
first <boom>
```

> ```fail2
> second <boom>
> ```

```rust
this code block exceeds the 25 byte highlight limit
```
";

#[test]
fn html_once_stateful_failing_highlighter_matches_document_and_isolates_errors() {
    for builtins in [&[][..], &["tables"][..], &["gfm"][..]] {
        for limit in [None, Some(25usize)] {
            let doc_calls = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
            let once_calls = Arc::new(Mutex::new(Vec::<(String, String)>::new()));

            let build_opts = |calls: Arc<Mutex<Vec<(String, String)>>>| {
                let mut opts = Options::new();
                for &name in builtins {
                    opts.enable_builtin(name).expect("valid builtin");
                }
                if let Some(bytes) = limit {
                    opts.set_max_highlight_bytes(bytes);
                }
                opts.set_highlighter(Box::new(move |code, lang| {
                    calls
                        .lock()
                        .unwrap()
                        .push((lang.to_owned(), code.to_owned()));
                    match lang {
                        "rust" => Ok(Some(format!("<hl>{code}</hl>"))),
                        "fail1" => Err("first boom".to_owned()),
                        "fail2" => Err("second boom".to_owned()),
                        _ => Ok(None),
                    }
                }));
                opts
            };

            let doc_opts = build_opts(Arc::clone(&doc_calls));
            let document = OwnedDocument::parse(DOC, Some(&doc_opts)).expect("parse ok");
            let expected_html = document.render_html().expect("render ok");
            let problems = document.problems();
            assert!(
                problems.iter().any(|p| p.message.contains("first boom")),
                "OwnedDocument must latch first highlighter error: {problems:?}"
            );
            assert!(
                !problems.iter().any(|p| p.message.contains("second boom")),
                "first error must win: {problems:?}"
            );

            // `render_html` drives `safe::html_once`: must produce byte-identical
            // HTML, exact single-invocation order/count, and discard/isolate errors
            // so a subsequent clean document on the same `Options` sees no stale error.
            let once_opts = build_opts(Arc::clone(&once_calls));
            let got_html = render_html(DOC, Some(&once_opts)).expect("html_once ok");
            assert_eq!(
                got_html, expected_html,
                "html_once HTML mismatch builtins={builtins:?} limit={limit:?}"
            );
            assert_eq!(
                *once_calls.lock().unwrap(),
                *doc_calls.lock().unwrap(),
                "html_once invocation order/count mismatch builtins={builtins:?} limit={limit:?}"
            );

            // Follow-up clean parse + render on the same `once_opts` must have 0 stale errors!
            let clean_doc = OwnedDocument::parse("```rust\nlet ok = 1;\n```\n", Some(&once_opts))
                .expect("clean parse ok");
            let clean_html = clean_doc.render_html().expect("clean render ok");
            assert_eq!(
                clean_html,
                "<pre><code class=\"language-rust\"><hl>let ok = 1;\n</hl></code></pre>\n"
            );
            assert!(
                clean_doc.problems().is_empty(),
                "error latched in html_once must not leak into subsequent calls: {:?}",
                clean_doc.problems()
            );
        }
    }
}
