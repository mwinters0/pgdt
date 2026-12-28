use std::ops::Range;

use crate::test_support::*;
use crate::*;

use super::*;

/// **A plain file's window is its pieces, never its charge**: with no
/// boundaries to respect a window is `workers` pieces wide, and the piece is
/// stated apart from the one chunk a reader is billed, so a change to either
/// cannot move the other (`docs/design/decisions.md`, "D8").
#[test]
fn a_plain_window_is_its_pieces_times_the_worker_count_and_not_its_charge() {
    let (_file, source) = source_of(&[0u8; 64]);
    let advice = source.partitions(0..64, 8, DEFAULT_MEMORY_BUDGET);
    assert_eq!(
        *advice.partition_read(),
        PartitionRead::Chunked,
        "a plain partition is read a chunk at a time, so every buffer is a pooled one"
    );
    assert_eq!(
        BareSource.partitions(0..1 << 30, 8, DEFAULT_MEMORY_BUDGET).partition_read(),
        &PartitionRead::Chunked,
        "and a source that has said nothing is read the conservative way"
    );
    assert_eq!(advice.partition_bytes(), 8, "a reader is billed its one chunk");
    let piece = advice.window_end(0, 1, u64::MAX);
    assert!(piece > advice.partition_bytes(), "the piece is not the charge");
    assert_eq!(advice.window_end(0, 3, u64::MAX), 3 * piece);
    assert_eq!(advice.window_end(piece, 3, u64::MAX), 4 * piece);
    assert_eq!(advice.window_end(0, 3, 17), 17, "the limit binds");
    let charged = Partitioning::anywhere(64, 1 << 20);
    assert_eq!(charged.window_end(0, 2, u64::MAX), 128, "a charge moves no window");
}

/// **A piece asked for from anywhere short of the limit ends past where it
/// starts**, at the next boundary where the source names its own, so a leader
/// cutting one after another tiles its block and comes to its end — over a
/// source stating pieces of no width too.
#[test]
fn a_piece_always_ends_past_where_it_starts() {
    let at = |start, want| Partitioning::at(vec![20, 40, 47, 90], 1).window_end(start, want, 60);
    assert_eq!([0, 19, 20, 46, 47, 59].map(|start| at(start, 1)), [20, 20, 40, 47, 60, 60]);
    assert_eq!([0, 20, 41].map(|start| at(start, 2)), [40, 47, 60]);
    assert_eq!(Partitioning::anywhere(0, 1).window_end(7, 1, 60), 8);
}

/// **A read of a piece's own rows ends where the parcel it begins in does, or
/// where the piece does**, whatever the parcels' lengths and however many the
/// piece has left; a chunked source's is its chunk (`docs/design/decisions.md`,
/// "D325"). Counted from a stretch's own origin, the parcels move with the
/// cuts.
#[test]
fn a_read_of_a_pieces_own_rows_ends_where_its_parcel_does() {
    let read = PartitionRead::Whole { starts: [20, 40, 47, 90].into() };
    for (left, len) in [
        (0..100, 20),
        (7..100, 13),
        (20..100, 20),
        (39..100, 1),
        (40..90, 7),
        (46..90, 1),
        (47..60, 13),
        (91..100, 9),
        (3..9, 6),
    ] {
        assert_eq!(read.next_len(&left, 8), len, "{left:?}");
    }
    assert_eq!(PartitionRead::Chunked.next_len(&(7..9), 8), 8, "a chunk, whatever is left");

    let advice =
        Partitioning::at(vec![140], 1).reading(PartitionRead::Whole { starts: [120, 140].into() });
    let counted = advice.counted_from(100);
    assert_eq!(counted.boundaries(), &PartitionBoundaries::At(vec![40]));
    assert_eq!(counted.partition_read(), &PartitionRead::Whole { starts: [20, 40].into() });
}

/// The two properties every cut has to have, whatever the source advised:
/// the pieces **tile** the range exactly, in ascending order, and there
/// are never more of them than the caller asked for.
fn assert_tiles(range: Range<u64>, pieces: &[Range<u64>], want: usize) {
    assert!(!pieces.is_empty(), "a cut always yields at least the range itself");
    assert!(pieces.len() <= want.max(1), "{} pieces for want {want}", pieces.len());
    assert_eq!(pieces[0].start, range.start);
    assert_eq!(pieces[pieces.len() - 1].end, range.end);
    for pair in pieces.windows(2) {
        assert_eq!(pair[0].end, pair[1].start, "{pieces:?}");
    }
}

/// `Anywhere` is cut evenly, and never into pieces of zero bytes: a range
/// shorter than the worker count is cut into one piece per byte and no
/// finer, a piece with no bytes being able to own no rows.
#[test]
fn an_anywhere_source_is_cut_evenly_and_never_below_a_byte() {
    let advice = Partitioning::anywhere(1 << 20, 1 << 20);
    for want in [1usize, 2, 3, 4, 7, 8, 64] {
        let pieces = cut(100..900, &advice, want);
        assert_tiles(100..900, &pieces, want);
        assert_eq!(pieces.len(), want.max(1));
    }
    let pieces = cut(10..13, &advice, 8);
    assert_eq!(pieces, vec![10..11, 11..12, 12..13]);
}

/// `At` is cut only where the source offered, thinned evenly when it
/// offers more boundaries than the caller can use, and taken whole when it
/// offers exactly as many as are wanted.
#[test]
fn an_at_source_is_cut_only_where_it_offered() {
    let advice = Partitioning::at(vec![20, 40, 60, 80], 1 << 20);
    assert_eq!(cut(0..100, &advice, 5), vec![0..20, 20..40, 40..60, 60..80, 80..100]);
    assert_eq!(cut(0..100, &advice, 9), vec![0..20, 20..40, 40..60, 60..80, 80..100]);
    assert_eq!(cut(0..100, &advice, 3), vec![0..40, 40..80, 80..100]);
    assert_eq!(cut(0..100, &advice, 2), vec![0..60, 60..100]);
    // Boundaries outside the range are not cuts, nor are its own ends.
    assert_eq!(cut(40..80, &advice, 4), vec![40..60, 60..80]);
    for want in [1usize, 2, 3, 4, 5, 9] {
        assert_tiles(0..100, &cut(0..100, &advice, want), want);
    }
}

/// A source that declines to be split is not split, however many workers
/// the caller has — the empty `At` is a policy, not an absence
/// (`docs/design/decisions.md`, "D7").
#[test]
fn a_source_that_declines_to_be_split_is_not() {
    assert_eq!(cut(0..1000, &Partitioning::single(0), 16), vec![0..1000]);
}

/// **Every partition the leader hands a worker covers at most
/// [`BOUNDARIED_PARTITION_PALLETS`] of a boundaried source's pallets**, whatever
/// the charge says and whatever the worker count is — which is what makes
/// the cut width a number somebody chose rather than a consequence of the
/// memory charge.
///
/// The failure mode it guards is `partition_bytes` serving as both the
/// memory charge and `run_region`'s cut size
/// (`docs/design/decisions.md`, "D8").
///
/// It takes a window from each of several starts, a *mid-pallet* one
/// being the case a single aligned window would never show. The advice is a
/// parcel-path `.xz` source's: a boundary at every 4 KiB block start
/// inside the range, and a charge of a block, a chunk and the decoder;
/// that `partition_advice` offers those starts is the parcel cache's to
/// assert.
#[test]
fn a_boundaried_partition_spans_at_most_the_cut_width() {
    const PALLET: u64 = 4096;
    // Enough pallets that a window of `workers × BOUNDARIED_PARTITION_PALLETS`
    // is satisfied out of the boundary list rather than running off the end
    // of the range, which is what makes the bound below bind.
    let pallets = 8 * BOUNDARIED_PARTITION_PALLETS as u64 + 4;
    let size = pallets * PALLET;
    let advice = Partitioning::at(
        (1..pallets).map(|i| i * PALLET).collect(),
        PALLET + (1 << 20) + (9 << 20),
    );
    // The charge is orders of magnitude above the 4 KiB pallet here, so a
    // window sized by it would swallow the whole range.
    assert!(advice.partition_bytes() > size, "the charge is not the cut size");
    let covering = |piece: &Range<u64>| piece.start / PALLET..piece.end.div_ceil(PALLET);

    for workers in [2usize, 3, 4, 8] {
        for start in [0u64, 1, 4095, 4096, 5000, 8192, 12287] {
            assert!(start < size, "a frontier inside the range");
            let end = advice.window_end(start, workers, size);
            assert!(end > start, "a window must advance: {workers} workers from {start}");
            let ranges = cut(start..end, &advice, workers);
            assert!(
                ranges.len() <= workers,
                "{workers} workers were handed {} pieces from {start}",
                ranges.len()
            );
            for piece in ranges {
                let covering = covering(&piece);
                assert!(
                    covering.end - covering.start <= BOUNDARIED_PARTITION_PALLETS as u64,
                    "{piece:?} spans {} pallets at {workers} workers from {start}, \
                         against a cut width of {BOUNDARIED_PARTITION_PALLETS}",
                    covering.end - covering.start
                );
            }
        }
    }
}
