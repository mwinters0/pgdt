//! The places kept among an uncompressed entry's chunks: which its first read
//! keeps, what is read to enter at one, and where its readers are cut.

use std::num::NonZeroU64;

use pgdt_core::ChunkPlace;

use super::*;
use crate::test_support::gzip_indexed;
use crate::{
    CompressedFileSource, CompressionIndex, DEFAULT_MEMORY_BUDGET, PartitionBoundaries,
    PartitionRead,
};

const SPACING: NonZeroU64 = NonZeroU64::new(64 << 10).unwrap();
const PLAIN: usize = 1 << 20;
const START: u64 = 30;
/// What a reader asks for at a time.
const READ: usize = 10_000;

/// Entry 7 of [`PLAIN`] bytes in chunks of `chunk`, at [`START`] of a file.
fn chunked(chunk: usize) -> (Vec<u8>, Vec<u8>) {
    let plain = plaintext(PLAIN);
    let framed = framed(&plain, chunk, START as usize, 7);
    (plain, framed)
}

fn entry(file: &OwnedSource, places: &Arc<[ChunkPlace]>) -> EntrySource {
    file.dump().space_entries(SPACING);
    EntrySource::new(file, START, named(7), places)
}

/// `range` of `entry` through one reader of its own, [`READ`] bytes at a time.
fn read_through(entry: &EntrySource, range: Range<usize>) -> Vec<u8> {
    let (read, mut out) = (entry.blocking_read().unwrap(), Vec::new());
    for at in range.clone().step_by(READ) {
        let len = READ.min(range.end - at);
        out.extend_from_slice(&read.read_at_most(at as u64, len).unwrap());
    }
    out
}

fn cuts(advice: &crate::Partitioning) -> Vec<u64> {
    match advice.boundaries() {
        PartitionBoundaries::At(cuts) => cuts.clone(),
        PartitionBoundaries::Anywhere => panic!("an entry is cut at its places"),
    }
}

/// **A read that goes through an entry to its end keeps the first chunk each
/// spacing past the last kept**, and the length ending them; one stopped short
/// keeps none; and an entry told them is as long as they say, and ends where,
/// before it is read.
#[tokio::test]
async fn a_first_read_keeps_a_chunk_a_spacing() {
    for chunk in [7, 100, 5000, 100_000, PLAIN] {
        let (plain, bytes) = chunked(chunk);
        let (_file, local) = source_of(&bytes);
        let file = OwnedSource::from(local);
        let first = entry(&file, &Arc::default());
        let short = PLAIN - READ;
        assert!(read_through(&first, 0..short) == plain[..short], "{chunk}");
        assert!(first.places().is_none(), "{chunk}: its end is not met");
        assert_eq!(read_through(&first, short..PLAIN + 1), plain[short..], "{chunk}");
        let places = first.places().unwrap();

        let every = SPACING.get().next_multiple_of(chunk as u64);
        let kept = (1..).map(|nth| nth * every).take_while(|at| *at < PLAIN as u64);
        let offsets: Vec<u64> = places.iter().map(|place| place.offset).collect();
        assert_eq!(offsets, kept.chain([PLAIN as u64]).collect::<Vec<_>>(), "{chunk}");
        for (place, next) in places.iter().zip(places.iter().skip(1)) {
            let (offset, at) = (place.offset as usize, place.at as usize);
            assert_eq!(bytes[at..at + 5], length(chunk.min(PLAIN - offset)), "{chunk}");
            assert_eq!(bytes[at + 5..at + 9], plain[offset..offset + 4], "{chunk}");
            assert!(next.at > place.at);
        }

        let told = entry(&file, &places);
        assert_eq!(told.extent().await.unwrap(), Extent::Exact(PLAIN as u64));
        assert_eq!(told.data_end(), Some(bytes.len() as u64 - 64), "{chunk}");
        assert_eq!(told.data_end(), first.data_end());
    }
}

/// **Readers beside one another keep what one going through alone does**, a
/// chunk several of them met kept once.
#[tokio::test]
async fn first_reads_beside_one_another_keep_one_list() {
    let (_file, local) = source_of(&chunked(100).1);
    let file = OwnedSource::from(local);
    let alone = entry(&file, &Arc::default());
    read_through(&alone, 0..PLAIN + 1);
    let beside = entry(&file, &Arc::default());
    std::thread::scope(|threads| {
        for from in [0, 1, PLAIN / 3, PLAIN / 2] {
            let beside = &beside;
            threads.spawn(move || read_through(beside, from..PLAIN + 1));
        }
    });
    assert_eq!(alone.places().unwrap(), beside.places().unwrap());
}

/// **An entry whose places are known is cut at those inside what is read of
/// it**, one reader until then and wherever its readers would share a place;
/// each is charged the chunk it copies out and the framed bytes under it, as the
/// archive's readers are; and each reads its own piece once.
#[tokio::test]
async fn an_entry_is_cut_at_its_places() {
    let (plain, bytes) = chunked(100);
    let (_file, local) = source_of(&bytes);
    let file = Watched::over(local, true);
    let owned = file.owned();
    let first = entry(&owned, &Arc::default());
    let whole = 0..PLAIN as u64;
    let advice = first.partitions(whole.clone(), READ, DEFAULT_MEMORY_BUDGET);
    assert!(advice.max_partitions() == Some(1) && advice.is_one_readers());
    read_through(&first, 0..PLAIN + 1);

    let told = entry(&owned, &first.places().unwrap());
    owned.dump().set_entry_charge(EntrySource::charge());
    let advice = told.partitions(whole.clone(), READ, DEFAULT_MEMORY_BUDGET);
    let places = first.places().unwrap();
    let (_, inside) = places.split_last().unwrap();
    let inside: Vec<u64> = inside.iter().map(|place| place.offset).collect();
    assert!(inside.len() > 10 && cuts(&advice) == inside, "{advice:?}");
    assert!(!advice.is_one_readers());
    let charge = told.default_worker_memory(READ, crate::RowWork::Replayed).unwrap();
    assert_eq!(charge.bytes_per_worker(), (READ + FRAMED_READ) as u64);
    assert_eq!(advice.worker_memory(), charge);
    // A plain file keeps no parcel for a piece to hold.
    assert_eq!(advice.partition_read(), &PartitionRead::Chunked);
    let hold = Arc::new(ParcelHold::default());
    told.blocking_read().unwrap().holding(&hold).read_at_most(0, 100).unwrap();
    assert!(!hold.holds());
    let some = told.partitions(inside[2]..inside[5], READ, DEFAULT_MEMORY_BUDGET);
    assert_eq!(cuts(&some), inside[3..5], "strictly inside");
    assert!(cuts(&told.partitions(0..10, READ, DEFAULT_MEMORY_BUDGET)).is_empty());

    file.read();
    let ends: Vec<usize> = inside.iter().map(|at| *at as usize).chain([PLAIN]).collect();
    let mut from = 0;
    let mut readers: Vec<_> = ends
        .iter()
        .map(|end| (std::mem::replace(&mut from, *end)..*end, told.blocking_read().unwrap()))
        .collect();
    // In turns, so none goes on from where another stopped.
    while readers.iter().any(|(piece, _)| !piece.is_empty()) {
        for (piece, read) in &mut readers {
            let len = READ.min(piece.len());
            let read = read.read_at_most(piece.start as u64, len).unwrap();
            assert!(read == plain[piece.start..piece.start + len], "{piece:?}");
            piece.start += len;
        }
    }
    // A second read each for the chunks' lengths; from its piece's start each
    // time, a reader would read several times this.
    let read = file.read();
    assert!(read < PLAIN * 3 / 2, "{read} bytes of the file read for {PLAIN}");

    let (_file, local) = source_of(&bytes);
    let told = entry(&Watched::over(local, false).owned(), &places);
    let advice = told.partitions(whole, READ, DEFAULT_MEMORY_BUDGET);
    assert!(advice.max_partitions() == Some(1) && advice.is_one_readers());
}

/// **Inside a file compressed whole it is cut at the first place past each of
/// that file's pallets**, however many places lie between, by a reader charged
/// as any of the file's is.
#[tokio::test]
async fn a_wrapped_entry_is_cut_past_its_file_s_pallets() {
    let (plain, bytes) = chunked(100);
    let (held, index) = gzip_indexed(&bytes, 4 * SPACING.get());
    let index = CompressionIndex::Gzip(index);
    let pallets = index.pallet_count();
    let file = CompressedFileSource::with_index(held.path(), index).unwrap();
    let file = OwnedSource::from(file);
    let first = entry(&file, &Arc::default());
    read_through(&first, 0..PLAIN + 1);
    let places = first.places().unwrap();

    // Those ahead of the last place, one past it opening no piece.
    let held = START..places[places.len() - 2].at;
    let of_file = file.partitions(held, READ, DEFAULT_MEMORY_BUDGET);
    let told = entry(&file, &places);
    let advice = told.partitions(0..PLAIN as u64, READ, DEFAULT_MEMORY_BUDGET);
    assert_eq!(advice.worker_memory(), of_file.worker_memory());
    // Each chunk is a copy out of a parcel, which its reader alone keeps.
    assert_eq!(advice.partition_read(), &PartitionRead::Holding);
    let hold = Arc::new(ParcelHold::default());
    let read = told.blocking_read().unwrap().holding(&hold);
    read.read_at_most(0, 100).unwrap();
    assert!(hold.holds(), "the parcel the chunk was copied out of");
    let (starts, cuts) = (cuts(&of_file), cuts(&advice));
    assert!(starts.len() > 2 && starts.len() < pallets, "{starts:?}");
    assert_eq!(cuts.len(), starts.len(), "{cuts:?} for {starts:?}");
    for (start, cut) in starts.iter().zip(&cuts) {
        let past = places.iter().find(|place| place.at >= *start).unwrap();
        assert_eq!(past.offset, *cut);
        let at = *cut as usize;
        assert!(read_through(&told, at..at + 100) == plain[at..at + 100]);
    }
}

/// **A fold over an entry is told its file at the place a read from there
/// enters**, one before the byte it has come to: the entry's start where none
/// is, and nothing before its places are known or once the fold has ended.
#[tokio::test]
async fn a_fold_over_an_entry_tells_its_file_the_place_it_has_come_to() {
    let (_, bytes) = chunked(100);
    let (_file, local) = source_of(&bytes);
    let file = Watched::over(local, true);
    let entry = entry(&file.owned(), &Arc::default());
    entry.hint_folded(Some(5));
    read_through(&entry, 0..PLAIN + 1);
    let places = entry.places().unwrap();
    for through in [Some(5), Some(places[1].offset), Some(places[2].offset - 1), None] {
        entry.hint_folded(through);
    }
    let (started, second) = (Some(START), Some(places[1].at));
    assert_eq!(file.heard.lock().unwrap().folded, [None, started, second, second, None]);
}
