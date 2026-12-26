//! Loads zMark extensions in the standard, versioned extension format,
//! including the WebAssembly sandbox for tier-2 extensions.
//!
//! See `docs/extensions/format.md` for the format this crate implements.
//! The sandbox (an optional feature, backed by a WebAssembly runtime) runs
//! extensions with no imports beyond the defined interface, a fuel limit and
//! a memory limit, so a hostile extension is stopped cleanly instead of
//! hanging or exhausting the host.

pub mod compile;
#[doc(hidden)]
pub mod decl_block;
#[doc(hidden)]
pub mod decl_inline;
pub mod error;
pub mod manifest;
pub mod package;
pub(crate) mod template;
pub mod types;

#[cfg(feature = "sandbox")]
pub mod sandbox;

#[cfg(feature = "sandbox")]
pub mod adapter;

// The unit tests name the crate the way integration tests do.
#[cfg(test)]
extern crate self as zmark_ext_loader;
#[cfg(test)]
mod tests;
