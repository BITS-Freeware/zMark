//! Tests that build the manifest data model directly. Its types are
//! `#[non_exhaustive]` so that a minor version of the extension format
//! can add fields (decision 0069), which only code inside this crate
//! may construct; these tests therefore run as unit tests, reaching the
//! crate through the `zmark_ext_loader` name as integration tests do.

mod compile;
mod decl_block;
mod decl_inline;
mod manifest;

#[cfg(feature = "sandbox")]
mod adapter;
#[cfg(feature = "sandbox")]
mod hostile;
