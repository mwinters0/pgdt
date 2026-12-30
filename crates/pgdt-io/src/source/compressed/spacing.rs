//! The plaintext spacing every codec placing checkpoints shares: a leaf,
//! so a codec's index can state its rule against it without reaching the
//! codec that decodes it.

use std::num::NonZeroU64;

/// The plaintext spacing a forward pass places a checkpoint at the first
/// place a decode resumes at or after each multiple of — for gzip a deflate
/// block boundary, or inside a static block before a symbol; for lz4 a
/// block's header or a frame's start; for zstd a block boundary or a frame's
/// start, twelve windows apart where that is wider, a parcel start alone at each
/// multiple between (D286) — and a walk of BGZF members or a
/// seek table's frames (D290) coalesces them into pallets cut so too: **the block `xz -T0` writes
/// at its default preset**, so a parcel is an ordinary `.xz` block's size for
/// the parcel cache and the resident bounds read off `.xz`, and a pallet for the
/// partition grain but where its places lie wider apart or are left out
/// (`docs/design/decisions.md`, "D113").
///
/// A shipped constant, never derived from the file: a first pass chooses it
/// before it knows how long the file is.
pub(super) const CHECKPOINT_SPACING: NonZeroU64 = NonZeroU64::new(24 << 20).unwrap();
