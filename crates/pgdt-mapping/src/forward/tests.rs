use super::*;

use pgdt_dump::cache::CacheMode;
use pgdt_io::{ByteRangeSource, Extent, Ledger, LocalFileSource};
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
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("block_and_run.sql");
    let text = block_and_run();
    std::fs::write(&path, &text).unwrap();
    let size = text.len() as u64;
    let runtime = std::thread::current().id();
    for blocking in [true, false] {
        let recording = Recording::new(LocalFileSource::open(&path).unwrap(), None);
        let recording = if blocking { recording } else { recording.declining() };
        let scan = scheduled(&recording.inner, 2);
        let (reads, threads) = (Arc::clone(&recording.reads), Arc::clone(&recording.threads));
        let source: Arc<dyn ByteRangeSource> = Arc::new(recording);
        let opened = CacheMode::DISABLED.open_source(source).await.unwrap();
        let scanned = Arc::new(ScannedOn {
            tested: vec![(0, Kept::Whole)],
            threads: std::sync::Mutex::new(Vec::new()),
        });
        let counter: Arc<dyn FieldCount> = Arc::clone(&scanned) as Arc<dyn FieldCount>;
        // Every row held, so the run is read alone, and the block never
        // offered: each is the loop's own.
        let opener = Opener::new(move |header: &BlockHeader, (offset, line)| OpenBlock {
            recorder: Recorder::new(offset, line)
                .with_census(header.columns.len(), Arc::clone(&counter))
                .with_rows(),
            streams: false,
            offers_interior: false,
        });
        let (ledger, cancel, width) =
            (Ledger::unlimited(), CancellationToken::new(), Width::fixed());
        let ctx = PassContext {
            read: ReadContext {
                source: opened.source.as_ref(),
                scan,
                ledger: &ledger,
                cancel: &cancel,
                extent: Extent::Exact(size),
                width: &width,
            },
            cache: &CacheMode::DISABLED,
            watch: &opened.watch,
        };
        let mut index = DumpIndex::default();
        let stop = forward(&ctx, &mut index, None, Pass::Query, opener).await.unwrap();
        let arm = if blocking { "kept" } else { "declined" };
        assert_eq!(stop, MapStop::Reached, "{arm}");
        assert_eq!(index.blocks_with_database().count(), 2, "{arm}: the block and the run");
        let chunks = reads.lock().unwrap().len();
        assert!(chunks > 4, "{arm}: {chunks} reads, too few to rotate");
        let scanned_on: std::collections::HashSet<_> =
            scanned.threads.lock().unwrap().iter().copied().collect();
        let read_on: std::collections::HashSet<_> =
            threads.lock().unwrap().iter().copied().collect();
        assert_eq!(scanned_on.len(), 1, "{arm}: scanned on {scanned_on:?}");
        assert!(!scanned_on.contains(&runtime), "{arm}: scanned on the runtime's thread");
        match blocking {
            true => assert_eq!(read_on, scanned_on, "kept: read on {read_on:?}"),
            false => assert!(read_on.is_empty(), "declined: no synchronous read"),
        }
    }
}
