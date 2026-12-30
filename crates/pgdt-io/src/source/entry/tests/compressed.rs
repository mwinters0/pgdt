//! A custom archive's compressed entry against its plaintext, under each codec:
//! whatever its chunks and its reads; the places its first pass keeps among
//! them and a later read entering at its rows; the checks met at its end and
//! the damage named; and what its reader is charged.

use std::io::Write;
use std::num::NonZeroU64;

use flate2::write::ZlibEncoder;
use pgdt_core::ChunkPlace;

use super::*;
use crate::source::entry::CompressedEntry;
use crate::test_support::lz4_frame;
use crate::{
    Allowance, Arrangement, ArrangementRequest, BuiltOver, DEFAULT_MEMORY_BUDGET, EntryCharge,
    EntryCodec, EntryStored, LocalFileSource, ParkedReader, ReadingRun, Recommendation,
    SCAN_CHUNK_DEFAULT_SIZE_BYTES, WaitPolicy,
};

const CODECS: [EntryCodec; 3] = [EntryCodec::Gzip, EntryCodec::Lz4, EntryCodec::Zstd];

/// A checkpoint's distance under which [`plaintext`] of [`WIDE`] bytes spans
/// many parcels.
const SPACING: NonZeroU64 = NonZeroU64::new(256 << 10).unwrap();
const WIDE: usize = 12 << 20;

/// `plain` as a zstd frame declaring a window of `1 << log` bytes.
fn windowed(plain: &[u8], log: u32) -> Vec<u8> {
    let mut encoder = zstd::stream::Encoder::new(Vec::new(), 1).unwrap();
    encoder.window_log(log).unwrap();
    encoder.write_all(plain).unwrap();
    encoder.finish().unwrap()
}

/// `plain` as one stream of `codec`.
fn stream(codec: EntryCodec, plain: &[u8]) -> Vec<u8> {
    match codec {
        EntryCodec::Gzip => {
            let mut encoder = ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(plain).unwrap();
            encoder.finish().unwrap()
        }
        EntryCodec::Lz4 => lz4_frame(plain),
        EntryCodec::Zstd => windowed(plain, 16),
    }
}

/// Entry 7 under `codec` at `start` of `file`, its archive told what a reader
/// of it is charged, and spaced as a wide entry's checkpoints would be.
async fn entry(file: &OwnedSource, start: u64, codec: EntryCodec) -> CompressedEntry {
    let entry = CompressedEntry::in_chunks(file, start, named(7), codec);
    file.dump().set_entry_charge(entry.charge(0).await.unwrap());
    file.dump().space_entries(SPACING);
    entry
}

/// Every byte of `entry`, `len` at a time.
async fn whole(entry: &CompressedEntry, len: usize) -> Result<Vec<u8>> {
    let mut rows = Vec::new();
    loop {
        let read = entry.read_at_most(rows.len() as u64, len).await?;
        if read.is_empty() {
            return Ok(rows);
        }
        rows.extend_from_slice(&read);
    }
}

/// The advice `entry` gives of all its `len` bytes.
fn advice(entry: &CompressedEntry, len: usize) -> Partitioning {
    entry.partitions(0..len as u64, 64 << 10, DEFAULT_MEMORY_BUDGET)
}

/// **Every read answers the plaintext's own bytes**, short only at its end,
/// whatever its stream's chunks, the read's length and its place, and
/// whichever way the file is read; and the extent is open until a read meets
/// the end.
#[tokio::test]
async fn a_read_answers_the_entry_s_plaintext() {
    let plain = plaintext(700_000);
    for codec in CODECS {
        let stream = stream(codec, &plain);
        for (chunk, blocks) in [(1, true), (4096, true), (4096, false), (1 << 20, true)] {
            let at = format!("{codec:?}, {chunk} a chunk");
            let (_file, local) = source_of(&framed(&stream, chunk, 1000, 7));
            let entry = entry(&Watched::over(local, blocks).owned(), 1000, codec).await;
            assert_eq!(entry.blocking_read().is_some(), blocks, "{at}");
            assert_eq!(entry.extent().await.unwrap(), Extent::Open { at_least: 0 }, "{at}");
            for len in [1, 100_000, 800_000] {
                for from in [0, 1, 350_000, 340_000, 699_999, 700_000, 700_007] {
                    let want = &plain[from.min(plain.len())..(from + len).min(plain.len())];
                    let read = entry.read_at_most(from as u64, len).await.unwrap();
                    assert!(read == want, "{at}: {len} at {from}, {} read", read.len());
                    let exact = entry.read_range(from as u64, len).await;
                    match want.len() == len {
                        true => assert!(exact.unwrap() == want, "{at}"),
                        false => match exact {
                            Err(Error::Io(e)) => assert_eq!(e.kind(), ErrorKind::UnexpectedEof),
                            other => panic!("{at}: {len} at {from}: {other:?}"),
                        },
                    }
                }
            }
            assert_eq!(entry.extent().await.unwrap(), Extent::Exact(700_000), "{at}");
        }
    }
}

/// **A stream handed over whole is decoded whole**, however short: none of
/// its passes' steps that take nothing is its end.
#[tokio::test]
async fn a_stream_shorter_than_a_read_is_read_whole() {
    for codec in CODECS {
        for len in [1, 5, 300, 20_000] {
            let plain = plaintext(len);
            let (_file, local) = source_of(&framed(&stream(codec, &plain), 1 << 20, 0, 7));
            let entry = entry(&local.into(), 0, codec).await;
            let read = entry.read_at_most(0, 1 << 20).await.unwrap();
            assert!(read == plain, "{codec:?}, {len}: {} read", read.len());
        }
    }
}

/// Where each chunk of [`framed`]'s `stream` cut at `chunk` starts, then the
/// length of 0 ending them, the block `ahead` bytes into the file.
fn chunk_places(stream: &[u8], chunk: usize, ahead: u64) -> Vec<ChunkPlace> {
    let mut at = ahead + 6;
    let mut places = Vec::new();
    for offset in (0..stream.len()).step_by(chunk) {
        places.push(ChunkPlace { offset: offset as u64, at });
        at += 5 + (stream.len() - offset).min(chunk) as u64;
    }
    places.push(ChunkPlace { offset: stream.len() as u64, at });
    places
}

/// **The first read of an entry reads its chunks once and keeps where each
/// parcel lies among them, and the next enters at its rows**
/// (`docs/design/decisions.md`, "D333", "D334"): one reader's until its end is
/// met; its index and its places then the dump's, by which another source of the
/// entry is split among readers and reads any of its rows reading a parcel or two of
/// the file, not the chunks ahead of it; and so does one of another opening told
/// both, as a cache tells them.
#[tokio::test]
async fn a_read_of_an_entry_read_before_enters_at_its_rows() {
    let plain = plaintext(WIDE);
    for codec in CODECS {
        let stream = stream(codec, &plain);
        for (chunk, blocks) in [(5000, true), (5000, false), (1 << 17, true)] {
            let at = format!("{codec:?}, {chunk} a chunk");
            let whole_file = framed(&stream, chunk, 1000, 7);
            let (held, local) = source_of(&whole_file);
            let file = Watched::over(local, blocks);
            let archive = file.owned();
            let first = entry(&archive, 1000, codec).await;
            file.read();
            assert!(advice(&first, WIDE).is_one_readers(), "{at}");
            assert_eq!((first.places(), first.data_end()), (None, None), "{at}");
            assert!(whole(&first, 1 << 20).await.unwrap() == plain, "{at}");
            let read = file.read();
            assert!(read < whole_file.len() * 11 / 10, "{at}: {read} of {}", whole_file.len());

            let indexes = archive.dump().compression_indexes();
            let [(Some(name), index)] = &indexes[..] else { panic!("{at}: {indexes:?}") };
            assert!(*name == named(7) && index.is_complete(), "{at}");
            let (places, chunks) = (first.places().unwrap(), chunk_places(&stream, chunk, 1000));
            assert!(places.iter().all(|place| chunks.contains(place)), "{at}");
            assert_eq!(places.last(), chunks.last(), "{at}");
            assert_eq!(first.data_end(), Some(chunks.last().unwrap().at + 5), "{at}");
            assert!(index.parcel_count() > 8, "{at}");
            if chunk == 5000 {
                // Each parcel's own, but the first, and the end.
                assert_eq!(places.len(), index.parcel_count(), "{at}");
            }

            // No place falls among zstd's blocks while an RLE table is held.
            let starts = std::iter::once(0).chain(places.iter().map(|place| place.offset));
            let widest = places.iter().zip(starts).map(|(end, start)| end.offset - start);
            let widest = widest.max().unwrap();
            assert!(codec == EntryCodec::Zstd || widest < stream.len() as u64 / 8, "{at}");

            let again = LocalFileSource::open(held.path()).unwrap();
            let again = Watched::over(again, blocks);
            let stored = EntryStored::Chunks(places);
            let told = again.owned().dump().load_entry_indexes([(named(7), stored, index.clone())]);
            assert!(told, "{at}");
            for (held, file) in [("another source", &file), ("another opening", &again)] {
                let at = format!("{at}, {held}");
                let later = entry(&file.owned(), 1000, codec).await;
                assert_eq!(later.extent().await.unwrap(), Extent::Exact(WIDE as u64), "{at}");
                assert!(later.parcel_decode_bytes(64 << 10).is_some(), "{at}");
                let split = advice(&later, WIDE);
                assert!(!split.is_one_readers() && split.max_partitions() != Some(1), "{at}");
                file.read();
                for from in (0..WIDE).step_by(WIDE / 7).chain([WIDE - 1000]) {
                    let rows = later.read_at_most(from as u64, 5000).await.unwrap();
                    assert!(rows[..] == plain[from..(from + 5000).min(WIDE)], "{at}: {from}");
                    let read = file.read() as u64;
                    assert!(read < 2 * widest + (128 << 10), "{at}: {read} read at {from}");
                }
                assert_eq!(later.data_end(), first.data_end(), "{at}");
            }
        }
    }
}

/// **A read stopped inside an entry keeps nothing of it**, neither index nor
/// places: its last reader's reads over, or one parked that gives back a pass of
/// its own, the next read begins at the entry's start and finds both.
#[tokio::test]
async fn a_read_stopped_short_leaves_no_places() {
    let plain = plaintext(WIDE);
    for codec in CODECS {
        let stream = stream(codec, &plain);
        let (_file, local) = source_of(&framed(&stream, 4096, 0, 7));
        let archive = OwnedSource::from(local);
        let entry = Arc::new(entry(&archive, 0, codec).await);
        let own = OwnedSource::built(Arc::clone(&entry));
        for parked in [true, false] {
            let reading = ReadingRun::new(Parallelism::workers(1, 64 << 20)).register(&own);
            let half = entry.read_at_most(0, WIDE / 2).await.unwrap();
            assert!(half[..] == plain[..WIDE / 2], "{codec:?}");
            assert_eq!(archive.holdings().passes(), 1, "{codec:?}");
            match parked {
                true => drop(ParkedReader::giving(&own, true)),
                false => drop(reading),
            }
            assert_eq!(archive.holdings().passes(), 0, "{codec:?}, {parked}");
            assert!(archive.dump().compression_indexes().is_empty(), "{codec:?}, {parked}");
            assert_eq!(entry.places(), None, "{codec:?}, {parked}");
        }
        assert!(whole(&entry, 1 << 20).await.unwrap() == plain, "{codec:?}");
        let indexes = archive.dump().compression_indexes();
        assert_eq!(entry.places().unwrap().len(), indexes[0].1.parcel_count(), "{codec:?}");
    }
}

/// **A pass reads on while its archive is cut under a granted wait**: its
/// plaintext is its owner's plaintext pool's and the framed bytes the stored
/// bytes' pool's, so with one slot in each it waits on neither holding its own
/// (`docs/design/decisions.md`, "D5", "D327").
#[tokio::test]
async fn a_pass_reads_on_while_its_archive_is_cut_under_a_granted_wait() {
    let plain = plaintext(300_000);
    let (_file, local) = source_of(&framed(&stream(EntryCodec::Lz4, &plain), 4096, 0, 7));
    let archive = OwnedSource::from(local);
    let entry = entry(&archive, 0, EntryCodec::Lz4).await;
    let (chunk, holdings) = (64 << 10, archive.holdings());
    holdings.set_read_size(chunk);
    let _run = ReadingRun::new(Parallelism::workers(1, chunk as u64)).register(&archive);
    holdings.set_policy(WaitPolicy::MayWait);

    let read = entry.blocking_read().expect("a file is read on the caller's thread");
    let (answer, answered) = std::sync::mpsc::channel();
    std::thread::spawn(move || answer.send(read.read_at_most(0, chunk).map(|read| read.len())));
    let wait = std::time::Duration::from_secs(30);
    let read = answered.recv_timeout(wait).expect("a pass never waits holding its own slot");
    assert_eq!(read.unwrap(), chunk);
}

/// What reading `bytes`, entry 7's data block, refuses, and how much of it was
/// read first.
async fn refused(bytes: &[u8], codec: EntryCodec) -> (usize, ArchiveRefusal) {
    let (_file, local) = source_of(bytes);
    let archive = OwnedSource::from(local);
    let entry = entry(&archive, 0, codec).await;
    let mut rows = 0;
    loop {
        match entry.read_at_most(rows as u64, 100_000).await {
            Ok(read) if read.is_empty() => panic!("{codec:?}: read whole"),
            Ok(read) => rows += read.len(),
            Err(Error::ArchiveRefused(why)) => {
                assert!(archive.dump().compression_indexes().is_empty(), "{codec:?}");
                assert_eq!(entry.places(), None, "{codec:?}");
                return (rows, why);
            }
            Err(other) => panic!("{codec:?}: {other:?}"),
        }
    }
}

/// **Damage is the entry's, named by its codec**: a stream ending inside chunks
/// that end whole, one followed by bytes, one that is not the codec's; and a
/// check that does not match is met by the read that reaches the stream's end,
/// the rows before it read. A file ending inside the chunks is the archive's
/// (`docs/design/decisions.md`, "D313"), and one whose chunks are not the entry's
/// is damaged, whatever its codec.
#[tokio::test]
async fn a_damaged_stream_is_refused_as_the_entry_s() {
    let plain = plaintext(300_000);
    for codec in CODECS {
        let whole = stream(codec, &plain);
        let said = async |stream: &[u8]| match refused(&framed(stream, 1000, 0, 7), codec).await {
            (_, ArchiveRefusal::EntryUndecodable { dump_id: 7, found, .. }) => found,
            other => panic!("{codec:?}: {other:?}"),
        };
        for cut in [0, 1, 10, whole.len() / 2, whole.len() - 1] {
            let found = said(&whole[..cut]).await;
            assert!(found.contains("ends early"), "{codec:?}, {cut}: {found}");
        }
        said(&[&whole[..], b"trailing"].concat()).await;
        said(&plain).await;
        let cut = framed(&whole, 1000, 0, 7);
        let (_, why) = refused(&cut[..cut.len() / 2], codec).await;
        assert_eq!(why, ArchiveRefusal::EntryCut(named(7)));
        let (_, why) = refused(&framed(&whole, 1000, 0, 8), codec).await;
        assert!(matches!(why, ArchiveRefusal::EntryDamaged { dump_id: 7, .. }), "{why:?}");
    }

    let mut zlib = stream(EntryCodec::Gzip, &plain);
    *zlib.last_mut().unwrap() ^= 1;
    let (rows, why) = refused(&framed(&zlib, 4096, 0, 7), EntryCodec::Gzip).await;
    let ArchiveRefusal::EntryUndecodable { codec: "gzip", found, .. } = why else { panic!() };
    assert!(rows >= 200_000 && found.contains("Adler-32"), "{rows}: {found}");
}

/// **A reader of a custom archive's entries is charged a first pass and a
/// framed read of the archive beside it**: zstd's by the window its first
/// entry's frame declares, and the least of one that does not read or is
/// nowhere yet; one reader recommended, which the entry's own advice repeats;
/// and an entry indexed is priced with the same framed read.
#[tokio::test]
async fn a_reader_is_charged_a_first_pass_over_the_chunks() {
    let plain = plaintext(100_000);
    let charge = async |codec, bytes: &[u8]| {
        let (_file, local) = source_of(bytes);
        let entry = CompressedEntry::in_chunks(&local.into(), 0, named(7), codec);
        entry.charge(0).await.unwrap()
    };
    let zstd = EntryCodec::Zstd;
    let [narrow, wide] = [20, 25].map(|log| framed(&windowed(&plain, log), 4096, 0, 7));
    let (narrow, wide) = (charge(zstd, &narrow).await, charge(zstd, &wide).await);
    assert!(narrow.decoder() < wide.decoder(), "{narrow:?}, {wide:?}");
    for codec in CODECS {
        let least = CompressedEntry::least_charge(codec);
        assert_eq!(charge(codec, b"#").await, least, "{codec:?}");
        assert_eq!(least.beside(5), 5 + FRAMED_READ, "{codec:?}");
    }
    assert!(CompressedEntry::least_charge(zstd).decoder() < narrow.decoder());

    let (_file, local) = source_of(&framed(&stream(EntryCodec::Gzip, &plain), 4096, 0, 7));
    let file = OwnedSource::from(local);
    let chunk = SCAN_CHUNK_DEFAULT_SIZE_BYTES;
    assert_eq!(file.default_worker_memory(chunk, crate::RowWork::Replayed).unwrap().decoder(), 0);
    let entry = entry(&file, 0, EntryCodec::Gzip).await;
    let memory = file.default_worker_memory(chunk, crate::RowWork::Replayed).unwrap();
    let charge = file.dump().entry_charge();
    assert_eq!(memory, charge.memory(chunk + FRAMED_READ, 0, crate::RowWork::Replayed));
    assert_eq!(file.default_workers(crate::RowWork::Passed), Recommendation::Workers(1));
    assert_eq!(entry.default_workers(crate::RowWork::Passed), Recommendation::Workers(1));
    assert_eq!(entry.default_worker_memory(chunk, crate::RowWork::Replayed), Some(memory));
    let advice = entry.partitions(0..10, chunk, DEFAULT_MEMORY_BUDGET);
    assert!(advice.max_partitions() == Some(1) && advice.is_one_readers());
    assert_eq!(advice.partition_bytes(), memory.bytes_per_worker());

    whole(&entry, 1 << 20).await.unwrap();
    let priced = || entry.partitions(0..10, chunk, DEFAULT_MEMORY_BUDGET).partition_bytes();
    let framed = priced();
    file.dump().set_entry_charge(EntryCharge::passing(1, 1));
    assert_eq!(framed, priced() + FRAMED_READ as u64);
}

/// **An entry declaring a wider window than its archive's readers are charged
/// is refused where its run's floor cannot hold the difference**, by name and
/// before it decodes a byte, in the least allowance that reads it.
#[tokio::test]
async fn a_wider_entry_past_the_runs_floor_is_refused_by_name() {
    let plain = plaintext(100_000);
    let narrow = framed(&windowed(&plain, 20), 4096, 0, 7);
    let bytes = [&narrow[..], &framed(&windowed(&plain, 27), 4096, 0, 7)].concat();
    let (_file, local) = source_of(&bytes);
    let file = OwnedSource::from(local);
    entry(&file, 0, EntryCodec::Zstd).await;
    let request = ArrangementRequest::of(
        &*file,
        SCAN_CHUNK_DEFAULT_SIZE_BYTES,
        crate::RowWork::Recorded,
        Some(1),
    );
    let reads = async |allowance: u64| {
        let arrangement = Arrangement::resolve(&Allowance::Stated(allowance), request).unwrap();
        let start = narrow.len() as u64;
        let own = CompressedEntry::in_chunks(&file, start, named(7), EntryCodec::Zstd);
        own.hint_floor(arrangement.ledger().run_floor());
        whole(&own, 1 << 20).await
    };
    let refused = reads(400 << 20).await.unwrap_err();
    let said = refused.to_string();
    let Error::LineOutgrowsMemory { offset, least: Some(least), .. } = refused else {
        panic!("{refused:?}")
    };
    assert_eq!((offset.entry(), offset.offset()), (Some(&*named(7)), 0));
    assert!(said.contains("to decode entry 7 (TABLE DATA public.t): one decode"), "{said}");
    assert!(reads(least).await.unwrap() == plain);
}

/// The source an archive's file is opened as.
#[test]
fn a_local_file_takes_the_hint_of_its_archive() {
    let (file, _) = source_of(b"#");
    let file = LocalFileSource::open(file.path()).unwrap();
    file.dump().set_entry_charge(EntryCharge::passing(5, 5));
    assert_eq!(
        file.default_worker_memory(SCAN_CHUNK_DEFAULT_SIZE_BYTES, crate::RowWork::Replayed)
            .unwrap()
            .decoder(),
        5
    );
}
