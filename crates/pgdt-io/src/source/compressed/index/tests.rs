use super::held::withdrawing;
use super::*;
use crate::source::zstd_indexed_in_memory;
use crate::test_support::{gzip_indexed, lz4_indexed, lz4_test_payload, zlib_indexed};

/// An index of each codec that places checkpoints, gzip's in either framing,
/// `spacing` apart over `text`.
fn indexes_over(text: &[u8], spacing: u64) -> Vec<CompressionIndex> {
    vec![
        CompressionIndex::Gzip(gzip_indexed(text, spacing).1),
        CompressionIndex::Gzip(zlib_indexed(text, spacing).1),
        CompressionIndex::Lz4(lz4_indexed(text, spacing).1),
        zstd_over(text, spacing, spacing),
    ]
}

/// A zstd index over `text`, its parcels `parcel` apart and its checkpoints
/// `checkpoint`.
fn zstd_over(text: &[u8], parcel: u64, checkpoint: u64) -> CompressionIndex {
    let frame = ::zstd::stream::encode_all(text, 3).unwrap();
    CompressionIndex::Zstd(zstd_indexed_in_memory(&frame, parcel, checkpoint))
}

/// How many places past the file's start `index` holds a checkpoint at.
fn places(index: &CompressionIndex) -> usize {
    index.pallet_count() - 1
}

/// The spacing the causes' tests place parcels at: no multiple of a codec's
/// block, so that a place is past its mark and two parcels past the line.
const PARCEL: u64 = 200 * 1024;

/// **A budget that left out fewer places than it kept leaves a file enough,
/// and one that left out as many leaves it few, the budget's doing**, whatever
/// the codec and at either of zstd's spacings, its checkpoints a parcel apart or
/// two, as a 4 MiB window spaces them, the widest the line admits: one place
/// left out of many widens a pallet past the line and is said of nobody
/// (`docs/design/decisions.md`, "D19").
#[test]
fn a_budget_leaves_few_places_where_it_left_out_as_many_as_it_kept() {
    let text = lz4_test_payload();
    let wider = zstd_over(&text, PARCEL, 2 * PARCEL);
    for every in indexes_over(&text, PARCEL).into_iter().chain([wider]) {
        let (codec, places) = (every.codec(), places(&every));
        assert!(places >= 5, "{codec}: {places} places");
        assert_eq!(every.few_places(), None, "{codec}: none left out");
        // The fewest left out that are as many as are kept.
        let as_many = places.div_ceil(2);
        for left_out in 1..=places {
            let index = withdrawing(&every, |n| n <= left_out);
            assert!(index.largest_pallet() > 2 * PARCEL, "{codec}: {left_out} left out");
            let left_out = left_out as u64;
            let few = (left_out >= as_many as u64).then_some(FewPlaces::Budget { left_out });
            assert_eq!(index.few_places(), few, "{codec}: {left_out} of {places}");
        }
    }
}

/// **A file whose writer alone leaves it few places says its writer does,
/// whatever a budget left out besides**: a zstd frame whose window spaces its
/// checkpoints past the line, as 8 MiB does, and a file of any codec whose
/// blocks are wider than the line, a parcel ending nowhere inside one
/// (`docs/design/decisions.md`, "D19").
#[test]
fn a_writer_leaves_few_places_whatever_a_budget_left_out() {
    let text = lz4_test_payload();
    let windowed = zstd_over(&text, PARCEL, 4 * PARCEL);
    assert!(windowed.largest_parcel() <= 2 * PARCEL, "its window's doing alone");
    for every in indexes_over(&text, 4096).into_iter().chain([windowed]) {
        let (codec, places) = (every.codec(), places(&every));
        assert!(places >= 2, "{codec}: {places} places");
        for left_out in 0..=places {
            let index = withdrawing(&every, |n| n <= left_out);
            let few = index.few_places();
            assert_eq!(few, Some(FewPlaces::Writer), "{codec}: {left_out} of {places}");
        }
    }
}

/// **A file no longer than the line has places enough**, however far apart its
/// checkpoints are owed and with every place left out.
#[test]
fn a_file_no_longer_than_the_line_has_places_enough() {
    let text = &lz4_test_payload()[..2 * PARCEL as usize];
    let windowed = zstd_over(text, PARCEL, 4 * PARCEL);
    for every in indexes_over(text, PARCEL).into_iter().chain([windowed]) {
        let index = withdrawing(&every, |_| true);
        assert_eq!((index.pallet_count(), index.few_places()), (1, None), "{}", every.codec());
    }
}

/// **An index put together a tail at a time is the index**, wherever each tail
/// begins, one put over what is there already taking its place, its parcel
/// starts with it; a tail past what is held, or of another codec's or framing's index, is
/// put nowhere, and one with nothing ahead of it is no index. Two indexes whose
/// pallets hold other parcel starts share nothing past them.
#[cfg(feature = "serde")]
#[test]
fn an_index_s_tails_come_to_the_index() {
    let indexes: Vec<_> = indexes_over(&lz4_test_payload(), 256 * 1024)
        .into_iter()
        .flat_map(|i| [withdrawing(&i, |n| n % 2 == 1), i])
        .collect();
    for pair in indexes.chunks(2) {
        let (parcelled, whole) = (&pair[0], &pair[1]);
        assert!(parcelled.parcel_count() == whole.parcel_count(), "{}", parcelled.codec());
        assert!(parcelled.pallet_count() < whole.pallet_count(), "{}", parcelled.codec());
        assert_eq!(IndexTail::shared(parcelled, whole), 0, "{}", parcelled.codec());
    }
    for (at, index) in indexes.iter().enumerate() {
        let codec = index.codec();
        let count = index.window_count().unwrap();
        assert!(count > 2, "{codec}: {count} checkpoints");
        assert_eq!(IndexTail::shared(index, index), count, "{codec}");
        let other = &indexes[(at + 2) % indexes.len()];
        assert_eq!(IndexTail::shared(index, other), 0, "{codec}");
        for from in 0..=count {
            let mut held = IndexTail::of(index, 0);
            assert!(held.extend(from, IndexTail::of(index, from)), "{codec} from {from}");
            assert_eq!(held.into_index().as_ref(), Some(index), "{codec} from {from}");
            let alone = IndexTail::of(index, from).into_index();
            assert_eq!(alone.is_some(), from == 0, "{codec} from {from}");
        }
        assert!(!IndexTail::of(index, 0).extend(count + 1, IndexTail::of(index, count)));
        assert!(!IndexTail::of(index, 0).extend(0, IndexTail::of(other, 0)));
    }
}
