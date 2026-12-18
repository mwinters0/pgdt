use super::*;
use crate::source::zstd_indexed_in_memory;
use crate::test_support::{gzip_indexed, lz4_indexed, lz4_test_payload};

/// An index of each codec that places checkpoints, over one text.
fn indexes() -> Vec<CompressionIndex> {
    const SPACING: u64 = 256 * 1024;
    let text = lz4_test_payload();
    let frame = ::zstd::stream::encode_all(&text[..], 3).unwrap();
    vec![
        CompressionIndex::Gzip(gzip_indexed(&text, SPACING).1),
        CompressionIndex::Lz4(lz4_indexed(&text, SPACING).1),
        CompressionIndex::Zstd(zstd_indexed_in_memory(&frame, SPACING)),
    ]
}

/// `index` with every other checkpoint inside a frame or member a parcel start
/// instead, as a pass whose budget kept none of their windows leaves it: pallets
/// of several parcels.
fn in_parcels(index: &CompressionIndex) -> CompressionIndex {
    let odd = |i: usize| i % 2 == 1;
    match index {
        CompressionIndex::Gzip(layout) => {
            let i = &layout.index;
            let (mut kept, mut parcel_starts) = (Vec::new(), Vec::new());
            for (n, c) in i.checkpoints().iter().enumerate() {
                match c.start {
                    pgdt_gzip_seek::Start::Member => kept.push(*c),
                    _ if odd(n) => parcel_starts.push(pgdt_gzip_seek::ParcelStart {
                        plaintext: c.plaintext,
                        bit: c.bit,
                        check: c.check,
                    }),
                    _ => kept.push(*c),
                }
            }
            let (framing, spacing, members) = (i.framing(), i.spacing(), i.member_count());
            let index = pgdt_gzip_seek::Index::from_parts(
                framing,
                spacing,
                kept,
                parcel_starts,
                members,
                i.end(),
            )
            .unwrap();
            CompressionIndex::Gzip(GzipIndex { index, ..layout.clone() })
        }
        CompressionIndex::Lz4(layout) => {
            let i = &layout.index;
            let (mut kept, mut parcel_starts) = (Vec::new(), Vec::new());
            for (n, c) in i.checkpoints().iter().enumerate() {
                match c.start {
                    pgdt_lz4_seek::Start::Block { .. } if odd(n) => {
                        let (plaintext, offset, crc) = (c.plaintext, c.offset, c.crc);
                        parcel_starts.push(pgdt_lz4_seek::ParcelStart { plaintext, offset, crc });
                    }
                    _ => kept.push(*c),
                }
            }
            let (spacing, frames, largest) = (i.spacing(), i.frame_count(), i.largest_descriptor());
            let index = pgdt_lz4_seek::Index::from_parts(
                spacing,
                kept,
                parcel_starts,
                frames,
                largest,
                i.end(),
            )
            .unwrap();
            CompressionIndex::Lz4(Lz4Index { index, ..layout.clone() })
        }
        CompressionIndex::Zstd(layout) => {
            let i = &layout.index;
            let (mut kept, mut parcel_starts) = (Vec::new(), Vec::new());
            for (n, c) in i.checkpoints().iter().enumerate() {
                match c.start {
                    pgdt_zstd_seek::Start::Block { .. } if odd(n) => {
                        let (plaintext, offset, crc) = (c.plaintext, c.offset, c.crc);
                        parcel_starts.push(pgdt_zstd_seek::ParcelStart { plaintext, offset, crc });
                    }
                    _ => kept.push(*c),
                }
            }
            let (spacing, frames, largest) = (i.spacing(), i.frame_count(), i.largest_window());
            let index = pgdt_zstd_seek::Index::from_parts(
                spacing,
                kept,
                parcel_starts,
                frames,
                largest,
                i.end(),
            )
            .unwrap();
            CompressionIndex::Zstd(ZstdIndex { index, ..layout.clone() })
        }
        CompressionIndex::Xz(_) => unreachable!("no first pass places an `.xz` file's"),
    }
}

/// **An index put together a tail at a time is the index**, wherever each tail
/// begins, one put over what is there already taking its place, its parcel
/// starts with it; a tail past what is held, or of another codec's index, is
/// put nowhere, and one with nothing ahead of it is no index. Two indexes whose
/// pallets hold other parcel starts share nothing past them.
#[test]
fn an_index_s_tails_come_to_the_index() {
    let indexes: Vec<_> = indexes().into_iter().flat_map(|i| [in_parcels(&i), i]).collect();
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
