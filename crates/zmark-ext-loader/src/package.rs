//! Loading an extension package, from a directory or from memory: read
//! the manifest, validate it, check the package shape, and compile the
//! extension.

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use zmark_core::extension::Extension;

use crate::error::LoadError;

/// `extension.toml` is at most 64 KiB, matching `manifest::MAX_MANIFEST_BYTES`.
const MAX_MANIFEST_BYTES: usize = 64 * 1024;

/// `spec.md` is at most 4 MiB.
const MAX_SPEC_BYTES: usize = 4 * 1024 * 1024;

/// A loaded extension package: the validated manifest, the compiled
/// extension object, and the package's location when it came from a
/// directory.
pub struct Package {
    manifest: crate::types::Manifest,
    extension: Arc<dyn Extension>,
    root: Option<PathBuf>,
}

impl std::fmt::Debug for Package {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Package")
            .field("name", &self.manifest.extension.name)
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl Package {
    /// The validated manifest.
    pub fn manifest(&self) -> &crate::types::Manifest {
        &self.manifest
    }

    /// The compiled extension object, ready to register with parser
    /// options.
    pub fn extension(&self) -> &Arc<dyn Extension> {
        &self.extension
    }

    /// The package directory the manifest was loaded from, `None` for
    /// a package loaded from memory.
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Reads the package's `spec.md` from its directory, verifying
    /// containment inside the package root and enforcing the 4 MiB cap
    /// before UTF-8 decoding.
    ///
    /// # Errors
    /// Returns a [`LoadError`] if the package was loaded from memory,
    /// `spec.md` escapes the package directory via symlink, cannot be
    /// read, exceeds 4 MiB, or is not valid UTF-8.
    pub fn read_spec(&self) -> Result<String, LoadError> {
        let Some(dir) = self.root.as_deref() else {
            return Err(LoadError::new("package has no directory root"));
        };
        read_spec_from_dir(dir)
    }
}

/// Resolves `rel` inside `dir` (whose canonical path is `canon_root`),
/// checking every path component so no symlink escapes `canon_root`.
fn resolve_inside(
    dir: &Path,
    canon_root: &Path,
    rel: &Path,
    label: &str,
) -> Result<Result<PathBuf, std::io::Error>, LoadError> {
    let mut cur = dir.to_path_buf();
    for component in rel.components() {
        let Component::Normal(part) = component else {
            return Err(LoadError::new(format!(
                "{label}: path escapes the package directory"
            )));
        };
        cur.push(part);
        let meta = match std::fs::symlink_metadata(&cur) {
            Ok(meta) => meta,
            Err(error) => return Ok(Err(error)),
        };
        if meta.file_type().is_symlink() || meta.is_dir() {
            let resolved = match std::fs::canonicalize(&cur) {
                Ok(path) => path,
                Err(error) => return Ok(Err(error)),
            };
            if !resolved.starts_with(canon_root) {
                return Err(LoadError::new(format!(
                    "{label}: path escapes the package directory"
                )));
            }
        }
    }
    let canon = match std::fs::canonicalize(&cur) {
        Ok(path) => path,
        Err(error) => return Ok(Err(error)),
    };
    if !canon.starts_with(canon_root) {
        return Err(LoadError::new(format!(
            "{label}: path escapes the package directory"
        )));
    }
    Ok(Ok(canon))
}

/// Reads at most `limit + 1` bytes from `path`. Returns `Ok(Ok(bytes))`
/// when within `limit`, or `Ok(Err(reported_size))` when over `limit`.
fn read_bounded_bytes(path: &Path, limit: usize) -> Result<Result<Vec<u8>, u64>, std::io::Error> {
    let file = std::fs::File::open(path)?;
    let mut bytes = Vec::new();
    (&file)
        .take((limit as u64).saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        let reported = file
            .metadata()
            .map(|meta| meta.len().max(bytes.len() as u64))
            .unwrap_or(bytes.len() as u64);
        return Ok(Err(reported));
    }
    Ok(Ok(bytes))
}

/// Reads `spec.md` from `dir` with symlink-containment and 4 MiB bounds.
fn read_spec_from_dir(dir: &Path) -> Result<String, LoadError> {
    let canon_root = std::fs::canonicalize(dir).map_err(|error| {
        LoadError::new(format!(
            "cannot read {}: {}",
            dir.join("spec.md").display(),
            crate::error::io_message(&error)
        ))
    })?;
    let spec_path = dir.join("spec.md");
    let canon_spec = match resolve_inside(dir, &canon_root, Path::new("spec.md"), "spec.md")? {
        Ok(path) => path,
        Err(error) => {
            return Err(LoadError::new(format!(
                "cannot read {}: {}",
                spec_path.display(),
                crate::error::io_message(&error)
            )));
        }
    };
    let bytes = match read_bounded_bytes(&canon_spec, MAX_SPEC_BYTES) {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(size)) => {
            check_spec_size(usize::try_from(size).unwrap_or(usize::MAX))?;
            unreachable!("size exceeded MAX_SPEC_BYTES")
        }
        Err(error) => {
            return Err(LoadError::new(format!(
                "cannot read {}: {}",
                spec_path.display(),
                crate::error::io_message(&error)
            )));
        }
    };
    String::from_utf8(bytes)
        .map_err(|error| LoadError::new(format!("cannot read {}: {error}", spec_path.display())))
}

/// Builds the package's extension object: a tier-2 manifest loads its
/// component into the sandbox (with the `sandbox` feature) or refuses
/// clearly (without it); a tier-1 or tier-3 manifest compiles as
/// before. The tier-2 path also runs the component's load-time check,
/// so a package that cannot initialize fails to load, not at first
/// parse.
fn build_extension(
    manifest: &crate::types::Manifest,
    dir: &Path,
    canon_root: &Path,
) -> Result<Arc<dyn Extension>, LoadError> {
    match &manifest.wasm {
        Some(wasm) => {
            #[cfg(feature = "sandbox")]
            {
                load_wasm_extension(manifest, wasm, dir, canon_root)
            }
            #[cfg(not(feature = "sandbox"))]
            {
                let _ = (wasm, dir, canon_root);
                Err(LoadError::new(
                    "wasm.path: the package declares a tier-2 WebAssembly component, but \
                     this build was compiled without the `sandbox` feature; rebuild the \
                     loader with --features sandbox to run tier-2 packages"
                        .to_string(),
                ))
            }
        }
        None => Ok(crate::compile::compile(manifest.clone())),
    }
}

/// Loads a tier-2 package's component from its file, checks it, and
/// wraps it in the adapter. Only compiled with the `sandbox` feature.
#[cfg(feature = "sandbox")]
fn load_wasm_extension(
    manifest: &crate::types::Manifest,
    wasm: &crate::types::Wasm,
    dir: &Path,
    canon_root: &Path,
) -> Result<Arc<dyn Extension>, LoadError> {
    let component_path = match resolve_inside(dir, canon_root, Path::new(&wasm.path), "wasm.path")?
    {
        Ok(path) => path,
        Err(error) => {
            return Err(LoadError::new(format!(
                "sandbox extension hook `load`: cannot read component: {}",
                crate::error::io_message(&error)
            )));
        }
    };
    let extension =
        crate::sandbox::SandboxExtension::load(&component_path, wasm.fuel, wasm.memory_pages)
            .map_err(|error| LoadError::new(error.to_string()))?;
    extension
        .check()
        .map_err(|error| LoadError::new(format!("component fails its load-time check: {error}")))?;
    Ok(Arc::new(crate::adapter::WasmExtension::new(
        manifest.clone(),
        extension,
    )))
}

/// Loads a package from a directory. The directory must contain
/// `extension.toml` (the manifest) and `spec.md` (the conformance
/// examples); a tier-2 package additionally carries the component named
/// by its `[wasm]` table, checked for presence here when the sandbox
/// feature is enabled.
///
/// # Errors
/// A missing or unreadable manifest, a manifest that fails validation,
/// a missing or oversized `spec.md`, a symlink escaping the package
/// directory, or (with the sandbox feature) a missing, unloadable or
/// failed-check component all return a [`LoadError`] describing the
/// first problem in validation order.
pub fn load(dir: &Path) -> Result<Package, LoadError> {
    let manifest_path = dir.join("extension.toml");
    let canon_root = std::fs::canonicalize(dir).map_err(|error| {
        LoadError::new(format!(
            "cannot read {}: {}",
            manifest_path.display(),
            crate::error::io_message(&error)
        ))
    })?;
    let canon_manifest = match resolve_inside(
        dir,
        &canon_root,
        Path::new("extension.toml"),
        "extension.toml",
    )? {
        Ok(path) => path,
        Err(error) => {
            return Err(LoadError::new(format!(
                "cannot read {}: {}",
                manifest_path.display(),
                crate::error::io_message(&error)
            )));
        }
    };
    let manifest_bytes = match read_bounded_bytes(&canon_manifest, MAX_MANIFEST_BYTES) {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(size)) => {
            return Err(LoadError::new(format!(
                "manifest: {size} bytes exceeds the limit of {MAX_MANIFEST_BYTES} bytes (64 KiB)"
            )));
        }
        Err(error) => {
            return Err(LoadError::new(format!(
                "cannot read {}: {}",
                manifest_path.display(),
                crate::error::io_message(&error)
            )));
        }
    };
    let source = String::from_utf8(manifest_bytes).map_err(|error| {
        LoadError::new(format!("cannot read {}: {error}", manifest_path.display()))
    })?;
    let manifest = crate::manifest::parse(&source)?;

    let canon_spec = match resolve_inside(dir, &canon_root, Path::new("spec.md"), "spec.md")? {
        Ok(path) if path.is_file() => path,
        Ok(_) => {
            return Err(LoadError::new(format!(
                "package {}: spec.md is missing; every package ships its \
                 conformance examples",
                dir.display()
            )));
        }
        Err(_) => {
            return Err(LoadError::new(format!(
                "package {}: spec.md is missing; every package ships its \
                 conformance examples",
                dir.display()
            )));
        }
    };
    let spec_file = std::fs::File::open(&canon_spec).map_err(|error| {
        LoadError::new(format!(
            "cannot read {}: {}",
            dir.join("spec.md").display(),
            crate::error::io_message(&error)
        ))
    })?;
    let read = std::io::copy(
        &mut (&spec_file).take((MAX_SPEC_BYTES as u64).saturating_add(1)),
        &mut std::io::sink(),
    )
    .map_err(|error| {
        LoadError::new(format!(
            "cannot read {}: {}",
            dir.join("spec.md").display(),
            crate::error::io_message(&error)
        ))
    })?;
    if read > MAX_SPEC_BYTES as u64 {
        let reported = spec_file
            .metadata()
            .map(|meta| meta.len().max(read))
            .unwrap_or(read);
        check_spec_size(usize::try_from(reported).unwrap_or(usize::MAX))?;
    }

    let extension = build_extension(&manifest, dir, &canon_root)?;
    Ok(Package {
        manifest,
        extension,
        root: Some(dir.to_path_buf()),
    })
}

/// Refuses a `spec.md` past the format's size limit.
fn check_spec_size(bytes: usize) -> Result<(), LoadError> {
    if bytes > MAX_SPEC_BYTES {
        return Err(LoadError::new(format!(
            "spec.md: {bytes} bytes exceeds the limit of {MAX_SPEC_BYTES} bytes (4 MiB)"
        )));
    }
    Ok(())
}

/// Loads a package from memory: the text of its `extension.toml` and
/// of its `spec.md`, as a host that has no file system (a browser, a
/// sandboxed app) holds them. Every binding calls this; the core never
/// reads a file (decision 0059).
///
/// Only the declarative tier loads this way. A tier-2 manifest names a
/// component file, and a tier-3 manifest needs host callbacks; both are
/// refused with a message saying how to load them instead.
///
/// # Errors
/// A manifest that fails validation, an empty or oversized `spec.md`, or a manifest
/// of another tier returns a [`LoadError`] describing the first
/// problem in validation order.
pub fn load_from_memory(manifest: &str, spec: &str) -> Result<Package, LoadError> {
    let manifest = crate::manifest::parse(manifest)?;
    check_spec_size(spec.len())?;
    if spec.trim().is_empty() {
        return Err(LoadError::new(
            "spec.md: empty; every package ships its conformance examples",
        ));
    }
    if manifest.wasm.is_some() {
        return Err(LoadError::new(
            "wasm: a tier-2 package runs a WebAssembly component, which loads \
             only from a package directory in a native build with the sandbox \
             feature; load it with package::load",
        ));
    }
    if manifest.host {
        return Err(LoadError::new(
            "host: a tier-3 package needs host callbacks; register them as a \
             host extension instead of loading the manifest",
        ));
    }
    Ok(Package {
        extension: crate::compile::compile(manifest.clone()),
        manifest,
        root: None,
    })
}
