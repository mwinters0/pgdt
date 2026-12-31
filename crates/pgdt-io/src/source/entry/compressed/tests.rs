//! A directory's compressed entry, under each codec: its first read against
//! its plaintext, what that leaves the dump, a later read entering at its
//! rows, what is dropped with a read stopped short, and the damage named.

use std::io::Write;
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU64, Ordering};

use flate2::write::GzEncoder;

use super::*;
use crate::partition::{HeldBack, Placed, Places as _};
use crate::source::directory::CONTENTS_FILE;
use crate::test_support::lz4_frame;
use crate::{
    DEFAULT_MEMORY_BUDGET, DirectorySource, EntryStored, Parallelism, ParkedReader,
    SCAN_CHUNK_DEFAULT_SIZE_BYTES, WaitPolicy,
};

const CODECS: [EntryCodec; 3] = [EntryCodec::Gzip, EntryCodec::Lz4, EntryCodec::Zstd];

/// A checkpoint's distance under which [`plaintext`] of [`WIDE`] bytes spans
/// several pallets.
const SPACING: NonZeroU64 = NonZeroU64::new(256 << 10).unwrap();
const WIDE: usize = 12 << 20;

/// `bytes` bytes, no two runs of them alike.
fn plaintext(bytes: usize) -> Vec<u8> {
    (0u32..).flat_map(|i| format!("{i}\n").into_bytes()).take(bytes).collect()
}

/// The entry `dump_id`, holding a table's rows.
fn named(dump_id: u32) -> Arc<EntryName> {
    let (kind, table) = ("TABLE DATA".into(), Some("public.t".into()));
    Arc::new(EntryName { place: dump_id, dump_id, kind, table })
}

/// `plain` as a zstd frame declaring a window of `1 << log` bytes.
fn windowed(plain: &[u8], log: u32) -> Vec<u8> {
    let mut encoder = zstd::stream::Encoder::new(Vec::new(), 1).unwrap();
    encoder.window_log(log).unwrap();
    encoder.write_all(plain).unwrap();
    encoder.finish().unwrap()
}

/// `plain` as a directory's file under `codec`: a gzip one a gzip file of two
/// members, as `gzread` reads one (I116).
fn file_stream(codec: EntryCodec, plain: &[u8]) -> Vec<u8> {
    let member = |plain: &[u8]| {
        let mut encoder = GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(plain).unwrap();
        encoder.finish().unwrap()
    };
    match codec {
        EntryCodec::Gzip => {
            [member(&plain[..plain.len() / 3]), member(&plain[plain.len() / 3..])].concat()
        }
        EntryCodec::Lz4 => lz4_frame(plain),
        EntryCodec::Zstd => windowed(plain, 16),
    }
}

/// A directory of one entry's file each, `files` by dump id, spaced as a wide
/// entry's checkpoints would be.
fn directory(files: &[(u32, &[u8])]) -> (tempfile::TempDir, OwnedSource) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(CONTENTS_FILE), "contents").unwrap();
    for (dump_id, bytes) in files {
        std::fs::write(dir.path().join(format!("{dump_id}.dat")), bytes).unwrap();
    }
    let archive = OwnedSource::from(DirectorySource::open(dir.path()).unwrap());
    archive.dump().space_entries(SPACING);
    (dir, archive)
}

/// Entry `dump_id` of `archive`, compressed by `codec`, its archive told what
/// a reader of it is charged.
async fn entry(archive: &OwnedSource, dump_id: u32, codec: EntryCodec) -> CompressedEntry {
    let entry =
        CompressedEntry::open(archive, &format!("{dump_id}.dat"), named(dump_id), codec).unwrap();
    archive.dump().set_entry_charge(entry.charge(0).await.unwrap());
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

/// Counts the bytes read of the stream.
struct Counted {
    stream: Arc<dyn Positioned>,
    read: Arc<AtomicU64>,
}

impl Positioned for Counted {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let read = self.stream.read_at(offset, buf)?;
        self.read.fetch_add(read as u64, Ordering::Relaxed);
        Ok(read)
    }

    fn size(&self) -> std::io::Result<Option<u64>> {
        self.stream.size()
    }
}

/// `entry` over a stream counting the bytes read of it.
fn counted(mut entry: CompressedEntry) -> (CompressedEntry, Arc<AtomicU64>) {
    let read = Arc::new(AtomicU64::new(0));
    let reading = Arc::get_mut(&mut entry.entry).unwrap();
    reading.stream =
        Arc::new(Counted { stream: Arc::clone(&reading.stream), read: Arc::clone(&read) });
    (entry, read)
}

/// The entry answers for every method of the trait, none left to a default
/// that would answer for another source.
#[test]
fn a_compressed_entry_answers_every_method_of_the_trait() {
    fn declared<'t>(text: &'t str, opening: &str) -> Vec<&'t str> {
        let body = text.split_once(opening).unwrap().1.split_once("\n}\n").unwrap().0;
        let names = body.lines().filter_map(|line| line.strip_prefix("    fn "));
        let mut names: Vec<&str> =
            names.map(|rest| rest.split(['(', '<']).next().unwrap()).collect();
        names.sort_unstable();
        names
    }
    let methods = declared(include_str!("../../../source.rs"), "pub trait ByteRangeSource");
    let answered =
        declared(include_str!("../compressed.rs"), "impl ByteRangeSource for CompressedEntry");
    assert_eq!(answered, methods);
}

/// **The first read of an entry indexes it and the next enters at its rows**
/// (`docs/design/decisions.md`, "D333"): one reader's until its end is met,
/// its index then the dump's, by which another source of the entry is split
/// among readers and reads its last rows decoding a parcel or two; and so does
/// one of another opening told the index, as a cache tells it.
#[tokio::test]
async fn a_read_of_an_entry_read_before_enters_at_its_rows() {
    let plain = plaintext(WIDE);
    for codec in CODECS {
        let stream = file_stream(codec, &plain);
        let (_dir, archive) = directory(&[(7, &stream)]);
        let first = entry(&archive, 7, codec).await;
        assert!(advice(&first, WIDE).is_one_readers(), "{codec:?}");
        assert_eq!(
            first.default_workers(crate::RowWork::Passed),
            Recommendation::Workers(1),
            "{codec:?}"
        );
        assert_eq!(first.extent().await.unwrap(), Extent::Open { at_least: 0 }, "{codec:?}");
        assert_eq!(first.parcel_decode_bytes(64 << 10), None, "{codec:?}");
        assert!(whole(&first, 1 << 20).await.unwrap() == plain, "{codec:?}");
        assert!(first.entry.passing().pass.is_none(), "{codec:?}: the pass is over");

        let indexes = archive.dump().compression_indexes();
        let [(Some(name), index)] = &indexes[..] else { panic!("{codec:?}: {indexes:?}") };
        assert!(*name == named(7) && index.is_complete(), "{codec:?}");

        let again = DirectorySource::open(archive.dump().directory().unwrap().path()).unwrap();
        let again = OwnedSource::from(again);
        let rows = [(named(7), EntryStored::File(stream.len() as u64), index.clone())];
        assert!(again.dump().load_entry_indexes(rows), "{codec:?}");
        for (held, archive) in [("another source", &archive), ("another opening", &again)] {
            let at = format!("{codec:?}, {held}");
            let (later, read) = counted(entry(archive, 7, codec).await);
            assert_eq!(later.extent().await.unwrap(), Extent::Exact(WIDE as u64), "{at}");
            assert!(later.parcel_decode_bytes(64 << 10).is_some(), "{at}");
            let split = advice(&later, WIDE);
            assert!(!split.is_one_readers() && split.max_partitions() != Some(1), "{at}");
            let workers = Recommendation::Workers(crate::cores::reading(index.pallet_count()));
            assert_eq!(archive.default_workers(crate::RowWork::Passed), workers, "{at}");
            assert_eq!(later.default_workers(crate::RowWork::Passed), workers, "{at}");
            let from = WIDE - 1000;
            let rows = later.read_at_most(from as u64, 5000).await.unwrap();
            assert!(rows[..] == plain[from..], "{at}");
            let read = read.load(Ordering::Relaxed);
            assert!(read < stream.len() as u64 / 4, "{at}: {read} of {} read", stream.len());
        }
    }
}

/// **The bytes behind an entry's rows are not decoded for again**: a read of the
/// last the pass answered is out of what it kept, one at the entry's end empty,
/// and nothing of the stream is read for either.
#[tokio::test]
async fn the_end_of_an_entry_just_read_is_kept() {
    let plain = plaintext(300_000);
    for codec in CODECS {
        let (_dir, archive) = directory(&[(7, &file_stream(codec, &plain))]);
        let (entry, read) = counted(entry(&archive, 7, codec).await);
        let rows = entry.read_at_most(0, 1 << 20).await.unwrap();
        assert!(rows[..] == plain[..], "{codec:?}");
        read.store(0, Ordering::Relaxed);
        for (from, len) in [(plain.len() - 2, 2), (plain.len() - 10, 64 << 10), (plain.len(), 9)] {
            let end = entry.read_at_most(from as u64, len).await.unwrap();
            assert!(end[..] == plain[from..(from + len).min(plain.len())], "{codec:?}, {from}");
        }
        assert_eq!(read.load(Ordering::Relaxed), 0, "{codec:?}");
        assert!(entry.read_range(plain.len() as u64 - 2, 3).await.is_err(), "{codec:?}");
    }
}

/// **Only a read that reaches the entry's end leaves its last bytes kept**: a
/// pass ending ahead of its reader ends in a read short of it, whose own last
/// bytes would answer the next read short.
#[test]
fn a_read_short_of_the_end_keeps_no_last_bytes() {
    let read = Bytes::from(vec![7; 200]);
    let mut passing = Passing::default();
    passing.over(100, &read, 400);
    assert_eq!(passing.tail_from(290, 20), None);
    passing.over(100, &read, 300);
    assert_eq!(passing.tail_from(290, 20), Some(read.slice(190..)));
}

/// **An entry whose pass decodes ahead of its reader is read whole**, the pass
/// meeting its end while its reader is short of it: the next reads are the
/// index's, the last bytes among them, and the index is the one a pass in step
/// with its reader builds.
#[tokio::test(flavor = "multi_thread")]
async fn an_entry_s_pass_ends_ahead_of_its_reader() {
    let plain = plaintext(WIDE);
    let len = 64 << 10;
    for codec in CODECS {
        let stream = file_stream(codec, &plain);
        let mut built = Vec::new();
        for gathers in [false, true] {
            let what = format!("{codec:?}, {gathers}");
            let (_dir, archive) = directory(&[(7, &stream)]);
            let entry = Arc::new(entry(&archive, 7, codec).await);
            let own = OwnedSource::built(Arc::clone(&entry));
            let _reading = ReadingRun::new(Parallelism::workers(8, 4 << 30)).register(&own);
            let _scanning = gathers.then(|| own.holdings().scanning());
            let near = WIDE - (400 << 10);
            for from in (0..WIDE).step_by(len) {
                let read = entry.read_at_most(from as u64, len).await.unwrap();
                assert!(read[..] == plain[from..(from + len).min(WIDE)], "{what}: at {from}");
                let started = std::time::Instant::now();
                // The pass's thread files the index, and then is counted no more.
                let passes = || {
                    archive.dump().compression_indexes().is_empty()
                        || archive.holdings().passes() > 0
                };
                while gathers && from > near && passes() {
                    assert!(started.elapsed().as_secs() < 20, "{what}: no index at {from}");
                    tokio::task::yield_now().await;
                }
                let over = !archive.dump().compression_indexes().is_empty();
                assert!(gathers || !over, "{what}: over at {from}");
            }
            let end = entry.read_at_most(WIDE as u64 - 2, 9).await.unwrap();
            assert!(end[..] == plain[WIDE - 2..], "{what}");
            assert_eq!(archive.holdings().passes(), 0, "{what}");
            built.push(archive.dump().compression_indexes());
        }
        let [(_, in_step), (_, ahead)] = [&built[0][0], &built[1][0]];
        assert_eq!(in_step, ahead, "{codec:?}");
    }
}

/// **An advice asked as the pass hands over is answered**, the pass there still and
/// counted among those running no longer: cuts it places none of, each a piece
/// read alone.
#[tokio::test]
async fn an_advice_is_answered_as_a_pass_hands_over() {
    let plain = plaintext(WIDE);
    let (_dir, archive) = directory(&[(7, &file_stream(EntryCodec::Zstd, &plain))]);
    let entry = Arc::new(entry(&archive, 7, EntryCodec::Zstd).await);
    let own = OwnedSource::built(Arc::clone(&entry));
    let _reading = ReadingRun::new(Parallelism::workers(8, 4 << 30)).register(&own);
    entry.read_at_most(0, 1 << 10).await.unwrap();
    let pass = entry.entry.passing().pass.clone().expect("a read begins it");
    assert!(whole(&entry, 1 << 20).await.unwrap() == plain);
    assert_eq!(archive.holdings().passes(), 0);
    entry.entry.passing().pass = Some(pass);
    let _scanning = own.holdings().scanning();
    assert!(entry.entry.decodes_ahead(archive.dump().entry_filing(64 << 10, false)));
    let cuts = entry.entry.cuts(0..WIDE as u64, 64 << 10, 1 << 20);
    assert_eq!(cuts.piece_end(0), Placed::Resting);
}

/// **An advice places pieces where the pass a read then begins goes ahead**, and at
/// not a byte less: the two ask one bill of one budget
/// (`docs/design/decisions.md`, "D344"). **A byte less, and both say the bill the
/// budget is short of**; one whose rows nothing records says that instead, and one no
/// run reads, or with no thread for the pass, neither.
#[tokio::test(flavor = "multi_thread")]
async fn an_advice_and_the_pass_it_awaits_go_ahead_alike() {
    let plain = plaintext(WIDE);
    let chunk = 64 << 10;
    for codec in CODECS {
        let (_dir, archive) = directory(&[(7, &file_stream(codec, &plain))]);
        let entry = Arc::new(entry(&archive, 7, codec).await);
        let own = OwnedSource::built(Arc::clone(&entry));
        own.holdings().set_read_size(chunk);
        let ahead = archive.dump().entry_filing(chunk, codec == EntryCodec::Gzip);
        let held_back = |jobs| {
            let _reading = ReadingRun::new(Parallelism::workers(jobs, 1)).register(&own);
            entry.partitions(0..WIDE as u64, chunk, 1).held_back()
        };
        assert_eq!(held_back(2), Some(HeldBack::RowsPassed), "{codec:?}: rows only passed");
        let scanning = own.holdings().scanning();
        assert_eq!(held_back(1), None, "{codec:?}: one worker");
        assert_eq!(held_back(2), Some(HeldBack::Budget(ahead)), "{codec:?}");
        let elsewhere = ReadingRun::new(Parallelism::workers(2, 1)).register(&archive);
        let unread = entry.partitions(0..WIDE as u64, chunk, 1).held_back();
        assert_eq!(unread, None, "{codec:?}: a plan's asking, as a run reads another");
        drop((elsewhere, scanning));
        for (bytes, goes) in [(ahead.at(2) - 1, false), (ahead.at(2), true)] {
            let _reading = ReadingRun::new(Parallelism::workers(2, bytes)).register(&own);
            let _scanning = own.holdings().scanning();
            let advice = entry.partitions(0..WIDE as u64, chunk, bytes);
            assert_eq!(advice.placing().is_some(), goes, "{codec:?}");
            assert_eq!(advice.held_back(), (!goes).then_some(HeldBack::Budget(ahead)), "{codec:?}");
            entry.read_at_most(0, 1000).await.unwrap();
            let pass = entry.entry.passing().pass.clone().expect("a read begins it");
            let advice = pass.partitions(0..WIDE as u64, chunk, bytes);
            assert_eq!(advice.placing().is_some(), goes, "{codec:?}: the pass");
            let short = advice.held_back().map(|held| match held {
                HeldBack::Budget(bill) => bill.at(2),
                HeldBack::RowsPassed => panic!("{codec:?}: they are scanned"),
            });
            assert_eq!(short, (!goes).then_some(ahead.at(2)), "{codec:?}: the pass");
        }
    }
}

/// **A gzip file's advice costs what its run was carved by**, its tasks and its
/// readers apart (`docs/design/decisions.md`, "D344"): placed from two workers
/// whether or not the archive's longest file has a reach for a task.
#[tokio::test]
async fn a_gzip_file_s_advice_costs_what_its_run_was_carved_by() {
    let chunk = SCAN_CHUNK_DEFAULT_SIZE_BYTES;
    for longest in [1 << 30, 9 << 20, 1] {
        let (_dir, archive) = directory(&[(7, &file_stream(EntryCodec::Gzip, b"1\n"))]);
        archive.dump().keep_windows(crate::WindowStore::default().unbudgeted());
        let entry = Arc::new(entry(&archive, 7, EntryCodec::Gzip).await);
        archive.dump().set_entry_charge(entry.charge(longest).await.unwrap());
        let own = OwnedSource::built(Arc::clone(&entry));
        let work = crate::RowWork::Recorded;
        let bill = archive.default_worker_memory(chunk, work).unwrap();
        for jobs in 1..=24 {
            let what = format!("{longest} bytes, at {jobs}");
            let run = ReadingRun::new(Parallelism::workers(jobs, bill.at(jobs)));
            let _reading = run.register(&own);
            let _scanning = own.holdings().scanning();
            let advice = entry.partitions(0..1 << 40, chunk, bill.at(jobs));
            assert_eq!(advice.placing().is_some(), jobs > 1, "{what}");
            if jobs > 1 {
                assert_eq!(advice.worker_memory().at(jobs), bill.at(jobs), "{what}");
            }
        }
    }
}

/// **A read stopped inside an entry keeps nothing of it**: its last reader's
/// reads over, or one parked that gives back a pass of its own, the pass is dropped and no index is the dump's; the
/// next read begins at the entry's start and reads it whole.
#[tokio::test]
async fn a_read_stopped_short_leaves_no_index() {
    let plain = plaintext(WIDE);
    for codec in CODECS {
        let (_dir, archive) = directory(&[(7, &file_stream(codec, &plain))]);
        let entry = Arc::new(entry(&archive, 7, codec).await);
        let own = OwnedSource::built(Arc::clone(&entry));
        for parked in [true, false] {
            let reading = ReadingRun::new(Parallelism::workers(1, 64 << 20)).register(&own);
            let half = entry.read_at_most(0, WIDE / 2).await.unwrap();
            assert!(half[..] == plain[..WIDE / 2], "{codec:?}");
            assert!(entry.entry.passing().pass.is_some(), "{codec:?}");
            assert_eq!(archive.holdings().passes(), 1, "{codec:?}");
            match parked {
                true => drop(ParkedReader::giving(&own, true)),
                false => drop(reading),
            }
            assert!(entry.entry.passing().pass.is_none(), "{codec:?}, {parked}");
            assert_eq!(archive.holdings().passes(), 0, "{codec:?}, {parked}");
            assert!(archive.dump().compression_indexes().is_empty(), "{codec:?}, {parked}");
        }
        assert!(whole(&entry, 1 << 20).await.unwrap() == plain, "{codec:?}");
        assert_eq!(archive.dump().compression_indexes().len(), 1, "{codec:?}");
    }
}

/// Where the piece of `advice` beginning at `start` ends, once a pass decoding it
/// has said.
async fn placed(advice: &Partitioning, start: u64) -> Placed {
    let placing = advice.placing().expect("its pass places its pieces");
    loop {
        let moved = placing.moved();
        match placing.piece_end(start) {
            Placed::Coming => {
                let wait = std::time::Duration::from_secs(20);
                tokio::time::timeout(wait, moved).await.expect("the pass moves");
            }
            placed => return placed,
        }
    }
}

/// **A pass begins at a read, never at the advice nor at a cut, places the pieces
/// of a leader that asked before it, and lasts as long as a run reads the entry**: a mapping reader's park leaves it,
/// one giving back a pass of its own drops it, and so does the last run's end
/// (`docs/design/decisions.md`, "D333", "D345").
#[tokio::test(flavor = "multi_thread")]
async fn a_pass_begins_at_a_read_and_lasts_while_a_run_reads() {
    let plain = plaintext(WIDE);
    for codec in CODECS {
        let (_dir, archive) = directory(&[(7, &file_stream(codec, &plain))]);
        let entry = Arc::new(entry(&archive, 7, codec).await);
        let own = OwnedSource::built(Arc::clone(&entry));
        let passes = || archive.holdings().passes();
        let run = ReadingRun::new(Parallelism::workers(4, 4 << 30));

        let scanning = own.holdings().scanning();
        assert!(advice(&entry, WIDE).placing().is_none(), "{codec:?}: a plan's asking");
        let reading = run.register(&own);
        drop(scanning);
        assert!(advice(&entry, WIDE).placing().is_none(), "{codec:?}: rows only passed");
        let _scanning = own.holdings().scanning();
        let cut = advice(&entry, WIDE);
        assert_eq!((passes(), entry.entry.passing().pass.is_some()), (0, false), "{codec:?}");
        assert_eq!(placed(&cut, 0).await, Placed::Resting, "{codec:?}: a read is to begin it");
        assert_eq!((passes(), entry.entry.passing().pass.is_some()), (0, false), "{codec:?}");
        entry.read_at_most(0, 1000).await.unwrap();
        let Placed::At(end) = placed(&cut, 0).await else { panic!("{codec:?}: no piece") };
        assert!((SPACING.get()..WIDE as u64).contains(&end), "{codec:?}: {end}");
        let Placed::At(next) = placed(&cut, end).await else { panic!("{codec:?}: no second") };
        assert!(next > end, "{codec:?}");
        assert_eq!(passes(), 1, "{codec:?}");
        let begun = entry.entry.passing().pass.clone().expect("the read began it");
        drop(ParkedReader::park(&own));
        let rows = entry.read_at_most(end - 10, 20).await.unwrap();
        assert!(rows[..] == plain[end as usize - 10..end as usize + 10], "{codec:?}");
        match entry.extent().await.unwrap() {
            Extent::Open { at_least } => assert!(at_least >= end, "{codec:?}: {at_least}"),
            Extent::Exact(whole) => assert_eq!(whole, WIDE as u64, "{codec:?}"),
        }
        let kept = entry.entry.passing().pass.clone().expect("a mapping reader's park leaves it");
        assert!(Arc::ptr_eq(&begun, &kept), "{codec:?}");
        drop((begun, kept, ParkedReader::giving(&own, true)));
        assert!(entry.entry.passing().pass.is_none(), "{codec:?}");

        entry.read_at_most(0, 1000).await.unwrap();
        assert!(entry.entry.passing().pass.is_some(), "{codec:?}");
        let late = advice(&entry, WIDE);
        assert_eq!(placed(&late, 0).await, Placed::At(end), "{codec:?}: one running places them");
        drop(reading);
        assert!(entry.entry.passing().pass.is_none(), "{codec:?}");
    }
}

/// **A pass that failed is kept while a run reads the entry**, answering what lies
/// before where it stopped and refusing each read past it as it refused the first,
/// and dropped as that run ends; with none reading, at once.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_pass_refuses_each_read_alike_while_a_run_reads() {
    let plain = plaintext(WIDE);
    let cut_short = |read: Result<Bytes>, what: &str| match read {
        Err(Error::ArchiveRefused(ArchiveRefusal::EntryCut(name))) => assert_eq!(name, named(7)),
        other => panic!("{what}: {:?}", other.map(|read| read.len())),
    };
    for codec in CODECS {
        for gathers in [false, true] {
            let what = format!("{codec:?}, {gathers}");
            let stream = file_stream(codec, &plain);
            let (_dir, archive) = directory(&[(7, &stream[..stream.len() / 2])]);
            let entry = Arc::new(entry(&archive, 7, codec).await);
            let own = OwnedSource::built(Arc::clone(&entry));
            let reading = ReadingRun::new(Parallelism::workers(4, 4 << 30)).register(&own);
            let _scanning = gathers.then(|| own.holdings().scanning());
            cut_short(entry.read_at_most(0, WIDE).await, &what);
            let failed = entry.entry.passing().pass.clone().expect("it is kept");
            for _ in 0..3 {
                cut_short(entry.read_at_most(WIDE as u64 - 10, 10).await, &what);
            }
            let head = entry.read_at_most(1000, 5000).await.unwrap();
            assert!(head[..] == plain[1000..6000], "{what}");
            let kept = entry.entry.passing().pass.clone().expect("it is kept still");
            assert!(Arc::ptr_eq(&failed, &kept), "{what}");
            drop(reading);
            assert!(entry.entry.passing().pass.is_none(), "{what}");
            cut_short(entry.read_at_most(0, WIDE).await, &what);
            assert!(entry.entry.passing().pass.is_none(), "{what}: with no run reading");
        }
    }
}

/// Fails one read of the stream each time it is told to.
struct Failing {
    stream: Arc<dyn Positioned>,
    next: Arc<std::sync::atomic::AtomicBool>,
}

impl Positioned for Failing {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        match self.next.swap(false, Ordering::Relaxed) {
            true => Err(std::io::Error::other("the disk is away")),
            false => self.stream.read_at(offset, buf),
        }
    }

    fn size(&self) -> std::io::Result<Option<u64>> {
        self.stream.size()
    }
}

/// **A read whose stream fails it alone leaves the pass to the next**, which goes
/// on from where the decode stands.
#[tokio::test(flavor = "multi_thread")]
async fn a_read_failing_alone_leaves_the_pass() {
    let plain = plaintext(WIDE);
    for codec in CODECS {
        let (_dir, archive) = directory(&[(7, &file_stream(codec, &plain))]);
        let mut entry = entry(&archive, 7, codec).await;
        let next = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reading = Arc::get_mut(&mut entry.entry).unwrap();
        reading.stream =
            Arc::new(Failing { stream: Arc::clone(&reading.stream), next: Arc::clone(&next) });
        let entry = Arc::new(entry);
        let own = OwnedSource::built(Arc::clone(&entry));
        let _reading = ReadingRun::new(Parallelism::workers(1, 64 << 20)).register(&own);
        entry.read_at_most(0, 1000).await.unwrap();
        let begun = entry.entry.passing().pass.clone().expect("a read began it");
        next.store(true, Ordering::Relaxed);
        let failed = entry.read_at_most(1000, WIDE).await.unwrap_err();
        assert!(failed.to_string().contains("the disk is away"), "{codec:?}: {failed}");
        let kept = entry.entry.passing().pass.clone().expect("it is left");
        assert!(Arc::ptr_eq(&begun, &kept), "{codec:?}");
        assert!(whole(&entry, 1 << 20).await.unwrap() == plain, "{codec:?}");
    }
}

/// **A file ending inside its stream is cut short**; one that is not its codec's, or that goes on past its stream, is
/// damaged, each named the entry's (`docs/design/decisions.md`, "D313"); and
/// none leaves an index.
#[tokio::test]
async fn a_damaged_file_is_refused_as_the_entry_s() {
    let plain = plaintext(300_000);
    for codec in CODECS {
        let stream = file_stream(codec, &plain);
        let read = async |bytes: &[u8]| {
            let (_dir, archive) = directory(&[(7, bytes)]);
            let entry = entry(&archive, 7, codec).await;
            let read = whole(&entry, 100_000).await;
            if read.is_err() {
                assert!(archive.dump().compression_indexes().is_empty(), "{codec:?}");
            }
            read
        };
        assert!(read(&stream).await.unwrap() == plain, "{codec:?}");
        for cut in [0, 1, 10, stream.len() / 2, stream.len() - 1] {
            match read(&stream[..cut]).await {
                Err(Error::ArchiveRefused(why)) => {
                    assert_eq!(why, ArchiveRefusal::EntryCut(named(7)), "{codec:?}, {cut}");
                }
                other => panic!("{codec:?}, {cut}: {:?}", other.map(|rows| rows.len())),
            }
        }
        for damaged in [&[&stream[..], b"trailing bytes"].concat()[..], &plain[..]] {
            match read(damaged).await {
                Err(Error::ArchiveRefused(ArchiveRefusal::EntryUndecodable {
                    dump_id, ..
                })) => assert_eq!(dump_id, 7, "{codec:?}"),
                other => panic!("{codec:?}: {:?}", other.map(|rows| rows.len())),
            }
        }
    }
}

/// **Entries passed abreast each answer their own rows**, and none counts
/// among its archive's passes once it is over.
#[tokio::test(flavor = "multi_thread")]
async fn entries_are_passed_abreast() {
    let plain = plaintext(WIDE);
    let stream = file_stream(EntryCodec::Gzip, &plain);
    let (_dir, archive) = directory(&[(7, &stream), (8, &stream)]);
    let (one, two) =
        (entry(&archive, 7, EntryCodec::Gzip).await, entry(&archive, 8, EntryCodec::Gzip).await);
    for entry in [&one, &two] {
        entry.read_at_most(0, 1000).await.unwrap();
    }
    assert_eq!(archive.holdings().passes(), 2);
    let (first, second) = tokio::join!(whole(&one, 1 << 20), whole(&two, 1 << 20));
    assert!(first.unwrap() == plain && second.unwrap() == plain);
    assert_eq!(archive.holdings().passes(), 0);
}

/// **A pass reads on while another's file is cut under a granted wait**: its
/// plaintext is its owner's plaintext pool's and its input the stored bytes'
/// pool's, so with one slot in each it waits on neither holding its own
/// (`docs/design/decisions.md`, "D5", "D327").
#[tokio::test]
async fn a_pass_reads_on_while_another_s_file_is_cut_under_a_granted_wait() {
    let plain = plaintext(300_000);
    let (_dir, archive) =
        directory(&[(7, &file_stream(EntryCodec::Gzip, &plain)), (8, &plain[..])]);
    let entry = entry(&archive, 7, EntryCodec::Gzip).await;
    let cut = OwnedSource::from(crate::EntryFileSource::open(&archive, "8.dat").unwrap());

    // One slot a pool: a run of one reader whose budget holds one chunk, and
    // the split's grant to the file it cuts.
    let (chunk, holdings) = (64 << 10, archive.holdings());
    holdings.set_read_size(chunk);
    let _run = ReadingRun::new(Parallelism::workers(1, chunk as u64)).register(&cut);
    holdings.set_policy(WaitPolicy::MayWait);

    let read = entry.blocking_read().expect("a file is read on the caller's thread");
    let (answer, answered) = std::sync::mpsc::channel();
    std::thread::spawn(move || answer.send(read.read_at_most(0, chunk).map(|read| read.len())));
    let wait = std::time::Duration::from_secs(30);
    let read = answered.recv_timeout(wait).expect("a pass never waits holding its own slot");
    assert_eq!(read.unwrap(), chunk);
}

/// **A reader of a directory's entries is charged a first pass**: zstd's by
/// the window its first entry's frame declares, gzip's a task's too where an
/// entry is long enough to be decoded ahead in; one reader recommended, which
/// the entry's own advice repeats, and nothing of an entry whose first bytes
/// do not read but the least.
#[tokio::test]
async fn a_reader_is_charged_a_first_pass() {
    let plain = plaintext(100_000);
    let (narrow, wide) = (windowed(&plain, 20), windowed(&plain, 25));
    let short = file_stream(EntryCodec::Gzip, b"1");
    let (_dir, archive) =
        directory(&[(1, &narrow), (2, &wide), (3, b"#"), (4, &short), (5, &short)]);
    let charge = async |dump_id, codec, longest| {
        let charge = entry(&archive, dump_id, codec).await.charge(longest).await.unwrap();
        charge.memory(0, 0, crate::RowWork::Replayed)
    };
    let zstd = EntryCodec::Zstd;
    let (narrow, wide) = (charge(1, zstd, 0).await, charge(2, zstd, 0).await);
    assert!(wide.decoder() > narrow.decoder(), "{narrow:?}, {wide:?}");
    assert!(charge(3, zstd, 0).await.decoder() < narrow.decoder());
    let (serial, ahead) =
        (charge(4, EntryCodec::Gzip, 1).await, charge(4, EntryCodec::Gzip, 1 << 40).await);
    assert_eq!(serial.decoder(), ahead.decoder());
    assert!(serial.bytes_per_worker() < ahead.bytes_per_worker(), "{serial:?}, {ahead:?}");

    let entry = entry(&archive, 2, zstd).await;
    let chunk = SCAN_CHUNK_DEFAULT_SIZE_BYTES;
    let memory = archive.default_worker_memory(chunk, crate::RowWork::Replayed).unwrap();
    assert!(memory.bytes_per_worker() >= chunk as u64 + wide.bytes_per_worker());
    assert_eq!(archive.default_workers(crate::RowWork::Passed), Recommendation::Workers(1));
    assert_eq!(entry.default_workers(crate::RowWork::Passed), Recommendation::Workers(1));
    assert_eq!(entry.default_worker_memory(chunk, crate::RowWork::Replayed), Some(memory));
    let advice = entry.partitions(0..10, chunk, DEFAULT_MEMORY_BUDGET);
    assert!(advice.max_partitions() == Some(1) && advice.is_one_readers());
    assert_eq!(advice.partition_bytes(), memory.bytes_per_worker());
}

/// **An entry declaring a wider window than its archive's readers are charged
/// is refused where its run's floor cannot hold the difference**, by name,
/// wherever in the entry the frame is, before it decodes a byte of it.
#[tokio::test]
async fn a_wider_entry_past_the_runs_floor_is_refused_by_name() {
    use crate::{Allowance, Arrangement, ArrangementRequest};
    let plain = plaintext(100_000);
    let (narrow, wide) = (windowed(&plain, 20), windowed(&plain, 27));
    let behind = [&narrow[..], &wide].concat();
    for (bytes, rows) in [(&wide, 1), (&behind, 2)] {
        let (_dir, archive) = directory(&[(1, &narrow), (2, bytes)]);
        entry(&archive, 1, EntryCodec::Zstd).await;
        let request =
            ArrangementRequest::of(&**archive.source(), 1 << 20, crate::RowWork::Recorded, Some(1));
        let reads = async |allowance: u64| {
            let arrangement = Arrangement::resolve(&Allowance::Stated(allowance), request).unwrap();
            let own = CompressedEntry::open(&archive, "2.dat", named(2), EntryCodec::Zstd).unwrap();
            own.hint_floor(arrangement.ledger().run_floor());
            whole(&own, 1 << 20).await
        };
        let refused = reads(400 << 20).await.unwrap_err();
        let Error::LineOutgrowsMemory { offset, least: Some(least), .. } = &refused else {
            panic!("{refused:?}")
        };
        let at = (rows - 1) * plain.len() as u64;
        assert_eq!((offset.entry(), offset.offset()), (Some(&*named(2)), at));
        assert_eq!(reads(*least).await.unwrap().len(), rows as usize * plain.len());
    }
}
