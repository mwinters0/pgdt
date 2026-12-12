//! What the integration tests share, over the sweep [`pgdt_xz_seek_harness::sweep`] owns.
//!
//! The structured pair generators live in `pgdt-xz-seek-harness`, because the
//! report a binary prints and the report a `#[test]` asserts have to be the same
//! sweep; the reader's tests and the round trip's both run that one set. What is
//! left here is the assertion wrapper the test files are written in terms of.
//!
//! Each test binary compiles this module separately, so an item used by one and
//! not another is dead code — or an unused re-export — there and nowhere.
#![allow(dead_code, unused_imports)]

use std::fs::File;
use std::path::{Path, PathBuf};

use pgdt_xz_seek::{Backend, Builder, CompressedSource, Reader};

pub use pgdt_xz_seek_harness::compiled_backends;
// `intact` is every intact fixture but `bulk-blocks.xz` and
// `reserved-check.xz`, which the byte differentials leave out
// (`docs/design/decisions.md`, "D273").
pub use pgdt_xz_seek_harness::sweep::{
    expected, structured_pairs as pairs, swept_fixtures as intact,
};

pub fn fixture(name: &str) -> PathBuf {
    pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds").join(name)
}

pub fn reader(path: &Path) -> Reader<File> {
    Reader::new(File::open(path).expect("the fixture opens")).expect("the fixture walks")
}

/// A reader over `path` under a named backend.
///
/// The behavioural tests that take the backend axis open through this rather
/// than through [`reader`], so that "the same builder, one field varied" is what
/// the axis actually is — a second constructor per test would be a second thing
/// to keep in step.
pub fn reader_on(path: &Path, backend: Backend) -> Reader<File> {
    Builder::new()
        .backend(backend)
        .open(File::open(path).expect("the fixture opens"))
        .unwrap_or_else(|e| panic!("{backend}: the fixture walks: {e}"))
}

/// One pair, asserted. Returns the bytes read, so a caller comparing two
/// readers can compare those too.
///
/// Generic over the source, because the shared shapes — `Reader<&File>` and
/// `Reader<Arc<File>>` — are asserted against the same oracle as the owning one.
pub fn check_pair<S: CompressedSource>(
    reader: &mut Reader<S>,
    plaintext: &[u8],
    name: &str,
    offset: u64,
    len: usize,
) -> Vec<u8> {
    let mut buf = vec![0u8; len];
    let n = reader
        .read_at(offset, &mut buf)
        .unwrap_or_else(|e| panic!("{name} at {offset}+{len}: {e}"));
    let want = expected(plaintext, offset, len);
    assert_eq!(n, want.len(), "{name} at {offset}+{len}: short read");
    assert!(buf[..n] == *want, "{name} at {offset}+{len}: bytes differ");
    buf.truncate(n);
    buf
}
