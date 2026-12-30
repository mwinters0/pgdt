//! What a dump answers whichever source of it is asked, and its table of
//! indexes by stream.

use crate::parallelism::TasksAhead;
use crate::test_support::*;
use crate::*;

use super::*;

/// An entry's name, its rows', at `place` in the table of contents.
fn named(place: u32) -> Arc<EntryName> {
    let (kind, table) = ("TABLE DATA".into(), Some("public.t".into()));
    Arc::new(EntryName { place, dump_id: 90 - place, kind, table })
}

/// **What a dump is, is asked of it through any source of it**
/// (`docs/design/decisions.md`, "D330"): an entry, a member, a wrapper and an
/// unseated pair answer the one dump's identity and hear one entry decode,
/// which the file's own advice is charged by.
#[tokio::test]
async fn a_dump_is_the_same_whichever_source_of_it_is_asked() {
    let (held, file) = source_of(b"0123456789");
    let (path, file) = (held.path(), OwnedSource::from(file));
    let sources = [
        file.wrap(|inner| inner),
        file.unseated(),
        EntrySource::new(&file, 0, named(1), &Arc::default()).into(),
        MemberSource::new(&file, 0, named(1)).into(),
    ];
    let modified = std::fs::metadata(path).unwrap().modified().unwrap();
    for (decoder, source) in (1..).zip(&sources) {
        let dump = source.dump();
        assert_eq!(dump.identity().stored_size().await.unwrap(), 10);
        assert_eq!(dump.identity().modified().await.unwrap(), Some(modified));
        assert!(!dump.is_fetched() && !dump.is_compressed() && dump.directory().is_none());
        dump.set_entry_charge(EntryCharge::passing(decoder, decoder));
        assert_eq!(
            file.default_worker_memory(1 << 10, crate::RowWork::Replayed).unwrap().decoder(),
            decoder
        );
    }

    // The identity is live: a file grown is seen through each.
    std::fs::write(path, b"0123456789a").unwrap();
    for source in &sources {
        assert_eq!(source.dump().identity().stored_size().await.unwrap(), 11);
    }
}

/// **A pair identified otherwise changes no other pair's dump**, and shares
/// everything else known of it.
#[tokio::test]
async fn a_pair_identified_otherwise_is_the_same_dump_otherwise() {
    let (_held, file) = source_of(b"0123456789");
    let file = OwnedSource::from(file);
    let other = file.identified(Arc::new(BareSource));
    assert_eq!(other.dump().identity().stored_size().await.unwrap(), 0);
    assert_eq!(file.dump().identity().stored_size().await.unwrap(), 10);
    assert!(Arc::ptr_eq(&other.holdings().owned, &file.holdings().owned), "one owner");
    other.dump().set_entry_charge(EntryCharge::passing(7, 7));
    assert_eq!(file.default_worker_memory(1 << 10, crate::RowWork::Replayed).unwrap().decoder(), 7);
}

/// **Each stream's index is a row of the dump's table**, the file's own first
/// and the entries' in the archive's order, answered as it stands when it is
/// asked and replaced by the next filed for it.
#[test]
fn a_dump_s_streams_are_indexed_in_the_archive_s_order() {
    let (file, index) = gzip_indexed(&gzip_test_payload(), 64 << 10);
    let source = CompressedFileSource::with_index(file.path(), CompressionIndex::Gzip(index));
    let source = source.unwrap();
    let dump = source.dump();
    let whole = dump.compression_index().unwrap();
    assert!(dump.is_compressed() && dump.in_first_pass().is_none());

    let stored = std::fs::metadata(file.path()).unwrap().len();
    for place in [9, 2, 4, 2] {
        dump.file_index(Some(named(place)), codec_over(whole.clone(), stored).unwrap());
    }
    let last = codec_over(whole.clone(), stored).unwrap();
    dump.file_index(Some(named(4)), Arc::clone(&last));
    let streams: Vec<_> = dump.compression_indexes().into_iter().map(|(name, _)| name).collect();
    assert_eq!(streams, [None, Some(named(2)), Some(named(4)), Some(named(9))]);
    assert!(Arc::ptr_eq(&dump.entry_index(&named(4)).unwrap(), &last), "the next filed for it");
    assert!(dump.entry_index(&named(3)).is_none());
}

/// **A cache's indexes of entries are the dump's all together or not at all**
/// (`docs/design/decisions.md`, "D333"): one describing no stream of the
/// length its file holds leaves the table as it was; and loaded, the widest
/// is what a reader of any entry is charged beside its first read of one.
#[test]
fn a_dump_takes_every_entry_s_index_or_none() {
    let (file, index) = gzip_indexed(&gzip_test_payload(), 64 << 10);
    let stored = std::fs::metadata(file.path()).unwrap().len();
    let index = CompressionIndex::Gzip(index);
    let (_held, plain) = source_of(b"0123456789");
    let dump = plain.dump();
    let row = |place, stored| (named(place), EntryStored::File(stored), index.clone());
    assert!(!dump.load_entry_indexes([row(1, stored), row(2, stored - 9)]));
    let chunked =
        |places: &[ChunkPlace]| (named(3), EntryStored::Chunks(places.into()), index.clone());
    let end = |offset| ChunkPlace { offset, at: offset + 9 };
    for places in [&[][..], &[end(stored), end(stored - 9)]] {
        assert!(!dump.load_entry_indexes([row(1, stored), chunked(places)]), "{places:?}");
    }
    assert!(dump.compression_indexes().is_empty(), "none of them");
    assert_eq!(dump.entry_places(&named(3)), None);

    let chunk = 1 << 10;
    dump.set_entry_charge(EntryCharge::passing(1 << 10, 1 << 10));
    let first = dump.entry_memory(chunk, crate::RowWork::Replayed).unwrap();
    assert!(dump.load_entry_indexes([row(1, stored), row(2, stored)]));
    assert_eq!(dump.compression_indexes().len(), 2);
    let places = [end(9), end(stored)];
    assert!(dump.load_entry_indexes([chunked(&places)]));
    assert_eq!(dump.entry_places(&named(3)).as_deref(), Some(&places[..]));
    let then = dump.entry_memory(chunk, crate::RowWork::Replayed).unwrap();
    assert!(then.bytes_per_worker() > first.bytes_per_worker(), "{then:?} over {first:?}");
    assert!(then.decoder() > first.decoder());
}

/// **A park gives back a first pass where it is a replay's**, each of whose readers
/// is billed one of its own (`docs/design/decisions.md`, "D333"), and what a
/// mapping pass's reader holds alone, its tasks going on, whatever else the
/// archive holds.
#[test]
fn a_park_gives_back_the_pass_it_is_credited() {
    use crate::RowWork::{Passed, Recorded, Replayed};
    let (read, parcel) = (1, 10);
    let tasks = TasksAhead { taking: 3, each: 30, most: 5 };
    let (tasking, passing) = (EntryCharge::passing(20, 5), EntryCharge::passing(30, 5));
    let tasking = tasking.running(tasks);
    let mixed = tasking.most(passing);
    let lends = |charge: EntryCharge| {
        [Replayed, Passed, Recorded].map(|work| charge.memory(read, parcel, work).lends_pass())
    };
    for charge in [tasking, mixed, passing] {
        assert_eq!(lends(charge), [true, false, false]);
    }
    assert_eq!(lends(EntryCharge::default().framed(3)), [false; 3], "nothing decoded");

    for (charge, once) in [(tasking, 20), (mixed, 30)] {
        let [replayed, passed, recorded] =
            [Replayed, Passed, Recorded].map(|work| charge.memory(read, parcel, work));
        for (jobs, run) in [(2, [1, 0]), (3, [2, 1]), (6, [5, 4]), (24, [5, 5])] {
            let held = |tasks: u64| if tasks > 0 { 3 + 30 * tasks } else { 0 };
            let beside = jobs as u64 - 1;
            assert_eq!(replayed.at(jobs), 31 * jobs as u64, "a task or a pass a worker");
            assert_eq!(passed.at(jobs), once + 1 + beside + held(run[0]), "at {jobs}");
            let ahead = once + 31 + 11 * beside + held(run[1]);
            // The line a piece out past the width carries, where two read ahead.
            assert_eq!(recorded.at(jobs), ahead + u64::from(jobs > 2), "at {jobs}");
            let credit = recorded.at(jobs) - recorded.past_parks(jobs, 1);
            assert_eq!(credit, if jobs > 2 { parcel + 1 } else { 0 }, "at {jobs}");
        }
    }
}

/// **An archive with a compressed entry is recommended what the widest of its
/// compressed streams allows** (`docs/design/decisions.md`, "D336"). A run passing
/// its rows by: one worker where none is indexed and no pass runs tasks, however
/// long a zstd or lz4 file; the reaches of its longest gzip file until that is
/// indexed, told again or not; and an indexed one's pallets where they allow more.
/// One gathering or checking them: a ceiling while any not indexed is stored in more
/// than a parcel, whatever its codec, at the most of what the longest can feed and
/// of those counts, and else those counts. With nothing compressed it keeps a plain
/// file's ceiling.
#[test]
fn an_archive_is_recommended_what_its_widest_stream_allows() {
    use crate::RowWork::{Passed, Recorded, Replayed};
    let given = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let physical = cores::physical_cores().map_or(given, |physical| given.min(physical));
    let (_held, file) = source_of(b"0123456789");
    let dump = file.dump();
    let recommended = |jobs, recorded| {
        for work in [Passed, Replayed] {
            assert_eq!(file.default_workers(work), Recommendation::Workers(jobs));
        }
        assert_eq!(file.default_workers(Recorded), recorded);
    };
    let shared = Recommendation::Ceiling(given);
    assert_eq!(file.default_workers(Passed), shared);
    dump.set_entry_charge(EntryCharge::passing(1, 1));
    recommended(1, Recommendation::Workers(1));

    let told = |codec: EntryCodec, place, stored| {
        let read = FirstRead { stored, reaches: codec.pass_reaches(stored) };
        dump.expect_first_reads([(named(place), read)]);
    };
    let widest = |pallets, stored, reaches| {
        assert_eq!(dump.known.streams.widest(), (pallets, FirstRead { stored, reaches }));
    };
    let short = cores::PARCEL_STORED;
    told(EntryCodec::Zstd, 1, short);
    told(EntryCodec::Lz4, 2, 1);
    told(EntryCodec::Gzip, 3, 1);
    told(EntryCodec::Gzip, 4, 10);
    widest(0, short, 1);
    recommended(1, Recommendation::Workers(1));
    for place in [1, 2] {
        told(EntryCodec::Zstd, place, 1 << 40);
        widest(0, 1 << 40, 1);
        recommended(1, shared);
        told(EntryCodec::Lz4, place, short + 1);
        recommended(1, Recommendation::Ceiling(given.min(3)));
        told(EntryCodec::Lz4, place, 1);
    }
    let long = || {
        told(EntryCodec::Gzip, 3, 9 << 20);
        told(EntryCodec::Gzip, 4, 1 << 40);
    };
    long();
    let reaches = EntryCodec::Gzip.pass_reaches(1 << 40);
    assert!(reaches > physical as u64);
    widest(0, 1 << 40, reaches);
    recommended(physical, shared);

    let (indexed, index) = gzip_indexed(&gzip_test_payload(), 64 << 10);
    let stored = std::fs::metadata(indexed.path()).unwrap().len();
    let codec = codec_over(CompressionIndex::Gzip(index), stored).unwrap();
    let pallets = codec.pallet_count();
    dump.file_index(Some(named(4)), Arc::clone(&codec));
    long();
    let left = EntryCodec::Gzip.pass_reaches(9 << 20);
    assert!((2..pallets as u64).contains(&left), "{left} reaches, {pallets} pallets");
    widest(pallets, 9 << 20, left);
    let most = given.min(pallets.max(10));
    recommended(given.min(pallets), Recommendation::Ceiling(most));
    // The longest left feeds fewer than the one indexed has pallets.
    told(EntryCodec::Gzip, 3, short + 1);
    widest(pallets, short + 1, 1);
    assert!(pallets > 3, "{pallets} pallets");
    recommended(given.min(pallets), Recommendation::Ceiling(given.min(pallets)));
    dump.file_index(Some(named(3)), codec);
    widest(pallets, 1, 1);
    recommended(given.min(pallets), Recommendation::Workers(given.min(pallets)));
}

/// **A first pass's index is the dump's until the indexed source's takes its
/// place**, under the lock the pass answers under: the codec named as in its
/// first pass until a read meets the end, and complete from then on.
#[tokio::test]
async fn a_first_pass_s_index_gives_way_to_the_indexed_source_s() {
    let payload = lz4_test_payload();
    let (file, _) = lz4_indexed(&payload, 64 << 10);
    let origin = Origin::local(file.path());
    let opened = open(&origin, KnownCompression::Unknown, &WindowStore::default()).await;
    let Recognized::Source(source) = opened.unwrap() else { panic!("nothing was known") };
    let dump = source.dump();
    assert_eq!(dump.in_first_pass(), Some("lz4"));
    source.read_at_most(0, 1000).await.unwrap();
    assert!(!dump.compression_index().unwrap().is_complete());
    let read = source.read_at_most(0, payload.len() + 1).await.unwrap();
    assert!(read[..] == payload[..]);
    assert_eq!(dump.in_first_pass(), None);
    assert!(dump.compression_index().unwrap().is_complete());
    assert_eq!(dump.compression_indexes().len(), 1, "one row, replaced");
}
