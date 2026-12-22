use super::*;
use pgdt_core::Position;

use pgdt_dump::cache::CacheMode;
use pgdt_io::{ByteRangeSource, Extent, Ledger, LocalFileSource, ReadingRun};
use pgdt_model::internal::{FieldCount, Kept};
use tokio_util::sync::CancellationToken;

use crate::context::ReadContext;
use crate::interior::tests::{Recording, ScannedOn, idle_blocking_threads, scheduled};
use crate::interior::width::Width;
use crate::open::OpenBlock;

/// A `COPY` block of one column's rows, then a run of `public.u`'s one-row
/// statements, each long enough to be read in many 8-byte chunks.
fn block_and_run() -> String {
    let mut file =
        String::from("SET standard_conforming_strings = on;\n\nCOPY public.t (a) FROM stdin;\n");
    for i in 0..60 {
        file.push_str(&format!("{i}\n"));
    }
    file.push_str("\\.\n\n");
    for i in 0..60 {
        file.push_str(&format!("INSERT INTO public.u (a, b) VALUES ({i}, 'q{i}');\n"));
    }
    file.push_str("\n\n--\n-- end\n--\n\n");
    file
}

/// **The serial loop reads and scans every chunk on one thread, kept for
/// its life**, however many of the runtime's blocking threads idle, as a
/// piece does (`docs/design/decisions.md`, "D281"): every synchronous read
/// of a file read in many chunks, and every field the census of its block
/// and of its run tests, on one thread that is not the runtime's — the
/// run's, offered to the leader at its start and read alone throughout, its
/// rows held, in jobs on the loop's thread too. A source declining the
/// synchronous read is read on the runtime, and scanned on one thread all
/// the same.
#[tokio::test(flavor = "current_thread")]
async fn the_serial_loop_reads_and_scans_every_chunk_on_one_thread() {
    idle_blocking_threads(8).await;
    let runtime = std::thread::current().id();
    for blocking in [true, false] {
        let arm = if blocking { "kept" } else { "declined" };
        let mapped = map_recorded(&block_and_run(), blocking).await;
        assert_eq!(mapped.blocks, 2, "{arm}: the block and the run");
        assert!(mapped.reads > 4, "{arm}: {} reads, too few to rotate", mapped.reads);
        let Mapped { scanned_on, read_on, .. } = mapped;
        assert_eq!(scanned_on.len(), 1, "{arm}: scanned on {scanned_on:?}");
        assert!(!scanned_on.contains(&runtime), "{arm}: scanned on the runtime's thread");
        match blocking {
            true => assert_eq!(read_on, scanned_on, "kept: read on {read_on:?}"),
            false => assert!(read_on.is_empty(), "declined: no synchronous read"),
        }
    }
}

/// **The serial loop reads a stretch of chunks in one job**, each chunk's
/// scan to its end and the next chunk's read, measure and draw one
/// synchronous stretch wherever the draw waits on nothing
/// (`docs/design/decisions.md`, "D281"): over a block it reads itself, the
/// first read's job and one a stretch, ended by each event the loop awaits
/// on — the block's header and its close — and the file's end, however many
/// chunks each spans. The map's text is read on the runtime once the loop
/// ends.
#[tokio::test(flavor = "current_thread")]
async fn the_serial_loop_reads_a_stretch_in_one_job() {
    let mut text =
        String::from("SET standard_conforming_strings = on;\n\nCOPY public.t (a) FROM stdin;\n");
    (0..60).for_each(|i| text.push_str(&format!("{i}\n")));
    text.push_str("\\.\n\n--\n-- end\n--\n\n");
    let Mapped { blocks, jobs, blocking_reads: reads, .. } = map_recorded(&text, true).await;
    assert_eq!(blocks, 1, "the block");
    assert!(reads > 4, "{reads} reads, too few to count");
    assert_eq!(jobs, 1 + 3, "{jobs} jobs over {reads} reads");
}

/// **The serial loop's job ends on a draw that waits, its line still
/// waiting under its key** (`docs/design/decisions.md`, "D281"): over a
/// block whose row grows well past its chunks, the first read's job, one a
/// stretch ended by the block's header, by the first draw for the row that
/// waits, by the block's close and by the file's end, and the chunk the
/// draw dropped read again once it is admitted.
#[tokio::test(flavor = "current_thread")]
async fn the_serial_loop_s_job_ends_on_a_draw_that_waits() {
    let mut text =
        String::from("SET standard_conforming_strings = on;\n\nCOPY public.t (a) FROM stdin;\n");
    text.push_str("1\n2\n");
    let line = text.len() as u64;
    text.push_str(&format!("{}\n3\n\\.\n\n--\n-- end\n--\n\n", "y".repeat(200)));
    // Room for every line but the long row, held whole.
    let (ledger, earlier) = pgdt_io::internal::waiting_ledger(64);
    let waiting = Waiting { ledger: &ledger, earlier, line };
    let Mapped { blocks, jobs, blocking_reads: reads, .. } =
        map_recorded_on(&text, true, Some(waiting)).await;
    assert_eq!(blocks, 1, "the block");
    assert!(reads > 8, "{reads} reads, too few to count");
    assert_eq!(jobs, 1 + 4 + 1, "{jobs} jobs over {reads} reads");
}

/// A ledger a mapping pass draws on, an earlier line holding on it, and the
/// start of the line whose draw waits behind that one
/// ([`pgdt_io::internal::waits_behind`]).
struct Waiting<'a> {
    ledger: &'a Ledger,
    earlier: pgdt_io::Holder,
    line: u64,
}

/// What [`map_recorded`] found: the blocks mapped, the jobs its loop sent
/// to kept threads, the reads it made, those of them made synchronously, and
/// the threads its census and its synchronous reads ran on.
struct Mapped {
    blocks: usize,
    jobs: usize,
    reads: usize,
    blocking_reads: usize,
    scanned_on: std::collections::HashSet<std::thread::ThreadId>,
    read_on: std::collections::HashSet<std::thread::ThreadId>,
}

/// **`text` mapped by the serial loop in 8-byte reads**, every row held, so
/// a run is read alone, and no block offered: each the loop's own. Its
/// source reads on the loop's thread where `blocking`, and declines to
/// otherwise.
async fn map_recorded(text: &str, blocking: bool) -> Mapped {
    map_recorded_on(text, blocking, None).await
}

/// [`map_recorded`], drawing on `waiting`'s ledger where one is given, its
/// one wait asserted where it waits.
async fn map_recorded_on(text: &str, blocking: bool, waiting: Option<Waiting<'_>>) -> Mapped {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mapped.sql");
    std::fs::write(&path, text).unwrap();
    let size = text.len() as u64;
    let recording = Recording::new(LocalFileSource::open(&path).unwrap(), None);
    let recording = if blocking { recording } else { recording.declining() };
    let scan = scheduled(&recording.inner, 2);
    let holdings = recording.inner.holdings().clone();
    let (reads, threads) = (Arc::clone(&recording.reads), Arc::clone(&recording.threads));
    let source: Arc<dyn ByteRangeSource> = Arc::new(recording);
    let opened = CacheMode::DISABLED.open_source(source, &holdings).await.unwrap();
    let scanned = Arc::new(ScannedOn {
        tested: vec![(0, Kept::Whole)],
        threads: std::sync::Mutex::new(Vec::new()),
    });
    let counter: Arc<dyn FieldCount> = Arc::clone(&scanned) as Arc<dyn FieldCount>;
    let opener = Opener::new(move |header: &BlockHeader, (offset, line)| OpenBlock {
        recorder: Recorder::new(offset, line)
            .with_census(header.columns.len(), Arc::clone(&counter))
            .with_rows(),
        streams: false,
        offers_interior: false,
    });
    let unlimited = Ledger::unlimited();
    let ledger = waiting.as_ref().map_or(&unlimited, |waiting| waiting.ledger);
    let (cancel, width) = (CancellationToken::new(), Width::fixed());
    let ctx = PassContext {
        read: ReadContext {
            holdings: &pgdt_io::Holdings::new(),
            archive: None,
            source: &opened.source,
            options: scan.read,
            run: ReadingRun::new(scan.parallelism),
            ledger,
            cancel: &cancel,
            extent: Extent::Exact(size),
            width: &width,
        },
        cache: &opened.writer,
        watch: &opened.watch,
    };
    let mut index = DumpIndex::default();
    let mapping = forward(&ctx, &mut index, None, Pass::Query, opener);
    let (stop, jobs) = match waiting {
        None => pgdt_io::internal::counting_jobs(mapping).await,
        Some(Waiting { ledger, earlier, line }) => {
            pgdt_io::internal::waits_behind(
                mapping,
                ledger,
                earlier,
                Position::in_file(line),
                "the serial loop",
            )
            .await
        }
    };
    assert_eq!(stop.unwrap(), MapStop::Reached);
    let reads = reads.lock().unwrap().len();
    let blocking_reads = threads.lock().unwrap().len();
    let scanned_on = scanned.threads.lock().unwrap().iter().copied().collect();
    let read_on = threads.lock().unwrap().iter().copied().collect();
    let blocks = index.blocks_with_database().count();
    Mapped { blocks, jobs, reads, blocking_reads, scanned_on, read_on }
}
