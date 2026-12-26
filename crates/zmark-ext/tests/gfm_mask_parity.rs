//! Exhaustive `GfmMask(u8)` parity & trust-identity torture suite (decision 0099 amendment).
//!
//! Covers:
//! - All 32 bitmasks (`0..=31`) across all three `RawHtml` policies (`Allow`, `Escape`, `Omit`)
//! - All 325 ordered distinct-extension permutations (`1..=5` extensions)
//! - Duplicate registration rejection
//! - Mutated-option and `reference_code_span_memo` rejection
//! - Delegating spoof wrapper rejection (`SpoofDelegate*`) for all 5 GFM extensions
//! - Strict activation assertions for `stage1` (all 31 non-empty subsets) vs non-`stage1`
//!   `native-gfm` (`GfmMask::ALL` only).

use std::sync::Arc;

use zmark_core::Session;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    Extension, Incremental, KindDecl, OptionDecl, OptionValue, Options, RawHtml,
};
use zmark_core::parser::parse_with;

const TORTURE_DOC: &str = "\
# Heading ~~strike~~ www.x.co a@b.co <title>t</title>

| ~~s~~ | www.x.co | a@b.co | <title> |
| :--- | :---: | ---: | --- |
| a\\|b | c\\\\|d | a&#64;b.co | *em* |
| **strong** | `code` | [lbl](https://example.com) | mod_0_0 |
| _flank_ | ~*a*~ | <script>x</script> | ~~del~~ |

- [x] ~~s~~
- [ ] www.x.co and a@b.co and a&#64;b.co
- [X] <title>t</title> and *em*
  - [x] nested ~~item~~

> <script>alert(1)</script>
> <textarea>raw</textarea>
> <title>in-quote</title>
> <style>body{}</style>
> <xmp>x</xmp>
> <iframe src=\"x\"></iframe>
> <noembed>n</noembed>
> <noframes>f</noframes>
> <plaintext>p

<script>
top-level-script
</script>

<textarea>
top-level-textarea
</textarea>

<title>top-level-title</title>

Inline raw: <script>a</script> <textarea>b</textarea> <title>c</title> <b>kept</b>

Paragraph with ~*a*~ and ~single~ and ~~double~~ and ~~~triple~~~ and https://example.com/(a) and www.x.co and a@b.co and a&#64;b.co.

Links and images: [a@b.co ~~s~~ www.x.co](https://example.com) and ![~~alt~~ a@b.co](/img.png) and [ref][r1] and [r2].

```rust
let x = \"~~s~~ www.x.co a@b.co <script>\";
```

    indented code ~~s~~ www.x.co <title>

[r1]: /ref-one \"Ref Title\"
[r2]: /ref&amp;two \"Ref &amp; Two\"
";

fn tree_html(src: &str, options: &Options) -> String {
    render_with(&parse_with(src, options), options)
}

fn ext_by_bit(bit: usize) -> Arc<dyn Extension> {
    match bit {
        0 => zmark_ext::tables(),
        1 => zmark_ext::strikethrough(),
        2 => zmark_ext::autolink(),
        3 => zmark_ext::tasklist(),
        4 => zmark_ext::tagfilter(),
        _ => unreachable!("only 5 GFM extensions"),
    }
}

fn options_for_mask(mask: u8, policy: RawHtml) -> Options {
    let mut opts = Options::new();
    opts.raw_html(policy);
    for bit in 0..5 {
        if (mask & (1u8 << bit)) != 0 {
            opts.extension(ext_by_bit(bit));
        }
    }
    opts
}

fn options_for_order(order: &[usize]) -> Options {
    let mut opts = Options::new();
    for &bit in order {
        opts.extension(ext_by_bit(bit));
    }
    opts
}

fn generate_nonempty_permutations() -> Vec<Vec<usize>> {
    fn rec(used: u8, cur: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        if !cur.is_empty() {
            out.push(cur.clone());
        }
        if cur.len() == 5 {
            return;
        }
        for bit in 0..5 {
            if (used & (1u8 << bit)) == 0 {
                cur.push(bit);
                rec(used | (1u8 << bit), cur, out);
                cur.pop();
            }
        }
    }
    let mut out = Vec::with_capacity(325);
    let mut cur = Vec::with_capacity(5);
    rec(0, &mut cur, &mut out);
    assert_eq!(out.len(), 325, "5 + 20 + 60 + 120 + 120 = 325");
    out
}

#[test]
fn all_32_gfm_bitmasks_match_tree_across_all_raw_html_policies() {
    let mut session = Session::new();
    for policy in [RawHtml::Allow, RawHtml::Escape, RawHtml::Omit] {
        for mask in 0u8..=31 {
            let opts = options_for_mask(mask, policy);
            let expected = tree_html(TORTURE_DOC, &opts);

            #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
            let before_native = session.native_gfm_call_count();

            let got = session
                .to_html(TORTURE_DOC, &opts)
                .expect("render ok")
                .to_owned();
            assert_eq!(
                got, expected,
                "Session::to_html mismatch for mask={mask:#07b} policy={policy:?}"
            );

            let one_off = zmark_core::to_html(TORTURE_DOC, &opts).expect("one-off ok");
            assert_eq!(
                one_off, expected,
                "to_html mismatch for mask={mask:#07b} policy={policy:?}"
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
                        "expected native GFM activation for mask={mask:#07b} (has_stage1={})",
                        zmark_core::native_gfm::HAS_STAGE1
                    );
                } else {
                    assert_eq!(
                        session.native_gfm_call_count(),
                        before_native,
                        "unexpected native GFM activation for mask={mask:#07b} (has_stage1={})",
                        zmark_core::native_gfm::HAS_STAGE1
                    );
                }
            }
        }
    }
}

#[test]
fn all_325_distinct_gfm_permutations_match_tree_and_activation_rules() {
    let perms = generate_nonempty_permutations();
    let mut session = Session::new();

    for order in &perms {
        let opts = options_for_order(order);
        let expected = tree_html(TORTURE_DOC, &opts);

        #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
        let before_native = session.native_gfm_call_count();

        let got = session
            .to_html(TORTURE_DOC, &opts)
            .expect("render ok")
            .to_owned();
        assert_eq!(got, expected, "permutation mismatch for order={order:?}");

        #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
        {
            let expect_native = if zmark_core::native_gfm::HAS_STAGE1 {
                true
            } else {
                order.len() == 5
            };
            if expect_native {
                assert_eq!(
                    session.native_gfm_call_count(),
                    before_native + 1,
                    "expected native GFM activation for order={order:?}"
                );
            } else {
                assert_eq!(
                    session.native_gfm_call_count(),
                    before_native,
                    "non-stage1 must reject partial subset order={order:?}"
                );
            }
        }
    }
}

#[test]
fn duplicates_mutated_options_and_spoof_delegates_are_rejected_with_exact_parity() {
    struct OptionBearingExt;
    impl Extension for OptionBearingExt {
        fn name(&self) -> &str {
            "option-bearing"
        }
        fn option_decls(&self) -> Vec<OptionDecl> {
            vec![OptionDecl {
                name: "enabled".into(),
                default: OptionValue::Bool(false),
            }]
        }
        fn inline_from_scan(&self) -> bool {
            true
        }
    }

    struct SpoofDelegate(Arc<dyn Extension>);
    impl Extension for SpoofDelegate {
        #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
        fn native_gfm_token(&self) -> Option<zmark_core::native_gfm::NativeGfmToken<'_>> {
            self.0.native_gfm_token()
        }
        fn name(&self) -> &str {
            self.0.name()
        }
        fn kinds(&self) -> Vec<KindDecl> {
            self.0.kinds()
        }
        fn block_start_bytes(&self) -> Option<&[u8]> {
            self.0.block_start_bytes()
        }
        fn inline_from_scan(&self) -> bool {
            self.0.inline_from_scan()
        }
        fn stream_kinds(&self) -> Vec<String> {
            self.0.stream_kinds()
        }
        fn incremental(&self) -> Incremental {
            self.0.incremental()
        }
    }

    let mut session = Session::new();

    // 1. Duplicate canonical extensions (both 2-element and 6-element).
    for bit in 0..5 {
        let mut dup2 = Options::new();
        dup2.extension(ext_by_bit(bit)).extension(ext_by_bit(bit));

        let mut dup6 = options_for_mask(0b1_1111, RawHtml::Allow);
        dup6.extension(ext_by_bit(bit));

        for (label, opts) in [("dup2", dup2), ("dup6", dup6)] {
            #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
            let before = session.native_gfm_call_count();
            let got = session.to_html(TORTURE_DOC, &opts).expect("ok").to_owned();
            assert_eq!(got, tree_html(TORTURE_DOC, &opts), "{label} bit={bit}");
            #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
            assert_eq!(
                session.native_gfm_call_count(),
                before,
                "{label} bit={bit} must not promote"
            );
        }
    }

    // 2. Mutated extension option + `reference_code_span_memo(true)`.
    let mut mutated = options_for_mask(0b1_1111, RawHtml::Allow);
    mutated.extension(Arc::new(OptionBearingExt));
    mutated
        .set_extension_option("option-bearing", "enabled", OptionValue::Bool(true))
        .expect("set option");

    let mut ref_memo = options_for_mask(0b1_1111, RawHtml::Allow);
    ref_memo.reference_code_span_memo(true);

    for (label, opts) in [("mutated_opt", mutated), ("ref_memo", ref_memo)] {
        #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
        let before = session.native_gfm_call_count();
        let got = session.to_html(TORTURE_DOC, &opts).expect("ok").to_owned();
        assert_eq!(got, tree_html(TORTURE_DOC, &opts), "{label}");
        #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
        assert_eq!(
            session.native_gfm_call_count(),
            before,
            "{label} must not promote"
        );
    }

    // 3. Delegating spoof wrappers for ALL 5 canonical GFM extensions (alone and in a 5-pack).
    for bit in 0..5 {
        let mut spoof_single = Options::new();
        spoof_single.extension(Arc::new(SpoofDelegate(ext_by_bit(bit))));

        let mut spoof_five = Options::new();
        for other in 0..5 {
            if other == bit {
                spoof_five.extension(Arc::new(SpoofDelegate(ext_by_bit(bit))));
            } else {
                spoof_five.extension(ext_by_bit(other));
            }
        }

        for (label, opts) in [("spoof_single", spoof_single), ("spoof_five", spoof_five)] {
            #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
            let before = session.native_gfm_call_count();
            let got = session.to_html(TORTURE_DOC, &opts).expect("ok").to_owned();
            assert_eq!(got, tree_html(TORTURE_DOC, &opts), "{label} bit={bit}");
            #[cfg(all(feature = "native-gfm", not(target_family = "wasm")))]
            assert_eq!(
                session.native_gfm_call_count(),
                before,
                "{label} bit={bit} must not promote"
            );
        }
    }
}
