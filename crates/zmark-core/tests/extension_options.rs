//! Extension option values on the parse options (decision 0059): a
//! value is type-checked against the extension's declaration, and each
//! parse hands every declared option's value to the extension.

use std::sync::{Arc, Mutex};

use zmark_core::extension::{Extension, OptionDecl, OptionError, OptionValue, Options};
use zmark_core::parser::parse_with;

/// Records the values each parse begins with.
struct Probe {
    seen: Mutex<Vec<Vec<(String, OptionValue)>>>,
}

impl Extension for Probe {
    fn name(&self) -> &str {
        "probe"
    }

    fn option_decls(&self) -> Vec<OptionDecl> {
        vec![
            OptionDecl {
                name: "label".to_string(),
                default: OptionValue::String("hi".to_string()),
            },
            OptionDecl {
                name: "strict".to_string(),
                default: OptionValue::Bool(false),
            },
        ]
    }

    fn begin_parse_with(&self, values: &[(String, OptionValue)]) {
        self.seen.lock().unwrap().push(values.to_vec());
    }
}

/// An extension with no options keeps the plain `begin_parse`.
struct Plain {
    begun: Mutex<usize>,
}

impl Extension for Plain {
    fn name(&self) -> &str {
        "plain"
    }

    fn begin_parse(&self) {
        *self.begun.lock().unwrap() += 1;
    }
}

#[test]
fn each_parse_begins_with_the_defaults_and_the_values_set() {
    let probe = Arc::new(Probe {
        seen: Mutex::new(Vec::new()),
    });
    let mut options = Options::new();
    options.extension(probe.clone());
    let _ = parse_with("a\n", &options);
    options
        .set_extension_option("probe", "strict", OptionValue::Bool(true))
        .unwrap();
    let _ = parse_with("a\n", &options);
    let seen = probe.seen.lock().unwrap();
    assert_eq!(
        seen[0],
        vec![
            ("label".to_string(), OptionValue::String("hi".to_string())),
            ("strict".to_string(), OptionValue::Bool(false)),
        ]
    );
    assert_eq!(
        seen[1][1],
        ("strict".to_string(), OptionValue::Bool(true)),
        "the value set replaces the default"
    );
    assert_eq!(
        options.extension_option("probe", "label"),
        Some(OptionValue::String("hi".to_string()))
    );
}

#[test]
fn an_extension_without_options_gets_begin_parse() {
    let plain = Arc::new(Plain {
        begun: Mutex::new(0),
    });
    let mut options = Options::new();
    options.extension(plain.clone());
    let _ = parse_with("a\n", &options);
    assert_eq!(*plain.begun.lock().unwrap(), 1);
}

#[test]
fn a_value_is_checked_against_the_declaration() {
    let mut options = Options::new();
    options.extension(Arc::new(Probe {
        seen: Mutex::new(Vec::new()),
    }));
    let error = options
        .set_extension_option("missing", "label", OptionValue::Bool(true))
        .unwrap_err();
    assert!(matches!(error, OptionError::UnknownExtension { .. }));
    let error = options
        .set_extension_option("probe", "colour", OptionValue::Bool(true))
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "extension `probe` has no option `colour`; valid options: label, strict"
    );
    let error = options
        .set_extension_option("probe", "label", OptionValue::Number(1.0))
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "option `label` of extension `probe` is a string, not a number"
    );
    assert_eq!(
        options.extension_option("probe", "label"),
        Some(OptionValue::String("hi".to_string())),
        "a refused value changes nothing"
    );
}

#[test]
fn a_clone_keeps_the_values() {
    let mut options = Options::new();
    options.extension(Arc::new(Probe {
        seen: Mutex::new(Vec::new()),
    }));
    options
        .set_extension_option("probe", "label", OptionValue::String("x".to_string()))
        .unwrap();
    let cloned = options.clone();
    assert_eq!(
        cloned.extension_option("probe", "label"),
        Some(OptionValue::String("x".to_string()))
    );
}
