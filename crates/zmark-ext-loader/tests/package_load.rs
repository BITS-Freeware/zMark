//! The `package::load` and `io_message` error paths no other suite
//! drives: a missing manifest, an unreadable one, a missing `spec.md`,
//! the success shape, and the cross-platform I/O message helper.

use std::path::Path;

use zmark_ext_loader::error::LoadError;
use zmark_ext_loader::package;

/// A unique temp directory for one test.
fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("zmark-pkg-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp package dir");
    dir
}

fn remove(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

/// A minimal valid tier-1 manifest.
const MANIFEST: &str = "[extension]\n\
     name = \"sample\"\n\
     version = \"1.0.0\"\n\
     format = \"1.0\"\n\
     description = \"d\"\n\
     license = \"MIT\"\n\
     \n\
     [[html_filter]]\n\
     deny = [\"script\"]\n\
     \n";

/// A missing directory declines with the fixed wording for NotFound.
#[test]
fn missing_dir_reports_not_found() {
    let dir = std::env::temp_dir().join(format!("zmark-pkg-absent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let error = package::load(&dir).expect_err("an absent directory must fail");
    assert!(
        error.message.contains("cannot read")
            && error.message.contains("no such file or directory"),
        "the NotFound wording is the cross-platform contract: {}",
        error.message
    );
    assert_eq!(error.span, None, "an I/O failure carries no span");
}

/// A directory whose manifest is a directory (unreadable as a file)
/// declines through the non-NotFound branch. The OS kind differs per
/// platform — Unix reports `Is a directory`, Windows reports
/// `PermissionDenied` — so the test pins only the cross-platform
/// contract: the message names the file and is not the NotFound
/// wording.
#[test]
fn unreadable_manifest_reports_plain_os_text() {
    let dir = temp_dir("unreadable");
    std::fs::create_dir_all(dir.join("extension.toml")).expect("make the manifest a directory");
    let error = package::load(&dir).expect_err("a directory-as-manifest must fail");
    remove(&dir);
    assert!(
        error.message.contains("cannot read"),
        "the message names the file: {}",
        error.message
    );
    assert!(
        !error.message.contains("no such file or directory"),
        "the kind is not NotFound: {}",
        error.message
    );
}

/// A directory without `spec.md` declines after a valid manifest.
#[test]
fn missing_spec_md_declines() {
    let dir = temp_dir("nospec");
    std::fs::write(dir.join("extension.toml"), MANIFEST).expect("write manifest");
    let error = package::load(&dir).expect_err("a package without spec.md must fail");
    remove(&dir);
    assert!(
        error.message.contains("spec.md is missing"),
        "the wording is the contract: {}",
        error.message
    );
}

/// A `spec.md` past the format's 4 MiB declines, from a directory and
/// from memory; one of exactly that size loads.
#[test]
fn an_oversized_spec_md_declines() {
    let limit = 4 * 1024 * 1024;
    let mut spec = "# sample\n".to_owned();
    spec.push_str(&"x".repeat(limit - spec.len()));
    package::load_from_memory(MANIFEST, &spec).expect("a spec of the limit's size loads");
    spec.push('x');
    let expected = "spec.md: 4194305 bytes exceeds the limit of 4194304 bytes (4 MiB)";
    let error = package::load_from_memory(MANIFEST, &spec).expect_err("one byte more must fail");
    assert_eq!(error.message, expected);

    let dir = temp_dir("bigspec");
    std::fs::write(dir.join("extension.toml"), MANIFEST).expect("write manifest");
    std::fs::write(dir.join("spec.md"), &spec).expect("write spec");
    let error = package::load(&dir).expect_err("one byte more must fail");
    remove(&dir);
    assert_eq!(error.message, expected);
}

/// A complete tier-1 package loads: the manifest, the extension object
/// and the root path all round-trip, and the debug output names them.
#[test]
fn complete_package_loads() {
    let dir = temp_dir("happy");
    std::fs::write(dir.join("extension.toml"), MANIFEST).expect("write manifest");
    std::fs::write(dir.join("spec.md"), "# sample\n\nplain\n").expect("write spec");
    let package = package::load(&dir).expect("a complete tier-1 package loads");
    remove(&dir);
    assert_eq!(package.manifest().extension.name, "sample");
    assert_eq!(package.root(), Some(Path::new(&dir)));
    let debug = format!("{package:?}");
    assert!(
        debug.contains("sample") && debug.contains("Package"),
        "the debug output names the package: {debug}"
    );
}

/// A malformed manifest declines through the manifest parser, and the
/// TOML syntax error carries the span it points at.
#[test]
fn malformed_manifest_carries_span() {
    let dir = temp_dir("badtoml");
    std::fs::write(dir.join("extension.toml"), "[extension\n").expect("write manifest");
    let error = package::load(&dir).expect_err("a broken TOML manifest must fail");
    remove(&dir);
    assert!(
        error.span.is_some(),
        "a TOML syntax error carries its span: {:?}",
        error
    );
}

/// `LoadError`'s constructors, Display and Error impl.
#[test]
fn load_error_shape() {
    let plain = LoadError::new("boom");
    assert_eq!(plain.message, "boom");
    assert_eq!(plain.span, None);
    assert_eq!(plain.to_string(), "boom");

    let spanned = LoadError::with_span("boom", 3..7);
    assert_eq!(spanned.message, "boom");
    assert_eq!(spanned.span, Some(3..7));
    assert_eq!(spanned.to_string(), "boom");

    // The type is a std error and round-trips through a Box.
    let boxed: Box<dyn std::error::Error> = Box::new(plain);
    assert_eq!(boxed.to_string(), "boom");
}

/// An oversized `extension.toml` is refused with the 64 KiB limit message.
#[test]
fn an_oversized_manifest_declines() {
    let dir = temp_dir("bigmanifest");
    let limit = 64 * 1024;
    let mut big = MANIFEST.to_owned();
    big.push('#');
    big.push_str(&"x".repeat(limit + 1 - big.len()));
    std::fs::write(dir.join("extension.toml"), &big).expect("write oversized manifest");
    std::fs::write(dir.join("spec.md"), "# sample\n\nplain\n").expect("write spec");
    let error = package::load(&dir).expect_err("oversized manifest must fail");
    remove(&dir);
    assert!(
        error.message.contains("65536 bytes (64 KiB)"),
        "expected 64 KiB limit error: {}",
        error.message
    );
}

/// Symlinks escaping the package directory are refused for `extension.toml`,
/// `spec.md`, and nested component paths.
#[cfg(unix)]
#[test]
fn symlinks_escaping_package_dir_are_refused() {
    use std::os::unix::fs::symlink;

    let outside = temp_dir("outside");
    std::fs::write(outside.join("secret.toml"), MANIFEST).expect("write outside manifest");
    std::fs::write(outside.join("secret.md"), "# outside\n").expect("write outside spec");
    std::fs::write(outside.join("evil.wasm"), b"\0asm").expect("write outside wasm");

    // 1. Escaping extension.toml symlink.
    let dir1 = temp_dir("sym-manifest");
    symlink(outside.join("secret.toml"), dir1.join("extension.toml")).expect("symlink manifest");
    std::fs::write(dir1.join("spec.md"), "# sample\n").expect("write spec");
    let err1 = package::load(&dir1).expect_err("escaping extension.toml symlink must fail");
    remove(&dir1);
    assert!(
        err1.message.contains("escapes") || err1.message.contains("stays inside"),
        "unexpected error: {}",
        err1.message
    );

    // 2. Escaping spec.md symlink.
    let dir2 = temp_dir("sym-spec");
    std::fs::write(dir2.join("extension.toml"), MANIFEST).expect("write manifest");
    symlink(outside.join("secret.md"), dir2.join("spec.md")).expect("symlink spec");
    let err2 = package::load(&dir2).expect_err("escaping spec.md symlink must fail");
    remove(&dir2);
    assert!(
        err2.message.contains("escapes") || err2.message.contains("stays inside"),
        "unexpected error: {}",
        err2.message
    );

    // 3. Escaping wasm component symlink via an intermediate directory symlink.
    #[cfg(feature = "sandbox")]
    {
        let dir3 = temp_dir("sym-wasm");
        let wasm_manifest = "[extension]\n\
             name = \"sample\"\n\
             version = \"1.0.0\"\n\
             format = \"1.0\"\n\
             description = \"d\"\n\
             license = \"MIT\"\n\
             \n\
             [[kinds]]\n\
             kind = \"k\"\n\
             container = false\n\
             inline_text = true\n\
             attrs = []\n\
             \n\
             [wasm]\n\
             path = \"sub/evil.wasm\"\n";
        std::fs::write(dir3.join("extension.toml"), wasm_manifest).expect("write manifest");
        std::fs::write(dir3.join("spec.md"), "# sample\n").expect("write spec");
        symlink(&outside, dir3.join("sub")).expect("symlink subdir");
        let err3 = package::load(&dir3).expect_err("escaping wasm path symlink must fail");
        remove(&dir3);
        assert!(
            err3.message.contains("escapes") || err3.message.contains("stays inside"),
            "unexpected error: {}",
            err3.message
        );
    }

    remove(&outside);
}
