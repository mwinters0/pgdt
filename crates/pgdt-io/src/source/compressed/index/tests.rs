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

/// **An index put together a tail at a time is the index**, wherever each tail
/// begins, one put over what is there already taking its place; a tail past
/// what is held, or of another codec's index, is put nowhere, and one with
/// nothing ahead of it is no index.
#[test]
fn an_index_s_tails_come_to_the_index() {
    let indexes = indexes();
    for (at, index) in indexes.iter().enumerate() {
        let codec = index.codec();
        let count = index.window_count().unwrap();
        assert!(count > 2, "{codec}: {count} checkpoints");
        assert_eq!(IndexTail::shared(index, index), count, "{codec}");
        let other = &indexes[(at + 1) % indexes.len()];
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
