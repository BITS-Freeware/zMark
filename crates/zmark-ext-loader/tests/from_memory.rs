//! Loading a package from memory (decision 0059): the text of its
//! `extension.toml` and `spec.md`, as a binding with no file system
//! holds them. Also the incremental class a declarative manifest
//! derives and a tier-2 manifest declares, and the option declarations
//! the compiled extension exposes.

use zmark_core::extension::{Incremental, OptionValue};
use zmark_ext_loader::{compile, manifest, package};

const SPEC: &str = "# sample\n\n```````````````````````````````` example\n==a==\n.\n<p><mark>a</mark></p>\n````````````````````````````````\n";

fn manifest_with(behavior: &str) -> String {
    format!(
        "[extension]\nname = \"sample\"\nversion = \"1.0.0\"\nformat = \"1.0\"\n\
         description = \"d\"\nlicense = \"MIT\"\n\n{behavior}"
    )
}

const SPAN: &str = "[[kinds]]\nkind = \"mark\"\ncontainer = false\ninline_text = true\nattrs = []\n\n\
    [[inline_span]]\nkind = \"mark\"\nopen = \"==\"\nclose = \"==\"\nhtml = \"<mark>{children}</mark>\"\n";

#[test]
fn a_declarative_package_loads_from_memory_and_renders() {
    let package = package::load_from_memory(&manifest_with(SPAN), SPEC).unwrap();
    assert_eq!(
        package.root(),
        None,
        "a package from memory has no directory"
    );
    assert_eq!(package.manifest().extension.name, "sample");
    let mut options = zmark_core::extension::Options::new();
    options.extension(package.extension().clone());
    let document = zmark_core::parser::parse_with("x ==a== y\n", &options);
    assert_eq!(
        zmark_core::basic_html::render_with(&document, &options),
        "<p>x <mark>a</mark> y</p>\n"
    );
}

#[test]
fn an_invalid_manifest_reports_the_loaders_message() {
    let error = package::load_from_memory("[extension]\nname = \"Bad\"\n", SPEC).unwrap_err();
    assert!(error.message.starts_with("extension."), "{}", error.message);
}

#[test]
fn a_toml_syntax_error_carries_its_span() {
    let error = package::load_from_memory("[extension\n", SPEC).unwrap_err();
    assert!(error.span.is_some(), "{error:?}");
}

#[test]
fn an_empty_spec_is_refused() {
    let error = package::load_from_memory(&manifest_with(SPAN), " \n").unwrap_err();
    assert!(
        error.message.starts_with("spec.md: empty"),
        "{}",
        error.message
    );
}

#[test]
fn a_tier_two_package_is_refused_from_memory() {
    let source = manifest_with(
        "[[kinds]]\nkind = \"k\"\ncontainer = false\ninline_text = true\nattrs = []\n\n\
         [wasm]\npath = \"k.wasm\"\n",
    );
    let error = package::load_from_memory(&source, SPEC).unwrap_err();
    assert!(error.message.starts_with("wasm:"), "{}", error.message);
}

#[test]
fn a_tier_three_package_is_refused_from_memory() {
    let error = package::load_from_memory(&manifest_with("[host]\n"), SPEC).unwrap_err();
    assert!(error.message.starts_with("host:"), "{}", error.message);
}

fn class(behavior: &str) -> Incremental {
    compile::incremental_class(&manifest::parse(&manifest_with(behavior)).unwrap())
}

#[test]
fn declarative_patterns_derive_their_incremental_class() {
    assert_eq!(class(SPAN), Incremental::BlockLocal);
    assert_eq!(
        class(&format!("{SPAN}multiline = false\n")),
        Incremental::BlockLocalPass,
        "a single-line span unwraps across soft breaks in a pass"
    );
    assert_eq!(
        class("[[replace]]\nfrom = \"(c)\"\nto = \"©\"\n"),
        Incremental::BlockLocalPass
    );
    assert_eq!(
        class("[[html_filter]]\ndeny = [\"script\"]\n"),
        Incremental::BlockLocal
    );
    assert_eq!(
        class(
            "[[kinds]]\nkind = \"t\"\ncontainer = false\ninline_text = false\nattrs = []\n\n\
             [[attribute_list]]\nkind = \"t\"\nprefix = \"{:\"\nsuffix = \"}\"\n"
        ),
        Incremental::FullParse,
        "a block attribute list attaches to the block before it"
    );
}

fn wasm_manifest(extra: &str) -> String {
    manifest_with(&format!(
        "[[kinds]]\nkind = \"k\"\ncontainer = false\ninline_text = true\nattrs = []\n\n\
         [wasm]\npath = \"k.wasm\"\n{extra}"
    ))
}

#[test]
fn a_tier_two_manifest_declares_its_incremental_class() {
    let parse =
        |extra: &str| manifest::parse(&wasm_manifest(extra)).map(|m| m.wasm.unwrap().incremental);
    assert_eq!(parse("").unwrap(), Incremental::FullParse);
    assert_eq!(
        parse("incremental = \"block_local\"\n").unwrap(),
        Incremental::BlockLocal
    );
    assert_eq!(
        parse("incremental = \"block_local_pass\"\n").unwrap(),
        Incremental::BlockLocalPass
    );
    let error = parse("incremental = \"whole_tree_pass\"\n").unwrap_err();
    assert!(
        error.message.starts_with("wasm.incremental:"),
        "{}",
        error.message
    );
    assert!(error.span.is_some());
    let error = parse("incremental = 1\n").unwrap_err();
    assert_eq!(error.message, "wasm.incremental: must be a string");
}

#[test]
fn a_compiled_extension_declares_the_manifests_options() {
    let source = manifest_with(&format!(
        "[options.label]\ntype = \"string\"\ndefault = \"hi\"\ndescription = \"d\"\n\n{SPAN}"
    ));
    let package = package::load_from_memory(&source, SPEC).unwrap();
    let decls = package.extension().option_decls();
    assert_eq!(decls.len(), 1);
    assert_eq!(decls[0].name, "label");
    assert_eq!(decls[0].default, OptionValue::String("hi".to_string()));
}

#[test]
fn structural_type_errors_name_the_key() {
    let error = manifest::parse("kinds = 3\n").unwrap_err();
    assert_eq!(error.message, "kinds: must be an array of tables");
    let error = manifest::parse("extension = 3\n").unwrap_err();
    assert_eq!(error.message, "extension: must be a table");
    let error =
        manifest::parse(&manifest_with("[[kinds]]\nkind = \"k\"\nattrs = 5\n")).unwrap_err();
    assert_eq!(error.message, "kinds[0].attrs: must be an array");
    let error = manifest::parse(&format!("options = 1\n{}", manifest_with(SPAN))).unwrap_err();
    assert_eq!(error.message, "options: must be a table");
}
