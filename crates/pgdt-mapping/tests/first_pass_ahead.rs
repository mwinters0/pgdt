//! **A parse of a compressed dump no cache indexes says where it gathers rows, and
//! maps the same whatever its count**: its first pass decodes ahead of the scan
//! where it has a thread to spare, and in its scan's reads where it has not or a
//! block is only mapped (`docs/design/decisions.md`, "D295"). **What it gathers
//! several readers share**, each taking a parcel as the pass files it, and fail as
//! one reader does: of a dump, and of an archive's entry.

use std::num::NonZeroU64;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use pgdt_dump::ReadOptions;
use pgdt_dump::cache::{CacheMode, Held, Opened};
use pgdt_fixtures::{EntryMethod, WIDE_TABLE, WideRows, WideStored, wide_archive};
use pgdt_io::internal::{Told, gzip_first_pass_cut, zstd_first_pass_spaced};
use pgdt_io::{
    Allowance, Arrangement, ArrangementRequest, Jobs, Origin, Recommendation, RowWork, WaitPolicy,
};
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
/// being gathered, those several readers took pieces of, and how many readers had no
/// piece to read, each time that was told.
#[derive(Debug, Default)]
struct Heard {
    gathered: AtomicUsize,
    shared: AtomicUsize,
    unseated: Mutex<Vec<usize>>,
}

/// The file at `path` mapped at `jobs` as `request` asks, and what was heard of
/// it.
async fn parsed(
    path: &Path,
    mode: &CacheMode,
    jobs: usize,
    request: &StatisticsRequest,
) -> (pgdt_core::Result<MapRun>, usize, usize) {
    let opened = opened(path, mode).await;
    read_as(opened, ReadOptions::default(), jobs, request).await
}

/// The file at `path` opened, a gzip dump's pass cut so that a few MiB of its
/// text are several parcels and its tasks' reaches many.
async fn opened(path: &Path, mode: &CacheMode) -> Opened {
    if path.extension().is_none_or(|suffix| suffix != "gz") {
        return mode.open(&Origin::local(path)).await.unwrap();
    }
    let (spacing, reach) = (NonZeroU64::new(1 << 20).unwrap(), NonZeroU64::new(128 << 10).unwrap());
    mode.open_source(gzip_first_pass_cut(path, spacing, reach)).await.unwrap()
}

/// What the owner of the dump `opened` is told from here on.
fn hearing(opened: &Opened) -> Arc<Heard> {
    let heard = Arc::new(Heard::default());
    let ear = Arc::clone(&heard);
    opened.source.holdings().tap(move |told| {
        if let Told::Unseated(count) = told {
            ear.unseated.lock().unwrap().push(count);
        }
        let count = match told {
            Told::Scanning => &ear.gathered,
            Told::Policy(WaitPolicy::MayWait) => &ear.shared,
            _ => return,
        };
        count.fetch_add(1, Ordering::Relaxed);
    });
    heard
}

/// [`parsed`] of what is `opened` already, each read as `read` says.
async fn read_as(
    opened: Opened,
    read: ReadOptions,
    jobs: usize,
    request: &StatisticsRequest,
) -> (pgdt_core::Result<MapRun>, usize, usize) {
    let heard = hearing(&opened);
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
/// few rows or a few parcels. **Several readers share it** wherever a worker is
/// left beside the pass's decode for a second of them, whether that decode is one
/// or a gzip dump's, with tasks ahead of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_first_parse_ends_a_block_wherever_the_file_does() {
    let request = StatisticsRequest::DATA;
    let long = format!("\n{}", "-- a comment\n".repeat(700_000));
    for (block, ends) in [(true, "\\.\n"), (false, "")] {
        for rows in [3, 2_000, 700_000] {
            let afters = ["", "\n", "\n-- done\n", &long];
            for (after, suffix) in afters.into_iter().flat_map(|a| [(a, ".zst"), (a, ".gz")]) {
                let text = one(block, rows, &format!("{ends}{after}"));
                let what = format!("{suffix}, block: {block}, {rows} rows, {} after", after.len());
                let (_dir, path) = written(text.as_bytes(), suffix);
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
        let text = std::fs::read(&fixture).unwrap();
        let (zstd, gzip) = (written(&text, ".zst"), written(&text, ".gz"));
        let read = async |gz: bool, jobs, chunk| {
            let spacing = NonZeroU64::new(1 << 10).unwrap();
            let source = match gz {
                true => gzip_first_pass_cut(&gzip.1, spacing, spacing),
                false => zstd_first_pass_spaced(&zstd.1, spacing),
            };
            let opened = CacheMode::DISABLED.open_source(source).await.unwrap();
            let read = ReadOptions::default().with_chunk_size(chunk);
            let (run, _, shared) = read_as(opened, read, jobs, &request).await;
            (run.unwrap().index, shared)
        };
        let mut taken = [0, 0];
        for gz in [false, true] {
            let (serial, _) = read(gz, 1, 1 << 10).await;
            for (jobs, chunk) in [(3, 1 << 10), (8, 1 << 10), (8, 100)] {
                let (index, shared) = read(gz, jobs, chunk).await;
                let at = format!("{}, gz: {gz}, at {jobs}, {chunk} a read", fixture.display());
                assert!(index.scanned_through == serial.scanned_through, "{at}");
                for (read, one) in index.spans.iter().zip(&serial.spans) {
                    assert_eq!(read, one, "{at}");
                }
                assert!(index == serial, "{at}");
                taken[usize::from(gz)] += shared;
            }
        }
        taken
    });
    for of in [0, 1] {
        let shared: usize = shared.iter().map(|taken| taken[of]).sum();
        assert!(shared > 1000, "{shared} shared, gz: {}", of == 1);
    }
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
    for suffix in [".zst", ".lz4", ".gz"] {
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

/// **A gzip file of one reach is shared as a longer one is**, a dump and a
/// directory's entry: no task can run on it, and its text is still several
/// parcels, each taken by whichever reader is free.
#[tokio::test(flavor = "multi_thread")]
async fn a_gzip_file_of_one_reach_is_shared() {
    let request = StatisticsRequest::DATA;
    let (_dir, dump) = written(one(true, 700_000, "\\.\n").as_bytes(), ".gz");
    let ends = "\\.\n\n\n";
    let rows = WideRows::Copy.text(1000);
    let rows = rows.strip_suffix(ends).unwrap().repeat(4500);
    assert!(rows.len() > 48 << 20, "three parcels at the least: {}", rows.len());
    let dir = tempfile::tempdir().unwrap();
    let short = |_| {
        let stream = pgdt_fixtures::compressed_as(format!("{rows}{ends}").as_bytes(), ".gz");
        assert!(stream.len() <= 4 << 20, "one reach: {}", stream.len());
        stream
    };
    let stored = WideStored::Directory(".gz");
    let archive = wide_archive(dir.path(), stored, (WideRows::Copy, 1000), short).await;
    for path in [&dump, &archive] {
        let read = async |jobs| {
            let (spacing, reach) =
                (NonZeroU64::new(1 << 20).unwrap(), NonZeroU64::new(1 << 30).unwrap());
            let source = CacheMode::DISABLED;
            let opened = match path.is_dir() {
                true => source.open(&Origin::local(path)).await.unwrap(),
                false => {
                    source.open_source(gzip_first_pass_cut(path, spacing, reach)).await.unwrap()
                }
            };
            let (run, _, shared) = read_as(opened, ReadOptions::default(), jobs, &request).await;
            (run.unwrap().index, shared)
        };
        let (serial, split) = read(1).await;
        assert_eq!(split, 0);
        for jobs in [2, 3, 8] {
            let (index, shared) = read(jobs).await;
            assert!(index == serial, "{} at {jobs}", path.display());
            assert_eq!(shared > 0, jobs > 2, "{} at {jobs}: {shared}", path.display());
        }
    }
}

/// Each way an archive's entry is stored that a first pass reads forward.
const ENTRIES: [WideStored; 6] = [
    WideStored::Custom(EntryMethod::Gzip),
    WideStored::Custom(EntryMethod::Lz4),
    WideStored::Custom(EntryMethod::Zstd),
    WideStored::Directory(".lz4"),
    WideStored::Directory(".zst"),
    WideStored::Directory(".gz"),
];

/// A `COPY` block's rows, and a run's, each some parcels of an entry and more than
/// one reach of a gzip file.
const WIDE: [(WideRows, u64); 2] = [(WideRows::Copy, 700_000), (WideRows::Inserts, 500_000)];

/// **An archive's entry a first pass reads forward is shared so too**, its `COPY`
/// block or its `INSERT` run, and mapped as one worker maps it: by three jobs up,
/// where its rows are gathered. **One stored as it is, in a file or a member of
/// its own, is shared by any two.** A custom archive's uncompressed entry stays
/// one reader's, whose read finds its places.
#[tokio::test(flavor = "multi_thread")]
async fn an_archive_s_entry_is_shared() {
    let bare = [WideStored::Directory(""), WideStored::Tar];
    let one_s = [WideStored::Custom(EntryMethod::None)];
    for stored in ENTRIES.into_iter().chain(bare).chain(one_s) {
        for rows in WIDE {
            let dir = tempfile::tempdir().unwrap();
            let path = wide_archive(dir.path(), stored, rows, |stream| stream).await;
            for request in [StatisticsRequest::DATA, StatisticsRequest::METADATA] {
                let (serial, _, split) = parsed(&path, &CacheMode::DISABLED, 1, &request).await;
                let serial = serial.unwrap().index;
                assert_eq!(split, 0, "{stored:?}");
                for jobs in [2, 3, 16] {
                    let what = format!("{stored:?} of {rows:?} at {jobs}, {request:?}");
                    let (run, _, shared) =
                        parsed(&path, &CacheMode::DISABLED, jobs, &request).await;
                    assert!(run.unwrap().index == serial, "{what}");
                    let gathers = request == StatisticsRequest::DATA;
                    let shares = ENTRIES.contains(&stored) && jobs > 2 && gathers;
                    let shares = shares || bare.contains(&stored);
                    // Each short `COPY` entry is offered before a byte of it is
                    // read, where a run is once it is found to outlast a chunk.
                    match rows.0 {
                        WideRows::Copy => assert_eq!(shared > 0, shares, "{what}: {shared}"),
                        WideRows::Inserts => assert_eq!(shared, usize::from(shares), "{what}"),
                    }
                }
            }
        }
    }
}

/// **What stops an archive's entry stops it alike at any count**, at any place in
/// it, in a `COPY` block and in an `INSERT` run: a custom one's fails the parse in
/// one reader's words, and a directory's file cut short leaves its own table
/// unread and maps every other.
#[tokio::test(flavor = "multi_thread")]
async fn an_archive_s_entry_fails_alike_whatever_the_count() {
    for stored in ENTRIES {
        for (rows, parts) in WIDE.into_iter().zip([&[2, 5, 9][..], &[5]]) {
            for part in parts {
                for damaged in [false, true] {
                    let what = format!("{stored:?} of {rows:?}, {part} tenths, damaged: {damaged}");
                    let made = |mut stream: Vec<u8>| {
                        let at = stream.len() * part / 10;
                        match damaged {
                            true => stream[at..at + 4000].fill(0xFF),
                            false => stream.truncate(at),
                        }
                        stream
                    };
                    fails_alike(stored, rows, !damaged, made, &what).await;
                }
            }
        }
    }
}

/// **A directory's file of `INSERT`s that lost its end condemns its own table alone
/// at any count**, where nothing of its stream says so: the two newlines after its
/// last statement, or that statement's end, gone from what was compressed, or from
/// a file that is not.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_of_inserts_short_of_its_end_condemns_its_own_table_at_any_count() {
    let rows = WIDE[1];
    let whole = rows.0.text(rows.1);
    for suffix in ["", ".lz4", ".zst", ".gz"] {
        for lost in [1, 2, 3, 20, whole.len() / 2] {
            let text = &whole.as_bytes()[..whole.len() - lost];
            let made = |_| match suffix {
                "" => text.to_vec(),
                suffix => pgdt_fixtures::compressed_as(text, suffix),
            };
            let what = format!("{suffix:?}, {lost} lost");
            fails_alike(WideStored::Directory(suffix), rows, true, made, &what).await;
        }
    }
}

/// An archive whose wide entry's stream is what `made` leaves of it ends a parse
/// at any count as at one: in its words, one `cut` short failing always and one
/// damaged where its codec or its rows say so, and keeping the map one keeps, of a
/// directory's file `cut` short every table but its own.
async fn fails_alike(
    stored: WideStored,
    rows: (WideRows, u64),
    cut: bool,
    made: impl Fn(Vec<u8>) -> Vec<u8>,
    what: &str,
) {
    let dir = tempfile::tempdir().unwrap();
    let path = wide_archive(dir.path(), stored, rows, made).await;
    let condemns = matches!(stored, WideStored::Directory(_)) && cut;
    let said = async |jobs| {
        let mode = CacheMode::enabled(dir.path().join(format!("{jobs}.pgdt")));
        let (run, ..) = parsed(&path, &mode, jobs, &StatisticsRequest::DATA).await;
        let read = run.map(|run| run.index).map_err(|error| error.to_string());
        let kept = match mode.open(&Origin::local(&path)).await.unwrap().cache {
            Held::Loaded(kept) if condemns => Some(kept.index),
            _ => None,
        };
        (read, kept)
    };
    let serial = said(1).await;
    assert!(serial.0.is_err() || !cut, "{what}");
    if condemns {
        let index = serial.1.as_ref().expect("it is kept");
        let entries = &index.archive.as_ref().unwrap().entries;
        let mut cut = entries.iter().filter(|entry| entry.data == EntryData::Cut);
        let named = cut.next().and_then(|entry| entry.name.table.as_deref());
        assert_eq!((named, cut.count()), (Some(WIDE_TABLE), 0), "{what}");
        let said = serial.0.as_ref().unwrap_err();
        assert!(said.contains(WIDE_TABLE), "{what}: {said}");
    }
    for jobs in [2, 3, 16] {
        assert!(said(jobs).await == serial, "{what} at {jobs}");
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
    for suffix in [".zst", ".lz4", ".gz"] {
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

/// **A gzip file's pass and the readers of what it decodes keep no more threads
/// busy than the count**: they divide what the frontier leaves between scanning
/// and inflating ahead, both at once, over a block and over a run, of a dump and of
/// a directory's entry.
#[tokio::test(flavor = "multi_thread")]
async fn a_gzip_file_s_tasks_and_readers_divide_the_count() {
    for block in [true, false] {
        let (_dir, dump) =
            written(one(block, 1_000_000, if block { "\\.\n" } else { "" }).as_bytes(), ".gz");
        let dir = tempfile::tempdir().unwrap();
        // Several reaches at the length one is of an archive's file.
        let rows = if block { (WideRows::Copy, 2_500_000) } else { (WideRows::Inserts, 1_500_000) };
        let stored = WideStored::Directory(".gz");
        let archive = wide_archive(dir.path(), stored, rows, |stream| stream).await;
        for (path, entry) in [(&dump, false), (&archive, true)] {
            for jobs in [2, 3, 4, 8, 16] {
                let opened = opened(path, &CacheMode::DISABLED).await;
                let holdings = opened.source.holdings().clone();
                let request = StatisticsRequest::DATA;
                let (run, ..) = read_as(opened, ReadOptions::default(), jobs, &request).await;
                let what = format!("entry: {entry}, block: {block}, at {jobs}");
                let taken = holdings.threads_taken();
                assert!(run.is_ok(), "{what}");
                assert!(taken.together <= jobs, "{what}: {taken:?}");
                assert_eq!(taken.scanning > 1, jobs > 2, "{what}: {taken:?}");
                assert!(taken.scanning < jobs, "{what}: {taken:?}");
                // A dump's text ahead of its first block is read in step, with tasks.
                assert_eq!(taken.tasks > 0, jobs > 2 || !entry, "{what}: {taken:?}");
                assert_eq!(taken.beside_a_fold > 0, jobs > 2, "{what}: {taken:?}");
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

/// **A parse stating no count shares its first pass as one stating it does**, by a
/// ceiling at the workers its length can feed: its map one worker's, over a dump of
/// any codec, one of a single short stream among them, and over an archive's entry,
/// each reader parked but while a piece is out for it (`docs/design/decisions.md`,
/// "D2", "D336"). One passing its rows by parks none, and one stating a count none
/// either.
#[tokio::test(flavor = "multi_thread")]
async fn a_parse_stating_no_count_seats_a_reader_a_parcel() {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let held = tempfile::tempdir().unwrap();
    let mut paths = Vec::new();
    let text = one(true, 1_000_000, "\\.\n");
    let dumps = [".gz", ".zst", ".lz4"].map(|suffix| written(text.as_bytes(), suffix));
    paths.extend(dumps.iter().map(|(_, path)| path.clone()));
    for (at, stored) in ENTRIES.into_iter().enumerate() {
        let dir = held.path().join(at.to_string());
        std::fs::create_dir(&dir).unwrap();
        paths.push(wide_archive(&dir, stored, WIDE[0], |stream| stream).await);
    }
    for path in paths {
        for request in [StatisticsRequest::DATA, StatisticsRequest::METADATA] {
            let what = format!("{}, {request:?}", path.display());
            let gathers = request == StatisticsRequest::DATA;
            let work = if gathers { RowWork::Recorded } else { RowWork::Passed };
            let (serial, ..) = parsed(&path, &CacheMode::DISABLED, 1, &request).await;
            for stated in [None, Some(4)] {
                let what = format!("{what}, {stated:?}");
                let (run, heard, asked) = unstated(&path, stated, work, &request).await;
                assert!(run.unwrap().index == serial.as_ref().unwrap().index, "{what}");
                let ceiling = matches!(asked, Jobs::Ceiling(_));
                assert_eq!(ceiling, gathers && stated.is_none(), "{what}: {asked:?}");
                let count = |of: &AtomicUsize| of.load(Ordering::Relaxed);
                let told = heard.unseated.lock().unwrap().clone();
                let most = match asked {
                    Jobs::Ceiling(most) if most > 1 => most,
                    _ => {
                        assert!(told.is_empty(), "{what}: {told:?}");
                        continue;
                    }
                };
                // The pass's own thread is one of the count. Every reader is off its
                // seat as a block opens, one takes it as the first piece is cut, and
                // none is left off as the block ends.
                let seats = most - 1;
                assert_eq!((told.iter().max(), told.last()), (Some(&seats), Some(&0)), "{what}");
                let opens = |at: &usize| told[*at] == seats && (*at == 0 || told[*at - 1] == 0);
                for at in (0..told.len()).filter(opens) {
                    assert_eq!(told[at + 1], seats - 1, "{what}: {told:?}");
                }
                // A gzip dump's reaches are cut finer than its parcels here.
                let source = opened(&path, &CacheMode::DISABLED).await.source;
                let Recommendation::Workers(passing) = source.default_workers(RowWork::Passed)
                else {
                    panic!("{what}: a count")
                };
                assert_eq!(most, cores.min(fed(&path)).max(passing), "{what}");
                assert_eq!(count(&heard.shared) > 0, most > 2, "{what}");
            }
        }
    }
}

/// How many workers the first read of the dump at `path`, or of the archive's one
/// wide entry, can feed: one for its pass and one for each MiB it is stored in.
fn fed(path: &Path) -> usize {
    let stored = |path: &Path| std::fs::metadata(path).unwrap().len();
    let longest = match path.is_dir() {
        true => std::fs::read_dir(path).unwrap().map(|file| stored(&file.unwrap().path())).max(),
        false => Some(stored(path)),
    };
    1 + longest.unwrap().div_ceil(1 << 20) as usize
}

/// The dump at `path` mapped as `request` asks at the count `stated`, or at the one its
/// source recommends a run doing `work`, with what was heard of it and the count asked.
async fn unstated(
    path: &Path,
    stated: Option<usize>,
    work: RowWork,
    request: &StatisticsRequest,
) -> (pgdt_core::Result<MapRun>, Arc<Heard>, Jobs) {
    let opened = opened(path, &CacheMode::DISABLED).await;
    let heard = hearing(&opened);
    let read = ReadOptions::default();
    let resolved = ArrangementRequest::of(&*opened.source, read.chunk_size_bytes, work, stated);
    let arranged = Arrangement::resolve(&Allowance::Stated(4480 << 20), resolved).unwrap();
    let (invalid, cancel) = (PostgresInvalidValues::Default, CancellationToken::new());
    let run = map_file(opened, read, &arranged, invalid, request, &cancel).await;
    (run, heard, resolved.jobs)
}
