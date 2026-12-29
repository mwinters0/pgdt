//! **A parse of a compressed dump no cache indexes says where it gathers rows, and
//! maps the same whatever its count**: its first pass decodes ahead of the scan
//! where it has a thread to spare, and in its scan's reads where it has not or a
//! block is only mapped (`docs/design/decisions.md`, "D295"). **What it gathers
//! several readers share** where the pass is one decode, each taking a parcel as
//! the pass files it, and fail as one reader does: of a dump, and of an archive's
//! entry.

use std::num::NonZeroU64;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use pgdt_dump::ReadOptions;
use pgdt_dump::cache::{CacheMode, Held, Opened};
use pgdt_fixtures::{EntryMethod, WIDE_TABLE, WideStored, wide_archive};
use pgdt_io::internal::{Told, zstd_first_pass_spaced};
use pgdt_io::{Allowance, Arrangement, ArrangementRequest, Origin, RowWork, WaitPolicy};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_mapping::{MapRun, map_file};
use pgdt_model::{EntryData, PostgresInvalidValues};
use tokio_util::sync::CancellationToken;

/// A `COPY` block and an `INSERT` run by turns, two of each, their text wide
/// enough that any codec's index of it holds several parcels.
fn dump() -> String {
    let mut file = String::from("SET standard_conforming_strings = on;\n\n");
    for table in ["t", "u"] {
        file.push_str(&format!(
            "CREATE TABLE public.{table} (\n    a integer,\n    b text\n);\n\n"
        ));
    }
    for part in 0..2 {
        file.push_str("COPY public.t (a, b) FROM stdin;\n");
        for row in 0..300_000_u64 {
            file.push_str(&format!("{row}\tvalue {}\n", (row * 7919 + part) % 10_007));
        }
        file.push_str("\\.\n\n");
        for row in 0..100_000 {
            file.push_str(&format!("INSERT INTO public.u VALUES ({row}, 'value {}');\n", row % 97));
        }
        file.push_str("\n\n");
    }
    file
}

/// What a parse was heard to do: the blocks and runs that said their rows were
/// being gathered, and those several readers took pieces of.
#[derive(Debug, Default)]
struct Heard {
    gathered: AtomicUsize,
    shared: AtomicUsize,
}

/// The file at `path` mapped at `jobs` as `request` asks, and what was heard of
/// it.
async fn parsed(
    path: &Path,
    mode: &CacheMode,
    jobs: usize,
    request: &StatisticsRequest,
) -> (pgdt_core::Result<MapRun>, usize, usize) {
    let opened = mode.open(&Origin::local(path)).await.unwrap();
    read_as(opened, ReadOptions::default(), jobs, request).await
}

/// [`parsed`] of what is `opened` already, each read as `read` says.
async fn read_as(
    opened: Opened,
    read: ReadOptions,
    jobs: usize,
    request: &StatisticsRequest,
) -> (pgdt_core::Result<MapRun>, usize, usize) {
    let heard = Arc::new(Heard::default());
    let ear = Arc::clone(&heard);
    opened.source.holdings().tap(move |told| match told {
        Told::Scanning => _ = ear.gathered.fetch_add(1, Ordering::Relaxed),
        Told::Policy(WaitPolicy::MayWait) => _ = ear.shared.fetch_add(1, Ordering::Relaxed),
        _ => {}
    });
    // The count's own bill, as a command under an allowance states it.
    let (chunk, work) = (read.chunk_size_bytes, RowWork::Recorded);
    let resolved = ArrangementRequest::of(&*opened.source, chunk, work, Some(jobs));
    let arranged = Arrangement::resolve(&Allowance::Stated(4480 << 20), resolved).unwrap();
    let (invalid, cancel) = (PostgresInvalidValues::Default, CancellationToken::new());
    let run = map_file(opened, read, &arranged, invalid, request, &cancel).await;
    (run, heard.gathered.load(Ordering::Relaxed), heard.shared.load(Ordering::Relaxed))
}

/// `text` compressed as `suffix` says, in a file of its own.
fn written(text: &[u8], suffix: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("dump.sql{suffix}"));
    std::fs::write(&path, pgdt_fixtures::compressed_as(text, suffix)).unwrap();
    (dir, path)
}

/// **A first parse's map and statistics are one worker's at any count**, and each
/// block and run gathered says so, where one only mapped says nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_first_parse_maps_the_same_whatever_its_count() {
    let text = dump();
    for suffix in [".gz", ".zst", ".lz4"] {
        let (_dir, path) = written(text.as_bytes(), suffix);
        for (request, all) in [(StatisticsRequest::DATA, 4), (StatisticsRequest::METADATA, 0)] {
            let (serial, _, split) = parsed(&path, &CacheMode::DISABLED, 1, &request).await;
            let serial = serial.unwrap();
            assert_eq!((serial.index.scanned_through, split), (text.len() as u64, 0), "{suffix}");
            for jobs in [2, 3, 16] {
                let what = format!("{suffix} at {jobs}, {request:?}");
                let (run, gathered, _) = parsed(&path, &CacheMode::DISABLED, jobs, &request).await;
                assert_eq!(gathered, all, "{what}");
                assert!(run.unwrap().index == serial.index, "{what}");
            }
        }
    }
}

/// A `COPY` block, or an `INSERT` run, of `rows` rows, with `after` behind it.
fn one(block: bool, rows: usize, after: &str) -> String {
    let mut file = String::from("SET standard_conforming_strings = on;\n\n");
    file.push_str("CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n");
    file.push_str(if block { "COPY public.t (a, b) FROM stdin;\n" } else { "" });
    for row in 0..rows {
        let value = row * 7919 % 10_007;
        file.push_str(&match block {
            true => format!("{row}\tvalue {value}\n"),
            false => format!("INSERT INTO public.t VALUES ({row}, 'value {value}');\n"),
        });
    }
    file + after
}

/// **A block or a run is shared so whatever follows it**: the file ending where
/// it does or a byte past, text of a chunk or of many parcels, and it holding a
/// few rows or a few parcels. **Of a file one decode reads forward several readers
/// share it** wherever a worker is left beside that decode for a second of them.
#[tokio::test(flavor = "multi_thread")]
async fn a_first_parse_ends_a_block_wherever_the_file_does() {
    let request = StatisticsRequest::DATA;
    let long = format!("\n{}", "-- a comment\n".repeat(700_000));
    for (block, ends) in [(true, "\\.\n"), (false, "")] {
        for rows in [3, 2_000, 700_000] {
            for after in ["", "\n", "\n-- done\n", &long] {
                let text = one(block, rows, &format!("{ends}{after}"));
                let what = format!("block: {block}, {rows} rows, {} after", after.len());
                let (_dir, path) = written(text.as_bytes(), ".zst");
                let (serial, ..) = parsed(&path, &CacheMode::DISABLED, 1, &request).await;
                let serial = serial.unwrap().index;
                for jobs in [2, 3, 8] {
                    let (run, _, shared) =
                        parsed(&path, &CacheMode::DISABLED, jobs, &request).await;
                    let run = run.unwrap().index;
                    assert_eq!(run.scanned_through, text.len() as u64, "{what}");
                    assert!(run == serial, "{what} at {jobs}");
                    if rows == 700_000 {
                        assert_eq!(shared, usize::from(jobs > 2), "{what} at {jobs}");
                    }
                }
            }
        }
    }
}

/// **Every fixture is mapped and gathered by several readers as by one**, its
/// blocks and its `--inserts` runs, in pieces a kibibyte or two long.
#[test]
fn every_fixture_s_first_parse_is_one_reader_s_at_any_count() {
    let shared = pgdt_fixtures::per_fixture(pgdt_fixtures::all_fixtures(), |fixture| async move {
        let request = pgdt_fixtures::sweep_request(&fixture);
        let (_dir, path) = written(&std::fs::read(&fixture).unwrap(), ".zst");
        let read = async |jobs, chunk| {
            let source = zstd_first_pass_spaced(&path, NonZeroU64::new(1 << 10).unwrap());
            let opened = CacheMode::DISABLED.open_source(source).await.unwrap();
            let read = ReadOptions::default().with_chunk_size(chunk);
            let (run, _, shared) = read_as(opened, read, jobs, &request).await;
            (run.unwrap().index, shared)
        };
        let (serial, _) = read(1, 1 << 10).await;
        let mut taken = 0;
        for (jobs, chunk) in [(3, 1 << 10), (8, 1 << 10), (8, 100)] {
            let (index, shared) = read(jobs, chunk).await;
            let at = format!("{} at {jobs}, {chunk} a read", fixture.display());
            assert!(index.scanned_through == serial.scanned_through, "{at}");
            for (read, one) in index.spans.iter().zip(&serial.spans) {
                assert_eq!(read, one, "{at}");
            }
            assert!(index == serial, "{at}");
            taken += shared;
        }
        taken
    });
    assert!(shared.iter().sum::<usize>() > 1000, "{} shared", shared.iter().sum::<usize>());
}

/// **A tar archive compressed whole is shared so too**, each of its members' blocks
/// the stretch of the stream it lies in, where that is longer than a reader is
/// billed.
#[tokio::test(flavor = "multi_thread")]
async fn a_compressed_tar_s_members_are_shared() {
    let tar = std::fs::read(pgdt_fixtures::tar_fixture(16, "types", "tar")).unwrap();
    let mut members = pgdt_fixtures::tar_members(&tar);
    let table = members.iter_mut().filter(|(name, _)| name.ends_with(".dat") && name != "toc.dat");
    let (_, rows) = table.max_by_key(|(_, bytes)| bytes.len()).unwrap();
    let held = rows.len() - "\\.\n\n\n".len();
    let ends = rows.split_off(held);
    *rows = rows.repeat((72 << 20) / held);
    rows.extend_from_slice(&ends);
    let tar = pgdt_fixtures::tar_of(&members, true);
    let request = StatisticsRequest::METADATA;
    for suffix in [".zst", ".lz4"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("a.tar{suffix}"));
        std::fs::write(&path, pgdt_fixtures::compressed_as(&tar, suffix)).unwrap();
        let checked = StatisticsRequest::DATA;
        for request in [&request, &checked] {
            let (serial, ..) = parsed(&path, &CacheMode::DISABLED, 1, request).await;
            let (serial, mut most) = (serial.unwrap().index, 0);
            for jobs in [3, 8] {
                let (run, _, shared) = parsed(&path, &CacheMode::DISABLED, jobs, request).await;
                assert!(run.unwrap().index == serial, "{suffix} at {jobs}");
                most = most.max(shared);
            }
            assert_eq!(most > 0, std::ptr::eq(request, &checked), "{suffix}: {most} shared");
        }
    }
}

/// Each way an archive's entry is stored that one decode reads forward.
const ENTRIES: [WideStored; 5] = [
    WideStored::Custom(EntryMethod::Gzip),
    WideStored::Custom(EntryMethod::Lz4),
    WideStored::Custom(EntryMethod::Zstd),
    WideStored::Directory(".lz4"),
    WideStored::Directory(".zst"),
];

/// **An archive's entry one decode reads forward is shared so too**, and mapped as
/// one worker maps it: by three jobs up, where its rows are gathered. A
/// directory's gzip file, whose pass is tasks, stays one reader's.
#[tokio::test(flavor = "multi_thread")]
async fn an_archive_s_entry_is_shared() {
    let gzip = [WideStored::Directory(".gz")];
    for stored in ENTRIES.into_iter().chain(gzip) {
        let dir = tempfile::tempdir().unwrap();
        let path = wide_archive(dir.path(), stored, 700_000, |stream| stream).await;
        for request in [StatisticsRequest::DATA, StatisticsRequest::METADATA] {
            let (serial, _, split) = parsed(&path, &CacheMode::DISABLED, 1, &request).await;
            let serial = serial.unwrap().index;
            assert_eq!(split, 0, "{stored:?}");
            for jobs in [2, 3, 16] {
                let what = format!("{stored:?} at {jobs}, {request:?}");
                let (run, _, shared) = parsed(&path, &CacheMode::DISABLED, jobs, &request).await;
                assert!(run.unwrap().index == serial, "{what}");
                let shares = jobs > 2 && request == StatisticsRequest::DATA && stored != gzip[0];
                assert_eq!(shared > 0, shares, "{what}: {shared} shared");
            }
        }
    }
}

/// **What stops an archive's entry stops it alike at any count**, at any place in
/// it: a custom one's fails the parse in one reader's words, and a directory's
/// file cut short leaves its own table unread and maps every other.
#[tokio::test(flavor = "multi_thread")]
async fn an_archive_s_entry_fails_alike_whatever_the_count() {
    let request = StatisticsRequest::DATA;
    for stored in ENTRIES {
        for part in [2, 5, 9] {
            for damaged in [false, true] {
                let what = format!("{stored:?}, {part} tenths, damaged: {damaged}");
                let dir = tempfile::tempdir().unwrap();
                let path = wide_archive(dir.path(), stored, 700_000, |mut stream| {
                    let at = stream.len() * part / 10;
                    match damaged {
                        true => stream[at..at + 4000].fill(0xFF),
                        false => stream.truncate(at),
                    }
                    stream
                });
                let path = path.await;
                let condemns = matches!(stored, WideStored::Directory(_)) && !damaged;
                let said = async |jobs| {
                    let mode = CacheMode::enabled(dir.path().join(format!("{jobs}.pgdt")));
                    let (run, ..) = parsed(&path, &mode, jobs, &request).await;
                    let error = run.expect_err(&what).to_string();
                    let kept = match mode.open(&Origin::local(&path)).await.unwrap().cache {
                        Held::Loaded(kept) if condemns => Some(kept.index),
                        _ => None,
                    };
                    (error, kept)
                };
                let serial = said(1).await;
                if condemns {
                    let index = serial.1.as_ref().expect("it is kept");
                    let entries = &index.archive.as_ref().unwrap().entries;
                    let mut cut = entries.iter().filter(|entry| entry.data == EntryData::Cut);
                    let named = cut.next().and_then(|entry| entry.name.table.as_deref());
                    assert_eq!((named, cut.count()), (Some(WIDE_TABLE), 0), "{what}");
                    assert!(serial.0.contains(WIDE_TABLE), "{what}: {}", serial.0);
                }
                for jobs in [2, 3, 16] {
                    assert!(said(jobs).await == serial, "{what} at {jobs}");
                }
            }
        }
    }
}

/// **What stops a first parse stops it alike whoever meets it**: a block whose
/// terminator the file lacks, and a stream cut short or damaged in a block or a
/// run. The text past a block is read by pieces the fold drops, and an error met
/// there is met again by what reads that text.
#[tokio::test(flavor = "multi_thread")]
async fn a_first_parse_fails_alike_whatever_its_count() {
    let request = StatisticsRequest::DATA;
    let fails = async |path: &Path, what: &str| {
        let (serial, ..) = parsed(path, &CacheMode::DISABLED, 1, &request).await;
        let serial = serial.expect_err("one reader fails").to_string();
        for jobs in [3, 16] {
            let (run, ..) = parsed(path, &CacheMode::DISABLED, jobs, &request).await;
            let error = run.expect_err("several fail").to_string();
            assert_eq!(error, serial, "{what} at {jobs}");
        }
    };
    for suffix in [".zst", ".lz4"] {
        let (_dir, path) = written(one(true, 700_000, "").as_bytes(), suffix);
        fails(&path, &format!("{suffix}, no terminator")).await;

        let after = |rows| format!("{}{}", "\n".repeat(3), one(true, rows, "\\.\n"));
        for (what, text) in [
            ("a block", one(true, 1_000_000, "\\.\n")),
            ("a run", one(false, 400_000, "\n\n")),
            ("past a block", one(true, 300_000, &format!("\\.\n{}", after(600_000)))),
        ] {
            let (_dir, path) = written(text.as_bytes(), suffix);
            let whole = std::fs::read(&path).unwrap();
            for part in [2, 5, 9] {
                let at = whole.len() * part / 10;
                std::fs::write(&path, &whole[..at]).unwrap();
                fails(&path, &format!("{suffix}, {what} cut at {part} tenths")).await;
                let mut damaged = whole.clone();
                damaged[at..at + 4000].fill(0xFF);
                std::fs::write(&path, &damaged).unwrap();
                fails(&path, &format!("{suffix}, {what} damaged at {part} tenths")).await;
            }
        }
    }
}

/// **A back-fill's own reader says so too**: each block and run a cache holds
/// mapped alone, read again by one reader to gather its statistics.
#[tokio::test(flavor = "multi_thread")]
async fn a_back_fill_says_where_it_gathers() {
    let (dir, path) = written(dump().as_bytes(), ".zst");
    let mode = CacheMode::enabled(dir.path().join("dump.pgdt"));
    let (_, mapped, _) = parsed(&path, &mode, 1, &StatisticsRequest::METADATA).await;
    let (_, gathered, _) = parsed(&path, &mode, 1, &StatisticsRequest::DATA).await;
    assert_eq!((mapped, gathered), (0, 4));
}
