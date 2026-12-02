//! The differential harness `pgdt-xz-seek` is checked against.
//!
//! The reference implementation is `xz` itself, and it answers at two levels:
//! the *table* a read is addressed through, and the *bytes* the read returns.
//! [`oracle`] is the first of those — `xz --list -vv --robot` parsed into an
//! [`pgdt_xz_seek::SeekTable`]. [`sweep`] is the second: the `(offset, len)` sweep
//! over the corpus, the report it produces, and the `sweep` binary that prints
//! it.
//!
//! **This crate is test support and is not published.** It lives outside
//! `pgdt-xz-seek` because the sweep binary and the detached real-corpus pass are both
//! unreachable from a dev-dependency.
//!
//! # Anything a `src/` unit test calls must return plain data
//!
//! `pgdt-xz-seek` dev-depends on this crate and this crate depends on it, so a
//! unit-test binary built from `pgdt-xz-seek`'s own `src/` links **two instances** of
//! the library: the one under test, and the one this crate was compiled against.
//! Their types do not unify. A harness function returning an [`pgdt_xz_seek`] type is
//! therefore callable from `tests/` and not from `src/`, and the failure is a
//! type error that names the same path twice.
//!
//! So an API meant to be reachable from a unit test returns **plain integers,
//! strings and standard collections** — `oracle::BlockHeaderColumns` is the
//! worked example, and the header-parse differential in `src/block.rs` is why it
//! has to be.
//! An API only `tests/` will call is free to speak in [`pgdt_xz_seek`] types, as
//! `oracle::parse` does; the constraint is on the caller's side of the seam, not
//! on the crate.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod drivers;
pub mod oracle;
pub mod sweep;
pub mod walklog;

/// Every backend this build compiled, which is the axis the differential runs
/// iterate.
///
/// **Read off [`pgdt_xz_seek::Backend::is_available`], never off a second copy of the
/// `cfg`s**, so it cannot disagree with the build it is asked about. Both
/// variants of `Backend` exist in every configuration, so the full set can be
/// written out here and filtered; the crate-private list `is_available` answers
/// from is the only place the features are read.
///
/// Never empty: a build with no backend is a `compile_error!` in `pgdt-xz-seek`'s
/// root. Under `cargo test --workspace` it is both backends, through the self
/// dev-dependency; under `--no-default-features --features xz4rust` it is one.
///
/// It returns an [`pgdt_xz_seek`] type, so — per this crate's module doc — it is
/// callable from `tests/` and not from `pgdt-xz-seek`'s own `src/`, which iterates
/// the crate-private list instead.
pub fn compiled_backends() -> Vec<pgdt_xz_seek::Backend> {
    [pgdt_xz_seek::Backend::Liblzma, pgdt_xz_seek::Backend::Xz4rust]
        .into_iter()
        .filter(|b| b.is_available())
        .collect()
}
