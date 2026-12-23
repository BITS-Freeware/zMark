//! Loading extension packages for the CLI's commands, and the checks
//! the loaded set must pass before any of it runs.

use std::path::{Path, PathBuf};
use zmark_core::extension::Options;
use zmark_ext_loader::package::Package;

/// Loads each path as an extension package, in order, stopping at the
/// first failure. The error carries the path as given and the loader's
/// one-line message.
///
/// # Errors
///
/// Returns the failing path and the [`LoadError`](zmark_ext_loader::error::LoadError)
/// message when a package cannot be loaded.
pub(crate) fn load(paths: &[PathBuf]) -> Result<Vec<Package>, (PathBuf, String)> {
    let mut loaded = Vec::with_capacity(paths.len());
    for path in paths {
        match zmark_ext_loader::package::load(path) {
            Ok(package) => loaded.push(package),
            Err(error) => return Err((path.clone(), error.to_string())),
        }
    }
    Ok(loaded)
}

/// Prints a load failure the way both commands report it: the path as
/// given, then the loader's message.
pub(crate) fn report_load_failure(path: &Path, message: &str) {
    eprintln!("{}: {message}", path.display());
}

/// Checks the loaded set for duplicate names, declared conflicts, and
/// kinds two packages declare, walking it in load order. The `after`
/// field is ordering information only and is not validated here.
///
/// # Errors
///
/// Returns a one-line message when two packages share a name or a kind,
/// or one package's `conflicts` names another loaded extension.
pub(crate) fn check_names(packages: &[Package]) -> Result<(), String> {
    for (index, package) in packages.iter().enumerate() {
        let name = &package.manifest().extension.name;
        let duplicate = packages[..index]
            .iter()
            .any(|other| other.manifest().extension.name == *name);
        if duplicate {
            return Err(format!("duplicate extension name '{name}'"));
        }
    }
    let names: Vec<&str> = packages
        .iter()
        .map(|package| package.manifest().extension.name.as_str())
        .collect();
    for package in packages {
        check_conflicts(package, &names)?;
    }
    for (index, package) in packages.iter().enumerate() {
        for other in &packages[..index] {
            let kinds = other.manifest().kinds.iter();
            let kinds: Vec<&str> = kinds.map(|entry| entry.kind.as_str()).collect();
            check_kinds(package, &other.manifest().extension.name, &kinds)?;
        }
    }
    Ok(())
}

/// Refuses `package` when its `conflicts` names one of the `loaded`
/// extensions other than itself.
fn check_conflicts(package: &Package, loaded: &[&str]) -> Result<(), String> {
    let own = &package.manifest().extension;
    match own
        .conflicts
        .iter()
        .find(|conflict| **conflict != own.name && loaded.contains(&conflict.as_str()))
    {
        Some(conflict) => Err(format!(
            "extension '{}' conflicts with '{conflict}'",
            own.name
        )),
        None => Ok(()),
    }
}

/// Refuses `package` when it declares one of the `kinds` the extension
/// `other` has: a node's kind is what picks the extension that renders
/// it, so a kind two extensions declared would give one of them the
/// other's nodes.
fn check_kinds(package: &Package, other: &str, kinds: &[&str]) -> Result<(), String> {
    match package
        .manifest()
        .kinds
        .iter()
        .find(|entry| kinds.contains(&entry.kind.as_str()))
    {
        Some(entry) => Err(format!(
            "extensions '{other}' and '{}' both declare the kind '{}'",
            package.manifest().extension.name,
            entry.kind
        )),
        None => Ok(()),
    }
}

/// The parse options for `--builtin NAME` flags and loaded packages:
/// the named built-ins first, in flag order (each name resolved through
/// the shared registry in `zmark-ext`, a bundle's members in its own
/// order, a member already registered skipped), then every package.
///
/// # Errors
///
/// Returns a one-line message for a name no built-in answers to, for a
/// set of packages [`check_names`] refuses, or for a package that has
/// the name of an enabled built-in (two extensions under one name would
/// make `Options::by_name` ambiguous), conflicts with it, or declares a
/// kind of it.
pub(crate) fn options(builtins: &[String], packages: &[Package]) -> Result<Options, String> {
    let mut options = Options::new();
    for name in builtins {
        let Some(added) = zmark_ext::by_name(name) else {
            return Err(format!(
                "unknown built-in '{name}'; valid names: {}",
                zmark_ext::BUILTIN_NAMES.join(", ")
            ));
        };
        for extension in added {
            if options.by_name(extension.name()).is_none() {
                options.extension(extension);
            }
        }
    }
    check_names(packages)?;
    let builtins = options.extensions().to_vec();
    let names: Vec<&str> = builtins.iter().map(|builtin| builtin.name()).collect();
    for package in packages {
        let name = &package.manifest().extension.name;
        if names.contains(&name.as_str()) {
            return Err(format!(
                "extension '{name}' has the name of an enabled built-in"
            ));
        }
        check_conflicts(package, &names)?;
        for builtin in &builtins {
            let kinds = builtin.kinds();
            let kinds: Vec<&str> = kinds.iter().map(|decl| decl.kind.as_str()).collect();
            check_kinds(package, builtin.name(), &kinds)?;
        }
        options.extension(package.extension().clone());
    }
    Ok(options)
}
