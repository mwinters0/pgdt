//! `Layout`: everything a reader answers without reading, answered with no
//! source in the process at all.
//!
//! The property is an identity, and it is the whole claim of the type: **a
//! layout built from a persisted table and the file's size answers every query
//! a reader that walked the file answers, value for value.** A refactor that
//! moves a field behind a delegation is exactly the change that can break one
//! forwarding method and nothing else, so the comparison is made over six of the
//! seven at once — `index`,
//! `decode_footprint`, `decoder_bytes`, `input_chunk_bytes`, `plan_range` and
//! `block_task` — over every `intact` fixture (`tests/common`) and every compiled backend. The
//! seventh, `index_shared`, hands out an `Arc` rather than a value and is held
//! to pointer equality below instead.
//!
//! **What makes it a claim about *sourcelessness* rather than about
//! delegation** is that the layout half of each comparison is built from a
//! `SeekTable` and a `u64` — there is no `CompressedSource` on that side to
//! read a byte from, not even a muted one. `tests/footprint.rs` asserts the
//! weaker shape, a reader over a source that refuses every read; this is the
//! shape a caller whose transport is a future actually has.
//!
//! The bytes a `BlockTask` from here decodes are not re-swept: a task is
//! `Copy + PartialEq` and carries everything a decode needs, so an equal task
//! decodes equally, and `tests/pieces.rs` is where the decode itself meets
//! `xz -dc`.

mod common;

use std::fs::File;
use std::sync::Arc;

use pgdt_xz_seek::{Builder, Bulk, Error, Layout, SeekTable, Verify};

use common::{compiled_backends, fixture, intact, reader, reader_on};

/// A `Layout` holds no borrow and crosses a thread, which is what lets a caller
/// keep one beside an executor.
///
/// Asserted the way `Walk` and `Request` are: at compile time, over the bound
/// itself, because it is a published shape and a field added later could take
/// it away silently.
const _: fn() = || {
    fn assert<T: Send + Sync + 'static>() {}
    assert::<Layout>();
};

/// The six by-value queries, answered from a table and a `u64` exactly as a
/// reader that walked the file answers them.
///
/// The reader side is the tested one — every figure and every sweep runs
/// through it — so it is the oracle here, and the layout side is what must
/// agree with it. Both `plan_range` arms are taken: the whole file, where the
/// plan sees every stream, and the first block alone, where it sees one and the
/// dictionary term is allowed to be smaller.
#[test]
fn a_layout_over_a_persisted_table_answers_what_the_reader_answers() {
    for name in intact() {
        let path = fixture(name);
        for backend in compiled_backends() {
            let walked = reader_on(&path, backend);
            let table = walked.index().clone();
            let size = table.compressed_file_size;
            let layout = Builder::new()
                .backend(backend)
                .layout(table, size)
                .unwrap_or_else(|e| panic!("{name} under {backend}: the table validates: {e}"));
            let where_ = format!("{name} under {backend}");

            assert_eq!(layout.index(), walked.index(), "index: {where_}");
            assert_eq!(
                layout.decode_footprint(),
                walked.decode_footprint(),
                "decode_footprint: {where_}"
            );
            assert_eq!(layout.decoder_bytes(), walked.decoder_bytes(), "decoder_bytes: {where_}");
            assert_eq!(
                layout.input_chunk_bytes(),
                walked.input_chunk_bytes(),
                "input_chunk_bytes: {where_}"
            );

            let bulk = Bulk::new(4, 1 << 30);
            let whole = 0..layout.index().uncompressed_size();
            assert_eq!(
                layout.plan_range(whole.clone(), bulk),
                walked.plan_range(whole, bulk),
                "plan_range over the file: {where_}"
            );
            if let Some(first) = layout.index().blocks.first() {
                let one = first.uncompressed_range();
                assert_eq!(
                    layout.plan_range(one.clone(), bulk),
                    walked.plan_range(one, bulk),
                    "plan_range over one block: {where_}"
                );
            }

            // Every block, and one past the last: `None` is part of the
            // contract and a forwarding method that clamped would pass an
            // in-range-only comparison.
            for i in 0..=layout.index().block_count() {
                assert_eq!(layout.block_task(i), walked.block_task(i), "block_task({i}): {where_}");
            }
        }
    }
}

/// A reader hands out its own layout, and the table underneath is one
/// allocation.
///
/// `Reader::layout()` is not the only route from a walked file to the handle —
/// `SeekTable::compressed_file_size` is public, so `Builder::layout` rebuilds
/// one — but it is the only route that cannot silently disagree with the
/// reader's own configuration, so what it hands out has to be the reader's own
/// state rather than a rebuild of
/// it: pointer equality through `index_shared` is what says so, and it survives
/// the clone a caller takes to keep the queries answerable beside a locked
/// reader.
#[test]
fn a_reader_s_layout_is_the_reader_s_own_table() {
    let reader = reader_on(&fixture("bulk-blocks.xz"), compiled_backends()[0]);
    let mine = reader.index_shared();
    let theirs = reader.layout().index_shared();
    assert!(Arc::ptr_eq(&mine, &theirs), "one table, two handles");

    let cloned = reader.layout().clone();
    assert!(Arc::ptr_eq(&mine, &cloned.index_shared()), "cloning the layout clones no table");
    assert_eq!(cloned.decode_footprint(), reader.decode_footprint());
}

/// A table that does not describe a file of the given size is refused, and with
/// the variant that says the caller's cache is stale rather than that the file
/// is broken.
///
/// The same check `Builder::open_with_table` makes against
/// `CompressedSource::size`, made against the number directly — so a caller who
/// drives the walk over its own transport cannot skip it by not having a
/// source.
#[test]
fn a_layout_refuses_a_table_that_does_not_describe_a_file_of_that_size() {
    let reader = reader_on(&fixture("bulk-blocks.xz"), compiled_backends()[0]);
    let table: SeekTable = reader.index().clone();
    let real = table.compressed_file_size;

    for wrong in [real - 1, real + 1, 0] {
        match Builder::new().layout(table.clone(), wrong) {
            Err(Error::InvalidTable { .. }) => {}
            other => panic!("size {wrong} against {real}: {other:?}"),
        }
    }

    assert!(Builder::new().layout(table, real).is_ok());
}

/// The configuration a layout carries is readable back off it, and the two
/// zero-configuration entry points agree about what that is.
///
/// [`Layout::verify`] and [`Layout::backend`] publish the half of the decode
/// configuration a caller may not have chosen (`docs/design/decisions.md`,
/// "D240"), so the claim has two halves. What a builder was given comes back,
/// over every verification state and every compiled backend, off the layout
/// and off a reader opened the same way. And `Reader::new` reports
/// `Verify::Full` and the same backend as a bare `Builder`, which is the
/// property the first downstream keeps as a prose comment beside each of its
/// two constructors and can now assert.
///
/// The memory limit is deliberately unreadable, so nothing here can assert it;
/// that it stays so is a decision's (`docs/design/decisions.md`, "D240"), not
/// a test's.
#[test]
fn a_layout_reports_the_configuration_it_carries() {
    let path = fixture("bulk-blocks.xz");
    for backend in compiled_backends() {
        let table = reader_on(&path, backend).index().clone();
        let size = table.compressed_file_size;

        for verify in [Verify::Full, Verify::Streaming, Verify::Off] {
            let where_ = format!("{verify:?} under {backend}");
            let layout = Builder::new()
                .backend(backend)
                .verify(verify)
                .layout(table.clone(), size)
                .unwrap_or_else(|e| panic!("{where_}: the table validates: {e}"));
            assert_eq!(layout.verify(), verify, "layout verify: {where_}");
            assert_eq!(layout.backend(), backend, "layout backend: {where_}");

            // A reader hands out its own configuration rather than a default.
            let opened = Builder::new()
                .backend(backend)
                .verify(verify)
                .open_with_table(File::open(&path).expect("the fixture opens"), table.clone())
                .unwrap_or_else(|e| panic!("{where_}: the table validates: {e}"));
            assert_eq!(opened.layout().verify(), verify, "reader verify: {where_}");
            assert_eq!(opened.layout().backend(), backend, "reader backend: {where_}");
        }
    }

    let bare = reader(&path);
    let dflt = Builder::new()
        .open(File::open(&path).expect("the fixture opens"))
        .expect("the fixture walks");
    assert_eq!(bare.layout().verify(), Verify::Full, "Reader::new verifies");
    assert_eq!(bare.layout().verify(), dflt.layout().verify());
    assert_eq!(bare.layout().backend(), dflt.layout().backend());
}
