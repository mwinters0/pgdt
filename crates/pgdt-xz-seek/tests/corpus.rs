//! The library's side of the corpus wiring.
//!
//! `pgdt-xz-seek`'s own tests reach the fixtures through `pgdt-xz-seek-fixtures`'s
//! `ensure_corpus()`, which builds them on first use — so `cargo test` needs no
//! separate generation step, and a fresh checkout runs green. This is the wire
//! the differential harness hangs from, tested on its own so that a corpus that
//! failed to build is not first reported as a sweep failure.

#[test]
fn the_fixture_corpus_is_reachable_from_the_library_tests() {
    let dir = pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds");
    for f in pgdt_xz_seek_fixtures::FIXTURES {
        assert!(dir.join(f.name).is_file(), "{} is missing", f.name);
    }
}
