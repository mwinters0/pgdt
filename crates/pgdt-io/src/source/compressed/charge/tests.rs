use super::*;
use crate::DEFAULT_MEMORY_BUDGET;
use crate::test_support::bare_holdings;

/// What a reader of a stream whose largest parcel is `parcel` bytes is charged
/// over an owner of its own, its decode holding `decode_bytes`.
fn charge_of(parcel: usize, decode_bytes: u64) -> StreamCharge {
    StreamCharge::over(bare_holdings().decoding(), StreamCost::of(Some(parcel), decode_bytes, 0))
}

/// **Whole-block decode is declined unless the budget affords the one
/// block a reader holds *and* the retention list beside it**
/// (`docs/design/decisions.md`, "D15"). A reader's decode buffer and the
/// block it then retains are the same buffer, and a single reader leaves
/// `(POOL_DEPTH - 1)` parcels of list nothing else is there to fill, so
/// [`POOL_DEPTH`] parcels is the line.
#[test]
fn the_parcel_path_wants_room_for_one_parcel_and_the_retention_list() {
    // The two terms a decline does not save, held at zero so that this
    // test is about the parcel slots alone; its last assertion and
    // `a_parcel_too_large_to_hold_refuses_the_parcel_path` are where they
    // bind.
    let charge = charge_of(4096, 0);
    let (parcel, retained) = (4096, POOL_DEPTH as u64 - 1);

    assert!(
        charge.affordable(0, parcel * (1 + retained)),
        "one parcel for the reader, and the list the pool retains beside it"
    );
    assert!(
        !charge.affordable(0, parcel * (1 + retained) - 1),
        "a byte short of the list is a pool the budget never granted, so it is declined"
    );
    // One parcel alone is the per-reader term, and the retained list is what
    // it does not carry.
    assert!(!charge.affordable(0, parcel));
    // And the reader's other two terms are inside the same number: the
    // same budget that afforded the blocks declines them once a chunk
    // buffer and a decoder are charged beside it.
    assert!(!charge_of(4096, 1).affordable(1, parcel * (1 + retained)));
}

/// **A block the stated budget cannot hold is not decoded whole**, and the
/// line is the budget rather than a constant beside it
/// (`docs/design/decisions.md`, "D15"). Asserted against a stated parcel,
/// that being the only way to have a block this size without writing one.
#[test]
fn a_parcel_too_large_to_hold_refuses_the_parcel_path() {
    // Whether the parcel path is *taken* is the budget's answer, asked again
    // on every read. The decoder's charge is stated here rather than read off
    // a reader — a stated parcel has none — and stands for what
    // `pgdt_xz_seek::Layout::decode_footprint` answers on an 8 MiB-dictionary
    // file.
    const DECODE: u64 = 9_471_776;
    let affordable = |parcel: usize, budget: u64| {
        charge_of(parcel, DECODE).affordable(SCAN_CHUNK_DEFAULT_SIZE_BYTES as u64, budget)
    };
    // **`POOL_DEPTH` parcels, not one.** A single reader is charged the
    // block it holds *and* the retention list beside it
    // ([`StreamCharge::worker_memory`]), so the default budget declines an
    // ordinary compressed dump (`docs/design/decisions.md`, "D15", "D3").
    assert!(!affordable(24 << 20, DEFAULT_MEMORY_BUDGET));
    assert!(affordable(24 << 20, 107 << 20));
    // Larger blocks — `xz --block-size=128MiB`, and `xz -9 -T0` — are
    // declined at the default and taken once the caller allows the room.
    assert!(!affordable(128 << 20, DEFAULT_MEMORY_BUDGET));
    assert!(!affordable(192 << 20, DEFAULT_MEMORY_BUDGET));
    assert!(!affordable(192 << 20, 768 << 20), "four parcels of 192 MiB is 768");
    assert!(affordable(192 << 20, 779 << 20));
    // **The unavoidable terms come off the top**: the blocks alone fit
    // this budget and the file is declined all the same, a reader of it
    // also holding the chunk buffer and the decoder — both of which the
    // piecewise arm holds too.
    assert!(!affordable(24 << 20, 96 << 20));
    // A file with no blocks at all — `xz -c /dev/null` writes one — has no
    // parcel to size a slot with, so no budget buys the path.
    let none = StreamCharge::over(bare_holdings().decoding(), StreamCost::of(None, DECODE, 0));
    assert!(!none.affordable(0, u64::MAX));
}

/// **What a stream's reader is charged, and the arm its reads take, is moved by
/// no other stream over the owner** (`docs/design/decisions.md`, "D332"): a
/// stream of small parcels keeps the parcel path beside one no budget affords,
/// whichever is built first and once the wider has been decoded.
#[test]
fn a_wide_stream_beside_it_moves_no_answer_of_a_narrow_one() {
    let owner = bare_holdings();
    let charge = |parcel| {
        StreamCharge::over(owner.decoding(), StreamCost::of(Some(parcel), 1 << 10, 1 << 10))
    };
    let narrow = charge(4096);
    let answers = || {
        let chunk = SCAN_CHUNK_DEFAULT_SIZE_BYTES;
        (narrow.parcel_path().is_some(), narrow.parcel_worker_memory(chunk, RowWork::Replayed))
    };
    let alone = answers();
    assert!(alone.0, "4 KiB parcels fit the default budget");
    let wide = charge(192 << 20);
    assert!(wide.parcel_path().is_none(), "and 192 MiB ones do not");
    assert!(Arc::ptr_eq(&narrow.budget, &wide.budget), "one budget between them");
    assert_eq!(answers(), alone, "beside the wide one");
    drop(owner.decoding().parcels.slot(8 << 20));
    assert_eq!(answers(), alone, "its parcels decoded wider than its own");
}

/// **A streaming-fallback source advises one partition even though its
/// file has boundaries** (`docs/design/decisions.md`, "D15"). Asserted
/// against four 4 KiB pallets' boundaries, `partition_advice` being a free
/// function precisely so that the fallback arm can be handed a file that
/// *does* have boundaries.
#[test]
fn a_streaming_fallback_source_advises_one_partition() {
    let starts = || {
        let pallets = vec![4096, 2 * 4096, 3 * 4096];
        Starts { parcels: pallets.clone(), pallets }
    };
    let decoding = partition_advice(starts, Some(4096), 1 << 20, 9 << 20);
    assert_eq!(decoding.max_partitions(), Some(4));
    assert_eq!(decoding.retained_unit(), RetainedUnit::Partition);
    assert_eq!(
        decoding.partition_bytes(),
        4096 + (1 << 20) + (9 << 20),
        "one parcel slot, the chunk buffer, and the decoder's own retention"
    );

    let streaming = partition_advice(starts, None, 1 << 20, 9 << 20);
    assert_eq!(streaming.max_partitions(), Some(1));
    assert_eq!(
        streaming.partition_bytes(),
        (1 << 20) + (9 << 20),
        "the chunk buffer and the decode, without the parcel slot it declined"
    );
    assert_eq!(
        streaming.retained_unit(),
        RetainedUnit::ReadChunk,
        "a piecewise read is assembled into a chunk buffer, so chunks are what a batch pins"
    );
    // **The read shape is stated apart from both of those**: a
    // parcel-path piece is read whole and copies nothing, while a
    // piecewise read is assembled into a chunk buffer whatever length is
    // asked for.
    assert_eq!(
        decoding.partition_read(),
        &PartitionRead::Whole { starts: starts().parcels.into() }
    );
    assert_eq!(streaming.partition_read(), &PartitionRead::Chunked);
}
