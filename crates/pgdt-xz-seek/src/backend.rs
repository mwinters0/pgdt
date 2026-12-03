//! The decoder backends: which implementation decodes a block's payload, and
//! which of them this build compiled.
//!
//! [`Backend`] is the caller's choice and nothing more; it reads nothing of the
//! container, so the error taxonomy can name one. What a backend *does* — a
//! filter chain and a payload in, uncompressed bytes out — is `seam`, the
//! block-payload seam over the two arms.

mod seam;

pub(crate) use seam::{PayloadDecoder, SeamError};

/// Which implementation decodes a block's payload.
///
/// Both variants exist whatever features are on, so a caller's `match` over
/// this compiles in every configuration — `docs/design/decisions.md`, "D229".
/// In a single-backend build the other variant is constructed nowhere here,
/// and that is the point rather than dead code.
///
/// Whether a build *carries* one is [`Backend::is_available`]'s question.
/// Naming one it does not carry is [`crate::Error::BackendUnavailable`], raised
/// by [`crate::Builder`] before any byte is read; the seam itself is only ever
/// reached with a compiled backend.
///
/// It is named at [`crate::Builder::backend`], and nothing else in the crate
/// takes it from a caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// The C library, through `liblzma`'s safe raw-decoder API.
    ///
    /// Compiled by the `liblzma` feature, which is on by default.
    Liblzma,
    /// The pure-Rust decoder, through a synthesized one-block stream.
    ///
    /// Compiled by the `xz4rust` feature, which is off by default. It is the
    /// backend of the build in which no crate outside the standard library
    /// permits `unsafe`.
    Xz4rust,
}

impl Backend {
    /// The Cargo feature that compiles this backend.
    ///
    /// It is also the name the error and the docs use, so a caller told a
    /// backend is unavailable is told the flag that would make it available.
    pub fn feature(self) -> &'static str {
        match self {
            Backend::Liblzma => "liblzma",
            Backend::Xz4rust => "xz4rust",
        }
    }

    /// Whether this build compiled this backend.
    ///
    /// [`crate::Builder::open`] asks this for the caller and refuses with
    /// [`crate::Error::BackendUnavailable`], so a caller only needs it to
    /// choose between backends it knows are there. It reads `COMPILED`, the
    /// crate-private list of what this build carries.
    pub fn is_available(self) -> bool {
        COMPILED.contains(&self)
    }

    /// Everything one live payload decoder holds beyond the `D` bytes of
    /// dictionary its block declares, in bytes.
    ///
    /// A **constant per backend**, because it is one: neither figure varies with
    /// the dictionary, the payload or the LZMA2 properties, and each already
    /// covers the worst chain the format allows. It folds two things together —
    /// the decoder's own state, and the overhang the dictionary buffer carries
    /// above `D` — so that a footprint stays the three terms it is described in
    /// (`dictionary + input chunk + backend state`) rather than four, and so
    /// that `liblzma`'s `round16(max(D, 4096)) + 608` is charged rather than
    /// silently dropped.
    ///
    /// Both numbers are traced to source in
    /// `docs/design/xz-invariants.md`, XZ24, which carries the re-verify
    /// command; `tests/footprint.rs` is what holds them against a live decode.
    /// They are struct layouts, so they move with a compiler, a target, a
    /// feature or a release.
    ///
    /// Not public. It is a term of [`crate::Reader::decode_footprint`] and of
    /// [`crate::RangePlan::decoder_bytes`], and both callers take the backend
    /// from the reader that will do the decoding; a caller holding this alone
    /// could pair it with a backend it is not running, which is the mistake the
    /// query's whole shape exists to prevent.
    // xz: XZ24 — one decoder's non-dictionary allocation is a per-backend
    // constant, written here
    pub(crate) fn decoder_state_bytes(self) -> u64 {
        match self {
            Backend::Liblzma => 34_592,
            Backend::Xz4rust => 30_680,
        }
    }
}

impl core::fmt::Display for Backend {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.feature())
    }
}

/// The backend used when nothing names one.
///
/// `liblzma` wherever it is compiled, so the default build behaves exactly as
/// it did before the second arm existed; `xz4rust` otherwise, so the
/// unsafe-free build needs no selector call.
#[cfg(feature = "liblzma")]
pub(crate) const DEFAULT: Backend = Backend::Liblzma;
#[cfg(not(feature = "liblzma"))]
pub(crate) const DEFAULT: Backend = Backend::Xz4rust;

/// Every backend this build carries, in feature order.
///
/// Never empty: a build with no backend is a `compile_error!` in
/// [`crate`]'s root. This is what a differential test iterates, so that a claim
/// about "the backend" is made about each one the run actually compiled, and it
/// is what [`Backend::is_available`] answers from.
pub(crate) const COMPILED: &[Backend] = &[
    #[cfg(feature = "liblzma")]
    Backend::Liblzma,
    #[cfg(feature = "xz4rust")]
    Backend::Xz4rust,
];
