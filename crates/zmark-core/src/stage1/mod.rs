//! Arena-free one-call HTML block-tape pipeline with 64-byte tiled Stage-1
//! SIMD classification (decision 0100).
//!
//! Compiled only when the opt-in `stage1` feature is enabled on
//! non-WebAssembly targets, keeping default builds and both browser
//! WebAssembly bundles untouched (0 bytes Wasm footprint) while preserving
//! `#![forbid(unsafe_code)]` in `zmark-core`.

mod blocks;
mod emit;
mod linkdefs;
#[doc(hidden)]
pub mod parallel_seam;
mod scan_leaf;
mod tape;
mod tile;

use crate::extension::Options;
use crate::inline::InlineSession;
use crate::prepared::GfmMask;

pub(crate) use tape::TapeScratch;
#[doc(hidden)]
pub use tape::TileSize;

/// Converts `src` directly to HTML into `out` via the Stage-1 tiled
/// classifier, Stage-2 16-byte POD block tape, and Stage-3 linear emitter.
///
/// Returns `Some(())` on success, or `None` if an internal 32-bit tape or
/// `rebuilt_buf` bound would overflow (caller clears `out` and falls back
/// transparently to the arena pipeline).
#[allow(clippy::too_many_arguments)]
pub(crate) fn to_html_tape(
    src: &str,
    options: &Options,
    gfm_mask: GfmMask,
    tile_size: TileSize,
    scratch: &mut TapeScratch,
    inline: &mut InlineSession,
    join: &mut String,
    out: &mut String,
) -> Option<()> {
    let link_defs =
        blocks::parse_to_tape(src, options.nesting_limit(), gfm_mask, tile_size, scratch)?;
    emit::emit_tape(
        src, options, gfm_mask, scratch, &link_defs, inline, join, out,
    );
    if !link_defs.is_empty() {
        let pool = &mut scratch.recycled_strings;
        for key in link_defs.into_keys() {
            tape::recycle_string(pool, key);
        }
    }
    Some(())
}
