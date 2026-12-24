//! A compressed entry against its plaintext, under each codec: whatever its
//! chunks and its reads; how often its start is decoded again; the checks met
//! at its end and the damage named; and what its reader is charged.

use std::io::Write;

use flate2::write::{GzEncoder, ZlibEncoder};

use super::*;
use crate::test_support::{bare_holdings, lz4_frame, zstd_frame};
use crate::{
    Allowance, Arrangement, ArrangementRequest, BuiltOver, LocalFileSource, ParkedReader,
    WaitPolicy,
};

const CODECS: [EntryCodec; 3] = [EntryCodec::Gzip, EntryCodec::Lz4, EntryCodec::Zstd];

/// `plain` as one stream of `codec`.
fn stream(codec: EntryCodec, plain: &[u8]) -> Vec<u8> {
    match codec {
        EntryCodec::Gzip => {
            let mut encoder = ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(plain).unwrap();
            encoder.finish().unwrap()
        }
        EntryCodec::Lz4 => lz4_frame(plain),
        EntryCodec::Zstd => zstd_frame(plain),
    }
}

/// Entry 7 under `codec` at `start` of `file`.
fn entry(file: &OwnedSource, start: u64, codec: EntryCodec) -> EntrySource {
    EntrySource::new(file, start, named(7), Some(codec))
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
            let entry = entry(&Watched::over(local, blocks).owned(), 1000, codec);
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
            let entry = entry(&local.into(), 0, codec);
            let read = entry.read_at_most(0, 1 << 20).await.unwrap();
            assert!(read == plain, "{codec:?}, {len}: {} read", read.len());
        }
    }
}

/// **A read inside the last answer leaves what follows it as it was**: a
/// short one, then one going on from it, past what the longer one answered.
#[tokio::test]
async fn a_short_read_inside_the_last_moves_nothing_after_it() {
    let plain = plaintext(300_000);
    for codec in CODECS {
        let (_file, local) = source_of(&framed(&stream(codec, &plain), 4096, 0, 7));
        let entry = entry(&local.into(), 0, codec);
        let reads =
            [(0, 100_000), (50, 10), (60, 0), (60, 20), (99_990, 10), (80, 150_000), (400_000, 5)];
        for (from, len) in reads.into_iter().chain([(299_990, 50), (299_995, 1), (300_000, 4)]) {
            let read = entry.read_at_most(from as u64, len).await.unwrap();
            let want = &plain[from.min(plain.len())..(from + len).min(plain.len())];
            assert!(read == want, "{codec:?}: {len} at {from}, {} read", read.len());
        }
    }
}

/// **An entry is decoded from its start once by a reader going on through
/// it**, one reading again what its last read answered included, and again
/// only by one going back past that, or by one whose source gave its decode
/// back: as it parked, or as its reads of the entry were over, each told by
/// the guard parking or registering a reader with the entry's owner, through
/// the entry paired or a wrapper over it.
#[tokio::test]
async fn only_a_read_going_back_decodes_the_start_again() {
    let plain = plaintext(4 << 20);
    for codec in CODECS {
        let stream = stream(codec, &plain);
        let whole = framed(&stream, 4096, 0, 7);
        let (_file, local) = source_of(&whole);
        let file = Watched::over(local, true);
        let entry = Arc::new(entry(&file.owned(), 0, codec));
        let chunk = 128 * 1024;
        let check = async |at: u64| {
            let read = entry.read_at_most(at, chunk).await.unwrap();
            let at = at as usize;
            assert!(read == plain[at..(at + chunk).min(plain.len())], "{codec:?} at {at}");
        };
        for from in (0..plain.len() as u64).step_by(chunk) {
            // Searched for a row's start, then read from it.
            check(from).await;
            check(from + 100).await;
        }
        let read = file.read();
        // The least an unread stretch is asked for passes the file's end.
        assert!(read < whole.len() + 4 * FRAMED_READ, "{codec:?}: {read} of {}", whole.len());

        let again = || file.heard.lock().unwrap().reads.iter().any(|(at, _)| *at == 0);
        check(2 << 20).await;
        assert!(again(), "{codec:?}: back past the last read");
        file.read();
        check((2 << 20) + 5).await;
        assert!(!again(), "{codec:?}");
        drop(ParkedReader::park(&OwnedSource::built(Arc::clone(&entry))));
        check((2 << 20) + 10).await;
        assert!(again(), "{codec:?}: parked");
        file.read();
        drop(
            ReadingRun::new(Parallelism::default())
                .register(&OwnedSource::built(Arc::clone(&entry))),
        );
        check((2 << 20) + 15).await;
        assert!(again(), "{codec:?}: left");
        file.read();
        let wrapped = OwnedSource::built(Arc::clone(&entry)).wrap(|inner| inner);
        drop(ParkedReader::park(&wrapped));
        check((2 << 20) + 20).await;
        assert!(again(), "{codec:?}: parked through a wrapper");
    }
}

/// What reading `bytes`, entry 7's data block, refuses at once, or once read
/// to its end.
async fn refused(bytes: &[u8], codec: EntryCodec, len: usize) -> (bool, ArchiveRefusal) {
    let (_file, local) = source_of(bytes);
    let entry = entry(&local.into(), 0, codec);
    let first = entry.read_at_most(0, len).await;
    let rows = first.is_ok();
    let error = match first {
        Err(error) => error,
        Ok(_) => entry.read_at_most(len as u64, 10).await.unwrap_err(),
    };
    match error {
        Error::ArchiveRefused(why) => (rows, why),
        other => panic!("{codec:?}: {other:?}"),
    }
}

/// **Damage is the entry's, named by its codec**: a stream ending early, one
/// followed by bytes, one that is not the codec's; and a check that does not
/// match is met by the read that reaches the stream's end, the rows before it
/// read.
#[tokio::test]
async fn a_damaged_stream_is_refused_as_the_entry_s() {
    let plain = plaintext(300_000);
    for codec in CODECS {
        let whole = stream(codec, &plain);
        let said =
            async |stream: &[u8]| match refused(&framed(stream, 1000, 0, 7), codec, plain.len())
                .await
            {
                (_, ArchiveRefusal::EntryUndecodable { dump_id: 7, codec, found }) => {
                    (codec, found)
                }
                other => panic!("{codec:?}: {other:?}"),
            };
        for cut in [0, 1, 10, whole.len() / 2, whole.len() - 1] {
            let (_, found) = said(&whole[..cut]).await;
            assert!(found.contains("ends early"), "{codec:?}, {cut}: {found}");
        }
        said(&[&whole[..], b"trailing"].concat()).await;
        said(&plain).await;
        // Cut in the file rather than in its chunks, it is the archive that is.
        let framed = framed(&whole, 1000, 0, 7);
        let (_, why) = refused(&framed[..framed.len() / 2], codec, plain.len()).await;
        assert_eq!(why, ArchiveRefusal::EntryCut(named(7)));
    }

    let mut zlib = stream(EntryCodec::Gzip, &plain);
    *zlib.last_mut().unwrap() ^= 1;
    let (rows, why) = refused(&framed(&zlib, 4096, 0, 7), EntryCodec::Gzip, plain.len()).await;
    let ArchiveRefusal::EntryUndecodable { codec: "gzip", found, .. } = why else { panic!() };
    assert!(rows && found.contains("Adler-32"), "{found}");
}

/// `plain` as a directory's file under `codec`: a gzip one a gzip file of two
/// members, as `gzread` reads one (I116), the others as a custom archive's.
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
        EntryCodec::Lz4 | EntryCodec::Zstd => stream(codec, plain),
    }
}

/// **A directory's compressed file reads as its plaintext, and ending inside
/// its stream is cut short**, as a custom archive's chunks ending is, the rows
/// before the cut read; one that is not the codec's, or that goes on past its
/// stream, is damaged (`docs/design/decisions.md`, "D313").
#[tokio::test]
async fn a_file_s_stream_reads_whole_and_ends_cut_where_the_file_does() {
    let plain = plaintext(300_000);
    for codec in CODECS {
        let whole = file_stream(codec, &plain);
        let read = async |bytes: &[u8]| {
            let (_file, local) = source_of(bytes);
            let entry = EntrySource::in_file(&local.into(), named(7), codec);
            let first = entry.read_at_most(0, 100_000).await?;
            let rest = entry.read_at_most(100_000, 1 << 20).await?;
            let advice = entry.partitions(
                0..10,
                SCAN_CHUNK_DEFAULT_SIZE_BYTES,
                crate::DEFAULT_MEMORY_BUDGET,
            );
            assert!(advice.is_one_readers(), "{codec:?}");
            Ok::<_, Error>([first, rest].concat())
        };
        assert!(read(&whole).await.unwrap() == plain, "{codec:?}");
        assert_eq!(read(&whole).await.unwrap().len(), plain.len());
        for cut in [0, 1, 10, whole.len() / 2, whole.len() - 1] {
            match read(&whole[..cut]).await {
                Err(Error::ArchiveRefused(why)) => {
                    assert_eq!(why, ArchiveRefusal::EntryCut(named(7)), "{codec:?}, {cut}");
                }
                other => panic!("{codec:?}, {cut}: {other:?}"),
            }
        }
        for damaged in [&[&whole[..], b"trailing bytes"].concat()[..], &plain[..]] {
            match read(damaged).await {
                Err(Error::ArchiveRefused(ArchiveRefusal::EntryUndecodable {
                    dump_id, ..
                })) => {
                    assert_eq!(dump_id, 7, "{codec:?}");
                }
                other => panic!("{codec:?}: {other:?}"),
            }
        }
    }
}

/// **A reader decoding a directory's compressed file reads on while
/// another's file is cut under a granted wait**: its plaintext slot is its
/// owner's plaintext pool's and its input the stored bytes' pool's, so with
/// one slot in each it waits on neither holding its own
/// (`docs/design/decisions.md`, "D5", "D327").
#[test]
fn a_decode_reads_on_while_another_s_file_is_cut_under_a_granted_wait() {
    let plain = plaintext(300_000);
    let dir = tempfile::tempdir().unwrap();
    let (compressed, cut) = (dir.path().join("7.dat.gz"), dir.path().join("8.dat"));
    std::fs::write(&compressed, file_stream(EntryCodec::Gzip, &plain)).unwrap();
    std::fs::write(&cut, &plain).unwrap();
    let holdings = bare_holdings();
    let cut = Arc::new(LocalFileSource::open_in(&cut, &holdings).unwrap());
    let file = LocalFileSource::open_in(&compressed, &holdings).unwrap();
    let entry = EntrySource::in_file(&file.into(), named(7), EntryCodec::Gzip);

    // One slot a pool: a run of one reader whose budget holds one chunk, and
    // the split's grant to the file it cuts.
    let chunk = 64 << 10;
    holdings.set_read_size(chunk);
    let cutting = OwnedSource::built(Arc::clone(&cut));
    let _run = ReadingRun::new(Parallelism::workers(1, chunk as u64)).register(&cutting);
    holdings.set_policy(WaitPolicy::MayWait);
    assert_eq!(cut.pool.slots(), 1);

    let read = entry.blocking_read().expect("a local file reads synchronously");
    let (answer, answered) = std::sync::mpsc::channel();
    std::thread::spawn(move || answer.send(read.read_at_most(0, chunk).map(|read| read.len())));
    let wait = std::time::Duration::from_secs(30);
    let read = answered.recv_timeout(wait).expect("a decode never waits holding its own slot");
    assert_eq!(read.unwrap(), chunk);
}

/// `plain` as a zstd frame declaring a window of `1 << log` bytes.
fn windowed(plain: &[u8], log: u32) -> Vec<u8> {
    let mut encoder = zstd::stream::Encoder::new(Vec::new(), 1).unwrap();
    encoder.window_log(log).unwrap();
    encoder.write_all(plain).unwrap();
    encoder.finish().unwrap()
}

/// **An archive's file charges a reader its entries' decode**: zstd's by the
/// window its first entry's frame declares, the other codecs' whatever it
/// holds; one reader recommended, a whole decode and a chunk kept beside the
/// one it reads, which the entry's own advice repeats.
#[tokio::test]
async fn a_reader_is_charged_the_decode_its_archive_asks() {
    let plain = plaintext(100_000);
    let narrow = framed(&windowed(&plain, 20), 4096, 0, 7);
    let wide = framed(&windowed(&plain, 25), 4096, 0, 7);
    let asked = async |codec, bytes: &[u8]| {
        let (_file, local) = source_of(bytes);
        let stream = EntrySource::new(&local.into(), 0, named(7), None);
        EntrySource::decode_bytes(codec, Some(&stream)).await
    };
    let [gzip, lz4, zstd] = CODECS;
    assert!(asked(gzip, &narrow).await < 1 << 20);
    assert!(asked(lz4, &narrow).await < 32 << 20);
    let (narrow, wide) = (asked(zstd, &narrow).await, asked(zstd, &wide).await);
    assert!(narrow > 3 << 20 && wide - narrow == 3 * (31 << 20), "{narrow}, {wide}");
    // Damaged, or held nowhere yet, it asks the least.
    assert!(asked(zstd, b"#").await < narrow);

    let (_file, local) = source_of(b"#");
    let file = OwnedSource::from(local);
    assert_eq!(file.default_worker_memory(SCAN_CHUNK_DEFAULT_SIZE_BYTES).unwrap().decoder(), 0);
    file.dump().set_entry_decode(wide);
    let chunk = SCAN_CHUNK_DEFAULT_SIZE_BYTES as u64;
    let memory = file.default_worker_memory(SCAN_CHUNK_DEFAULT_SIZE_BYTES).unwrap();
    assert_eq!((memory.bytes_per_worker(), memory.decoder()), (2 * chunk + wide, wide));
    assert_eq!(file.default_workers(), super::super::super::Recommendation::Workers(1));
    let entry = entry(&file, 0, zstd);
    assert_eq!(entry.default_worker_memory(SCAN_CHUNK_DEFAULT_SIZE_BYTES), Some(memory));
    let advice = entry.partitions(0..10, 1 << 10, crate::DEFAULT_MEMORY_BUDGET);
    assert!(advice.max_partitions() == Some(1) && advice.is_one_readers());
    assert_eq!(advice.partition_bytes(), (2 << 10) + wide);
}

/// **An entry declaring a wider window than the archive's first is refused
/// where its run's floor cannot hold the difference**, by name and before it
/// decodes a byte, in the least allowance that reads it.
#[tokio::test]
async fn a_wider_entry_past_the_runs_floor_is_refused_by_name() {
    let plain = plaintext(100_000);
    let (_file, local) = source_of(&framed(&windowed(&plain, 27), 4096, 0, 7));
    let file = OwnedSource::from(local);
    let stream = EntrySource::new(&file, 0, named(7), None);
    let wide = EntrySource::decode_bytes(EntryCodec::Zstd, Some(&stream)).await;
    file.dump().set_entry_decode(wide - 3 * (127 << 20));
    let request = ArrangementRequest::of(&*file, SCAN_CHUNK_DEFAULT_SIZE_BYTES, Some(1));
    let reads = async |allowance: u64| {
        let arrangement = Arrangement::resolve(&Allowance::Stated(allowance), request).unwrap();
        let entry = entry(&file, 0, EntryCodec::Zstd);
        entry.hint_floor(arrangement.ledger().run_floor());
        entry.read_at_most(0, plain.len()).await
    };
    let refused = reads(400 << 20).await.unwrap_err();
    let said = refused.to_string();
    let Error::LineOutgrowsMemory { offset, needs, least: Some(least), .. } = refused else {
        panic!("{refused:?}")
    };
    assert_eq!((offset.offset(), needs), (0, wide));
    assert!(said.contains("to decode entry 7 (TABLE DATA public.t): one decode"), "{said}");
    assert!(reads(least).await.unwrap() == plain[..]);
    assert!(matches!(reads(least - (1 << 20)).await, Err(Error::LineOutgrowsMemory { .. })));
}

/// The source an archive's file is opened as.
#[test]
fn a_local_file_takes_the_hint_of_its_archive() {
    let (file, _) = source_of(b"#");
    let file = LocalFileSource::open(file.path()).unwrap();
    file.dump().set_entry_decode(5);
    assert_eq!(file.default_worker_memory(SCAN_CHUNK_DEFAULT_SIZE_BYTES).unwrap().decoder(), 5);
}
