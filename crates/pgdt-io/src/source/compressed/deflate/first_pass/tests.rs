use std::collections::HashSet;
use std::future::Future;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use bytes::Bytes;

use crate::WindowProvider;
use crate::source::compressed::index_refused;
use crate::test_support::*;
use crate::{
    BlockingRead, BuiltOver, ByteRangeSource, CompressionIndex, Extent, KnownCompression,
    LocalFileSource, OpenedDump, Origin, OwnedSource, Parallelism, ReadingRun, Recognized,
    Recommendation, WindowStore,
};

use super::*;

/// The spacing the tests place checkpoints at, short enough that the payload
/// is several pallets.
const SPACING: NonZeroU64 = NonZeroU64::new(32 * 1024).unwrap();

/// The two feeds a pass reads through: the file pulled from, and the same
/// file fetched through a transport.
const FEEDS: [&str; 2] = ["pulled", "fetched"];

/// A feed over `path` of the kind `name` names.
fn feed(name: &str, path: &std::path::Path) -> Feed {
    match name {
        "pulled" => Feed::file(path).unwrap(),
        _ => Feed::Fetched(LocalFileSource::open(path).unwrap().into()),
    }
}

/// What a pass over `path` names it by.
fn named(path: &std::path::Path) -> Named {
    Origin::local(path).to_string().into()
}

/// `source` read forward from `from` to its end in `chunk`-byte reads, as a
/// scan to an open end reads.
async fn scanned(source: &dyn ByteRangeSource, from: u64, chunk: usize) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let read = source.read_at_most(from + out.len() as u64, chunk).await.unwrap();
        out.extend_from_slice(&read);
        if read.len() < chunk {
            return out;
        }
    }
}

/// `dump`'s gzip index.
fn gzip_index_of(dump: &OpenedDump) -> GzipIndex {
    match dump.compression_index() {
        Some(CompressionIndex::Gzip(index)) => index,
        other => panic!("a gzip first pass answers a gzip index, not {other:?}"),
    }
}

/// Every window `index` holds, read through its provider.
fn windows_of(index: &GzipIndex) -> Vec<Vec<u8>> {
    (0..index.checkpoint_count())
        .map(|c| {
            let mut window = vec![0u8; index.window_len(c).unwrap()];
            index.read_window(c, &mut window).unwrap();
            window
        })
        .collect()
}

/// **A first pass reads the file and builds the index a forward pass over it
/// builds**, on both feeds and at a chunk that ends nowhere in particular:
/// the plaintext whole, the extent open until the read that meets the end and
/// exact from it, and the complete index, every checkpoint's window read
/// through the provider beside it, equal to `pgdt_gzip_seek`'s own pass's.
#[tokio::test]
async fn a_first_pass_reads_the_file_and_builds_its_index() {
    let payload = gzip_test_payload();
    let (compressed, expected) = gzip_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    for feed_name in FEEDS {
        let pass = GzipFirstPass::spaced(
            named(compressed.path()),
            feed(feed_name, compressed.path()),
            stored,
            SPACING,
            &WindowStore::default().unbudgeted(),
        )
        .unwrap();
        assert_eq!(pass.extent().await.unwrap(), Extent::Open { at_least: 0 }, "{feed_name}");
        assert_eq!(
            pass.default_workers(crate::RowWork::Passed),
            Recommendation::Workers(1),
            "{feed_name}"
        );
        let shared = match feed_name {
            "pulled" => Recommendation::Ceiling(crate::cores::given()),
            _ => Recommendation::Workers(1),
        };
        assert_eq!(pass.default_workers(crate::RowWork::Recorded), shared, "{feed_name}");
        let half = pass.read_range(0, payload.len() / 2).await.unwrap();
        assert_eq!(&half[..], &payload[..payload.len() / 2], "{feed_name}");
        let Extent::Open { at_least } = pass.extent().await.unwrap() else {
            panic!("{feed_name}: the end is not known halfway");
        };
        assert_eq!(at_least, payload.len() as u64 / 2, "{feed_name}");
        let partial = gzip_index_of(pass.dump());
        assert!(!partial.is_complete() && partial.pallet_count() >= 1, "{feed_name}");

        let rest = scanned(&pass, half.len() as u64, 7919).await;
        assert_eq!(&rest[..], &payload[half.len()..], "{feed_name}");
        assert_eq!(pass.extent().await.unwrap(), Extent::Exact(payload.len() as u64));
        let built = gzip_index_of(pass.dump());
        assert_eq!(built, expected, "{feed_name}");
        assert_eq!(windows_of(&built), windows_of(&expected), "{feed_name}");
    }
}

/// **The pass holds its windows in a file with no name, made where it is
/// told**: a pass keeping them in a directory of its own leaves nothing there,
/// halfway or at its end, while every window reads back as `pgdt_gzip_seek`'s own
/// pass placed it. One told a directory that does not exist reads a file under
/// the spacing whole, placing no window holding bytes, and refuses the read
/// that would place one, naming the directory, rather than holding the window
/// in memory.
#[tokio::test]
async fn a_first_pass_keeps_its_windows_where_it_is_told() {
    let payload = gzip_test_payload();
    let (compressed, expected) = gzip_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    let dir = tempfile::tempdir().unwrap();
    let left_in = |dir: &std::path::Path| std::fs::read_dir(dir).unwrap().count();
    for feed_name in FEEDS {
        let pass = GzipFirstPass::spaced(
            named(compressed.path()),
            feed(feed_name, compressed.path()),
            stored,
            SPACING,
            &WindowStore::nameless_in(dir.path()).unbudgeted(),
        )
        .unwrap();
        let half = pass.read_range(0, payload.len() / 2).await.unwrap();
        let partial = gzip_index_of(pass.dump());
        assert!(partial.checkpoint_count() > 1, "{feed_name}: windows were placed");
        assert_eq!(windows_of(&partial), windows_of(&expected)[..partial.checkpoint_count()]);
        assert_eq!(left_in(dir.path()), 0, "{feed_name}: the file has no name");
        scanned(&pass, half.len() as u64, 1 << 20).await;
        assert_eq!(windows_of(&gzip_index_of(pass.dump())), windows_of(&expected), "{feed_name}");
        assert_eq!(left_in(dir.path()), 0, "{feed_name}: the file has no name");
    }

    let missing = dir.path().join("absent");
    let small = &payload[..SPACING.get() as usize / 2];
    let (small_compressed, _) = gzip_indexed(small, SPACING.get());
    let small_stored = std::fs::metadata(small_compressed.path()).unwrap().len();
    for feed_name in FEEDS {
        let pass = GzipFirstPass::spaced(
            named(small_compressed.path()),
            feed(feed_name, small_compressed.path()),
            small_stored,
            SPACING,
            &WindowStore::nameless_in(&missing).unbudgeted(),
        )
        .unwrap();
        assert_eq!(scanned(&pass, 0, 4096).await, small, "{feed_name}");

        let pass = GzipFirstPass::spaced(
            named(compressed.path()),
            feed(feed_name, compressed.path()),
            stored,
            SPACING,
            &WindowStore::nameless_in(&missing).unbudgeted(),
        )
        .unwrap();
        let refused = pass.read_range(0, payload.len() / 2).await.unwrap_err().to_string();
        assert!(
            refused.contains(&missing.display().to_string()) && refused.contains("windows"),
            "{feed_name}: {refused}"
        );
    }
    assert!(!missing.exists());
}

/// **A pass's own file failing after it is made names its directory**: a write
/// to one that refuses writes, as a full disk does, and a read back from one
/// that refuses reads, each an [`Error::File`] naming the directory, the
/// read's carried through `WindowProvider`'s `io::Error` and handed back as
/// itself.
#[test]
fn a_pass_s_failing_file_names_its_directory() {
    let dir = tempfile::tempdir().unwrap();
    let file = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    let open = |write: bool| {
        std::fs::OpenOptions::new().read(!write).write(write).open(file.path()).unwrap()
    };
    let named = |error: &Error, expected: &str| {
        let Error::File { doing, path, .. } = error else { panic!("not named: {error:?}") };
        assert_eq!((*doing, path.as_path()), (expected, dir.path()));
    };

    let read_only = PassWindows::spilling_into(open(false), dir.path(), &SPILLING);
    let error =
        read_only.place(0, 1 << 20, &[7u8; 64]).expect_err("a read-only file refuses the write");
    named(&error, "write the file a gzip first pass holds its windows in, in");

    let write_only = PassWindows::spilling_into(open(true), dir.path(), &SPILLING);
    assert!(write_only.place(0, 1 << 20, &[7u8; 64]).unwrap());
    let failed = write_only.read_window(0, &mut [0u8; 64]).expect_err("refused");
    named(&Error::from(failed), "read back the file a gzip first pass holds its windows in, in");
}

/// **The pass hands over to the indexed source at the end**: its reads and
/// partitioning are then the indexed source's, so a range is cut at pallet
/// starts, a read anywhere answers the payload's bytes, and a read past the
/// end is short where it may be and refused where it may not.
#[tokio::test]
async fn a_finished_pass_reads_as_the_indexed_source() {
    let payload = gzip_test_payload();
    let (compressed, expected) = gzip_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    for feed_name in FEEDS {
        let pass = GzipFirstPass::spaced(
            named(compressed.path()),
            feed(feed_name, compressed.path()),
            stored,
            SPACING,
            &WindowStore::default().unbudgeted(),
        )
        .unwrap();
        read_under(&pass, crate::Parallelism::workers(4, 1 << 30));
        let advised = || {
            let whole = 0..payload.len() as u64;
            pass.partitions(whole, crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES, 1 << 30)
        };
        let advice = advised();
        assert_eq!(advice.max_partitions(), Some(1), "{feed_name}: {advice:?}");
        scanned(&pass, 0, 1 << 20).await;
        let len = payload.len() as u64;
        let advice = advised();
        let crate::PartitionBoundaries::At(cuts) = advice.boundaries() else {
            panic!("{feed_name}: the indexed source cuts at its pallets: {advice:?}");
        };
        let starts: Vec<u64> = expected.pallet_ranges().map(|pallet| pallet.start).collect();
        assert!(!cuts.is_empty(), "{feed_name}: the indexed source cuts at pallet starts");
        assert!(cuts.iter().all(|cut| starts.contains(cut)), "{feed_name}: {cuts:?}");
        let mid = len / 3;
        assert_eq!(&pass.read_range(mid, 100).await.unwrap()[..], &payload[mid as usize..][..100]);
        assert_eq!(pass.read_at_most(len - 10, 100).await.unwrap().len(), 10, "{feed_name}");
        assert!(pass.read_range(len - 10, 100).await.is_err(), "{feed_name}");
    }
}

/// **A read behind the frontier decodes from the last checkpoint at or
/// before it** — inside a pallet the pass has closed and inside the one it is
/// in — and leaves the frontier where it stood, so the pass then builds the
/// same index. Its reads answer the payload's bytes, which a continued decode
/// and a restarted one both do, across a closed pallet's end and into the open
/// pallet, and every closed pallet it leaves, or stops inside as the reads
/// complete, compares its check and passes.
#[tokio::test]
async fn a_read_behind_the_frontier_reads_from_its_checkpoint() {
    let payload = gzip_test_payload();
    let (compressed, expected) = gzip_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    for feed_name in FEEDS {
        let pass = GzipFirstPass::spaced(
            named(compressed.path()),
            feed(feed_name, compressed.path()),
            stored,
            SPACING,
            &WindowStore::default().unbudgeted(),
        )
        .unwrap();
        let ahead = payload.len() * 2 / 3;
        pass.read_range(0, ahead).await.unwrap();
        let open_pallet = gzip_index_of(pass.dump()).pallet_ranges().last().unwrap().end;
        let second = gzip_index_of(pass.dump()).pallet_ranges().nth(1).unwrap();
        let across = second.end as usize - 50;
        for (from, len) in [
            (10, 5000),
            (5010, 3000),
            (open_pallet as usize + 7, 900),
            (0, 64),
            (across, 100),
            (open_pallet as usize - 20, 40),
            (second.start as usize + 3, 10),
        ] {
            let read = pass.read_range(from as u64, len).await.unwrap();
            assert_eq!(&read[..], &payload[from..from + len], "{feed_name}: {from}+{len}");
        }
        pass.complete_reads().await.unwrap();
        assert_eq!(pass.extent().await.unwrap(), Extent::Open { at_least: ahead as u64 });
        // Straddling the frontier, from behind it.
        let read = pass.read_range(ahead as u64 - 100, 300).await.unwrap();
        assert_eq!(&read[..], &payload[ahead - 100..ahead + 200], "{feed_name}");
        let rest = scanned(&pass, ahead as u64, 4096).await;
        assert_eq!(&rest[..], &payload[ahead..], "{feed_name}");
        assert_eq!(gzip_index_of(pass.dump()), expected, "{feed_name}");
    }
}

/// **A read begun behind the frontier that meets the file's end completes
/// the index**, on both feeds: the decode behind serves it to where the
/// frontier stands and the frontier the rest, so the pass hands over, its
/// extent exact and its index the one a forward pass builds.
#[tokio::test]
async fn a_read_from_behind_the_frontier_meeting_the_end_completes_the_index() {
    let payload = gzip_test_payload();
    let (compressed, expected) = gzip_indexed(&payload, SPACING.get());
    for feed_name in FEEDS {
        let stored = std::fs::metadata(compressed.path()).unwrap().len();
        let pass = GzipFirstPass::spaced(
            named(compressed.path()),
            feed(feed_name, compressed.path()),
            stored,
            SPACING,
            &WindowStore::default().unbudgeted(),
        )
        .unwrap();
        let ahead = payload.len() / 2;
        pass.read_range(0, ahead).await.unwrap();
        let from = ahead / 3;
        let read = pass.read_at_most(from as u64, payload.len()).await.unwrap();
        assert_eq!(&read[..], &payload[from..], "{feed_name}");
        let exact = Extent::Exact(payload.len() as u64);
        assert_eq!(pass.extent().await.unwrap(), exact, "{feed_name}");
        assert_eq!(gzip_index_of(pass.dump()), expected, "{feed_name}");
        pass.complete_reads().await.unwrap();
    }
}

/// **An instrumented pass begins each decode behind its frontier holding
/// none**, the decode it leaves dropped first (`Sizing::pass_bytes`): the
/// first read behind begins one, a read moving to the second pallet begins
/// one, and one running on past that pallet's end begins the next pallet's,
/// three begun and none holding another, the last a crossing. Counted as
/// differences, the reading being the process's.
#[cfg(feature = "introspect")]
#[tokio::test]
async fn an_instrumented_pass_begins_each_decode_behind_its_frontier_holding_none() {
    use pgdt_core::instrument::behind_reading;
    let payload = gzip_test_payload();
    let (compressed, _) = gzip_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    let pass = GzipFirstPass::spaced(
        named(compressed.path()),
        feed("pulled", compressed.path()),
        stored,
        SPACING,
        &WindowStore::default().unbudgeted(),
    )
    .unwrap();
    pass.read_range(0, payload.len() * 2 / 3).await.unwrap();
    let second = gzip_index_of(pass.dump()).pallet_ranges().nth(1).unwrap();
    let before = behind_reading();
    for (from, len) in
        [(10, 5000), (second.start as usize + 3, 10), (second.end as usize - 50, 100)]
    {
        let read = pass.read_range(from as u64, len).await.unwrap();
        assert_eq!(&read[..], &payload[from..from + len], "{from}+{len}");
    }
    let after = behind_reading();
    pass.complete_reads().await.unwrap();
    assert_eq!(after.holding, before.holding, "{before:?} then {after:?}");
    assert!(after.begun >= before.begun + 3, "{before:?} then {after:?}");
    assert!(after.crossed > before.crossed, "{before:?} then {after:?}");
}

/// **A forward decode kept behind the frontier serves only while its pallet is
/// the open one**: a read inside the open pallet keeps a forward decode, and
/// once the frontier has closed that pallet, the next read there, past where
/// the kept decode stands, is served by a decode of the closed pallet begun at
/// its checkpoint, which compares the pallet's CRC-32 as the reads complete. On
/// both feeds.
#[tokio::test]
async fn a_kept_forward_decode_is_left_once_its_pallet_closes() {
    let payload = gzip_test_payload();
    let (compressed, _) = gzip_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    for feed_name in FEEDS {
        let pass = GzipFirstPass::spaced(
            named(compressed.path()),
            feed(feed_name, compressed.path()),
            stored,
            SPACING,
            &WindowStore::default().unbudgeted(),
        )
        .unwrap();
        let ahead = payload.len() * 2 / 3;
        pass.read_range(0, ahead).await.unwrap();
        let open = gzip_index_of(pass.dump()).pallet_ranges().last().unwrap().end;
        assert!(open + 300 <= ahead as u64, "{feed_name}: {open} against {ahead}");

        let read = pass.read_range(open + 7, 100).await.unwrap();
        assert_eq!(&read[..], &payload[open as usize + 7..][..100], "{feed_name}");
        assert_eq!(
            pass.lock().behind_is_closed(),
            Some(false),
            "{feed_name}: inside the open pallet"
        );

        let mut frontier = ahead as u64;
        while !gzip_index_of(pass.dump()).pallet_ranges().any(|pallet| pallet.start == open) {
            frontier += pass.read_range(frontier, 4096).await.unwrap().len() as u64;
        }

        let read = pass.read_range(open + 200, 100).await.unwrap();
        assert_eq!(&read[..], &payload[open as usize + 200..][..100], "{feed_name}");
        assert_eq!(pass.lock().behind_is_closed(), Some(true), "{feed_name}: once it has closed");
        pass.complete_reads().await.unwrap();
    }
}

/// `path` read through a transport that, once told to, never answers its
/// next fetch, saying when that fetch has been asked for.
struct Stalling {
    inner: Arc<dyn ByteRangeSource>,
    stall: Mutex<bool>,
    stalled: tokio::sync::Notify,
}

impl Stalling {
    fn over(path: &std::path::Path) -> (Arc<Stalling>, OwnedSource) {
        let file = OwnedSource::from(LocalFileSource::open(path).unwrap());
        let stalled = tokio::sync::Notify::new();
        file.wrapped(|inner| Stalling { inner, stall: Mutex::new(false), stalled })
    }

    /// Drop `run` once it has asked for a fetch, which never answers.
    async fn drop_mid_fetch<T>(&self, run: impl Future<Output = T>) {
        *self.stall.lock().unwrap() = true;
        tokio::select! {
            _ = run => panic!("the run finished without fetching"),
            () = self.stalled.notified() => {}
        }
    }
}

impl ByteRangeSource for Stalling {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        if std::mem::take(&mut *self.stall.lock().unwrap()) {
            self.stalled.notify_one();
            return Box::pin(std::future::pending());
        }
        self.inner.read_range(offset, len)
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        self.inner.extent()
    }
}

/// **A read the kept decode continues is served from it, whatever was left
/// marked by a run dropped while it fetched**: on the fetched feed, a read
/// behind the frontier dropped at its first fetch keeps a closed pallet's
/// decode with nothing fed it; a read in the open pallet, or the reads
/// completing, dropped while that decode fetched to be drained, leaves it
/// marked to be left; and a read the kept decode continues to answers the
/// payload's bytes there, its pallet's check passing as the reads complete.
#[tokio::test]
async fn a_read_continuing_the_kept_decode_ignores_a_dropped_runs_leaving() {
    let payload = gzip_test_payload();
    let (compressed, _) = gzip_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    for dropped in ["a read elsewhere", "the reads completing"] {
        let (raw, transport) = Stalling::over(compressed.path());
        let pass = GzipFirstPass::spaced(
            named(compressed.path()),
            Feed::Fetched(transport),
            stored,
            SPACING,
            &WindowStore::default().unbudgeted(),
        )
        .unwrap();
        pass.read_range(0, payload.len() * 2 / 3).await.unwrap();
        let pallets: Vec<_> = gzip_index_of(pass.dump()).pallet_ranges().collect();
        assert!(pallets.len() >= 2, "{pallets:?}");
        let (kept, open) = (pallets[1].clone(), pallets.last().unwrap().end);

        raw.drop_mid_fetch(pass.read_range(kept.start + 5, 10)).await;
        match dropped {
            "a read elsewhere" => raw.drop_mid_fetch(pass.read_range(open + 5, 10)).await,
            _ => raw.drop_mid_fetch(pass.complete_reads()).await,
        }

        let from = kept.start as usize + 5;
        let read = pass.read_range(from as u64, 100).await.unwrap();
        assert_eq!(&read[..], &payload[from..from + 100], "after {dropped}");
        pass.complete_reads().await.unwrap();
    }
}

/// A pallet decode's refusal of a pallet whose plaintext does not match the
/// CRC-32 its index recorded.
fn is_pallet_check(error: &Error) -> bool {
    matches!(
        error.codec_cause::<pgdt_gzip_seek::Error>(),
        Some(pgdt_gzip_seek::Error::PalletCheck { .. })
    )
}

/// **A read behind the frontier inside a closed pallet is checked against the
/// CRC-32 that pallet recorded**, whatever provider its window was read through:
/// over a resumed index whose provider hands out a damaged window for a pallet
/// the earlier pass closed, a read leaving that pallet is refused, one stopped
/// inside it is refused as the reads complete — once, the pallet being left —
/// and so is the read whose decode leaves it for another; while a read of an
/// undamaged closed pallet, and one inside the open pallet, the frontier's own,
/// answer the payload's bytes. On both feeds.
#[tokio::test]
async fn a_read_behind_the_frontier_is_checked_against_its_pallets_crc() {
    let payload = gzip_test_payload();
    let (compressed, _) = gzip_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    let interrupted = GzipFirstPass::spaced(
        named(compressed.path()),
        Feed::file(compressed.path()).unwrap(),
        stored,
        SPACING,
        &WindowStore::default().unbudgeted(),
    )
    .unwrap();
    interrupted.read_range(0, payload.len() - 1000).await.unwrap();
    let saved = gzip_index_of(interrupted.dump());
    let pallets: Vec<_> = saved.pallet_ranges().collect();
    assert!(pallets.len() >= 3, "{pallets:?}");
    let damaged = 1;
    let mut windows = windows_of(&saved);
    assert!(!windows[damaged].is_empty(), "the damaged pallet begins inside the member");
    windows[damaged].iter_mut().for_each(|byte| *byte ^= 0x55);
    let held = Arc::new(crate::source::compressed::window::HeldWindows(windows));
    let saved = saved.with_windows(held);
    let pallet = pallets[damaged].clone();
    let open = pallets.last().unwrap().end as usize;
    for feed_name in FEEDS {
        let resumed = || {
            GzipFirstPass::resumed(
                named(compressed.path()),
                feed(feed_name, compressed.path()),
                stored,
                saved.clone(),
                &WindowStore::default().unbudgeted(),
            )
            .unwrap()
        };

        let pass = resumed();
        let error = pass.read_range(pallet.start + 5, (pallet.end - pallet.start) as usize).await;
        assert!(is_pallet_check(&error.unwrap_err()), "{feed_name}: leaving the pallet");
        for (from, len) in [(10, 3000), (pallets[2].start as usize + 9, 500), (open + 11, 700)] {
            let read = pass.read_range(from as u64, len).await.unwrap();
            assert_eq!(&read[..], &payload[from..from + len], "{feed_name}: {from}+{len}");
        }
        pass.complete_reads().await.unwrap();

        let pass = resumed();
        pass.read_range(pallet.start + 5, 10).await.unwrap();
        let error = pass.complete_reads().await.unwrap_err();
        assert!(is_pallet_check(&error), "{feed_name}: as the reads complete: {error}");
        pass.complete_reads().await.unwrap();

        let pass = resumed();
        pass.read_range(pallet.start + 5, 10).await.unwrap();
        let error = pass.read_range(0, 10).await.unwrap_err();
        assert!(is_pallet_check(&error), "{feed_name}: leaving it for another: {error}");
        let read = pass.read_range(0, 10).await.unwrap();
        assert_eq!(&read[..], &payload[..10], "{feed_name}");
        let rest = scanned(&pass, open as u64, 4096).await;
        assert_eq!(&rest[..], &payload[open..], "{feed_name}");
    }
}

/// **A pass resumed from the index an interrupted one saved builds the index
/// an uninterrupted pass builds**: from a checkpoint inside the member and
/// from the member's start, on both feeds, reading on from before its last
/// checkpoint, or from it where it is the member's start, and from past it; and the resumed pass answers the saved index
/// until it places a checkpoint of its own, so a cache saved from it is
/// judged against what it holds.
#[tokio::test]
async fn a_resumed_pass_builds_the_uninterrupted_index() {
    let payload = gzip_test_payload();
    let (compressed, expected) = gzip_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    for stop in [payload.len() / 2, 100] {
        let interrupted = GzipFirstPass::spaced(
            named(compressed.path()),
            Feed::file(compressed.path()).unwrap(),
            stored,
            SPACING,
            &WindowStore::default().unbudgeted(),
        )
        .unwrap();
        interrupted.read_range(0, stop).await.unwrap();
        let saved = gzip_index_of(interrupted.dump());
        let last = saved.pallet_ranges().last().map_or(0, |pallet| pallet.end);
        for feed_name in FEEDS {
            for from in [last.saturating_sub(50), last + 3] {
                let resumed = GzipFirstPass::resumed(
                    named(compressed.path()),
                    feed(feed_name, compressed.path()),
                    stored,
                    saved.clone(),
                    &WindowStore::default().unbudgeted(),
                )
                .unwrap();
                assert_eq!(gzip_index_of(resumed.dump()), saved, "{feed_name} from {from}");
                assert_eq!(windows_of(&gzip_index_of(resumed.dump())), windows_of(&saved));
                let rest = scanned(&resumed, from, 5003).await;
                assert_eq!(&rest[..], &payload[from as usize..], "{feed_name} from {from}");
                let built = gzip_index_of(resumed.dump());
                assert_eq!(built, expected, "{feed_name} stopped at {stop}, read from {from}");
                assert_eq!(windows_of(&built), windows_of(&expected), "{feed_name}");
            }
        }
    }
}

/// **A saved index that does not describe the file is refused as such**:
/// one whose last checkpoint lies past the file's end is the error
/// recognition turns into a mismatch, and through [`open`](crate::open) it is
/// one.
#[tokio::test]
async fn a_saved_index_past_the_files_end_is_a_mismatch() {
    let payload = gzip_test_payload();
    let (compressed, _) = gzip_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    let pass = GzipFirstPass::spaced(
        named(compressed.path()),
        Feed::file(compressed.path()).unwrap(),
        stored,
        SPACING,
        &WindowStore::default().unbudgeted(),
    )
    .unwrap();
    pass.read_range(0, payload.len() - 1).await.unwrap();
    let saved = gzip_index_of(pass.dump());

    let (shorter, _) = gzip_indexed(&payload[..payload.len() / 4], SPACING.get());
    let short_size = std::fs::metadata(shorter.path()).unwrap().len();
    let refused = GzipFirstPass::resumed(
        named(shorter.path()),
        Feed::file(shorter.path()).unwrap(),
        short_size,
        saved.clone(),
        &WindowStore::default().unbudgeted(),
    )
    .err()
    .expect("refused");
    assert!(index_refused(&refused), "{refused}");
    let known = KnownCompression::Compressed(CompressionIndex::Gzip(saved.clone()));
    let origin = Origin::local(shorter.path());
    assert!(matches!(
        crate::open(&origin, known, &WindowStore::default().unbudgeted()).await.unwrap(),
        Recognized::Mismatch
    ));

    let known = KnownCompression::Compressed(CompressionIndex::Gzip(saved));
    let Recognized::Source(resumed) =
        crate::open(&Origin::local(compressed.path()), known, &WindowStore::default().unbudgeted())
            .await
            .unwrap()
    else {
        panic!("the file the index was saved from resumes over it");
    };
    let rest = scanned(&*resumed, 0, 1 << 20).await;
    assert_eq!(rest, payload);
}

/// **A file the pass cannot finish is refused where it fails**: one cut
/// short inside its member at the read that meets the cut, one carrying
/// bytes after its last member there too — and the pass does not go on past
/// a failure, though what lies before it is read as it was.
#[tokio::test]
async fn a_damaged_file_is_refused_where_the_pass_meets_it() {
    let payload = gzip_test_payload();
    let (compressed, _) = gzip_indexed(&payload, SPACING.get());
    let bytes = std::fs::read(compressed.path()).unwrap();
    let mut trailing = bytes.clone();
    trailing.extend_from_slice(b"not gzip");
    for (what, damaged) in [("cut short", bytes[..bytes.len() - 20].to_vec()), ("run on", trailing)]
    {
        let (file, _source) = source_of(&damaged);
        let stored = damaged.len() as u64;
        let pass = GzipFirstPass::spaced(
            named(file.path()),
            Feed::file(file.path()).unwrap(),
            stored,
            SPACING,
            &WindowStore::default().unbudgeted(),
        )
        .unwrap();
        let read = pass.read_at_most(0, payload.len() + 1).await;
        assert!(read.is_err(), "{what}: {read:?}");
        let end = payload.len() as u64;
        assert!(pass.read_at_most(end, 10).await.is_err(), "{what}: the pass stopped there");
        assert_eq!(pass.read_at_most(0, 10).await.unwrap()[..], payload[..10], "{what}");
    }
}

/// Reaches small enough that the test payload is a dozen of them, the shipped
/// lead's. Its member as [`gzip_compress`] writes it ends a deflate block
/// only every few reaches; [`flushed_indexed`]'s ends several in each.
const REACHES: Reaches = Reaches {
    bytes: NonZeroU64::new(8 * 1024).unwrap(),
    limit: 256 * 1024,
    lead: Reaches::SHIPPED.lead,
};

/// A parallelism of `jobs` workers whose budget affords every one of them.
fn lifted(jobs: usize) -> Parallelism {
    Parallelism::workers(jobs, 64 * REACHES.task_bytes())
}

/// How many reaches' decodes `pass`'s frontier has taken from a task so far.
fn taken(pass: &GzipFirstPass) -> u64 {
    pass.lock().frontier().map_or(0, |frontier| frontier.taken())
}

/// **A pass inflates ahead on the workers its parallelism affords and builds
/// the serial pass's index, on either feed**: under each count the plaintext
/// whole and the index and windows `pgdt_gzip_seek`'s forward pass builds. A pulled
/// pass recommends what it can use, the cores it was given and no more than
/// the physical ones among them (`docs/design/decisions.md`, "D2"); a
/// fetched one one worker, its tasks running only under a count stated for
/// it.
#[tokio::test]
async fn a_pass_inflates_ahead_on_either_feed_and_builds_the_serial_index() {
    let payload = gzip_test_payload();
    let (compressed, expected) = gzip_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    assert!(REACHES.count(stored) > 8, "{stored} bytes");
    let cores = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
    let cores = crate::cores::physical_cores().map_or(cores, |physical| cores.min(physical));
    for feed_name in FEEDS {
        for jobs in [1, 2, 4, 8] {
            let what = format!("{feed_name} at {jobs}");
            let pass = GzipFirstPass::cut(
                named(compressed.path()),
                feed(feed_name, compressed.path()),
                stored,
                SPACING,
                REACHES,
                &WindowStore::default().unbudgeted(),
            )
            .unwrap();
            let recommended = match feed_name {
                "pulled" => cores.min(REACHES.count(stored) as usize),
                _ => 1,
            };
            assert_eq!(
                pass.default_workers(crate::RowWork::Passed),
                Recommendation::Workers(recommended),
                "{what}"
            );
            read_under(&pass, lifted(jobs));
            assert_eq!(pass.ahead_tasks(), jobs - 1, "{what}");

            let most = scanned(&pass, 0, 7919).await;
            assert_eq!(most, payload, "{what}");
            let built = gzip_index_of(pass.dump());
            assert_eq!(built, expected, "{what}");
            assert_eq!(windows_of(&built), windows_of(&expected), "{what}");
        }
    }
}

/// **Passes running over one owner divide the tasks its runs afford ahead**
/// (`docs/design/decisions.md`, "D333"): each alone takes all of them, and
/// again once the other has met its end; never fewer than none.
#[tokio::test]
async fn passes_over_one_owner_divide_the_tasks_ahead() {
    let payload = gzip_test_payload();
    let compressed = gzip_compress(&payload);
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    let owner = bare_holdings();
    let pass = || {
        let stream = Arc::new(crate::source::local::DumpFile::open(compressed.path()).unwrap());
        let feed = Feed::Pulled { stream, owner: owner.clone() };
        let store = WindowStore::default();
        GzipFirstPass::cut(named(compressed.path()), feed, stored, SPACING, REACHES, &store)
            .unwrap()
    };
    let first = pass();
    read_under(&first, lifted(8));
    assert_eq!(first.ahead_tasks(), 7);
    let second = pass();
    assert_eq!((first.ahead_tasks(), second.ahead_tasks()), (3, 3));
    let rest: Vec<GzipFirstPass> = (0..7).map(|_| pass()).collect();
    assert_eq!(first.ahead_tasks(), 0, "more passes than workers");
    drop(rest);
    assert_eq!(scanned(&second, 0, 1 << 20).await, payload);
    assert_eq!(first.ahead_tasks(), 7, "the other is over, its source held");
}

/// **A pass runs the tasks its share of the budget holds**, billed what each
/// holds and what the frontier takes of theirs beside: in its reader's read, one
/// for each worker but its own, and ahead of its readers, one fewer
/// (`docs/design/decisions.md`, "D344", "D346").
#[test]
fn a_pass_runs_the_tasks_its_share_of_the_budget_holds() {
    let compressed = gzip_compress(&gzip_test_payload());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    let (chunk, owner) = (64 << 10, bare_holdings());
    let pass = || {
        let stream = Arc::new(crate::source::local::DumpFile::open(compressed.path()).unwrap());
        let feed = Feed::Pulled { stream, owner: owner.clone() };
        let store = WindowStore::default();
        GzipFirstPass::cut(named(compressed.path()), feed, stored, SPACING, REACHES, &store)
            .unwrap()
    };
    let (first, second) = (pass(), pass());
    owner.set_read_size(chunk);
    let bill = |work| first.default_worker_memory(chunk, work).unwrap();
    let (passed, recorded) = (bill(crate::RowWork::Passed), bill(crate::RowWork::Recorded));
    let tasks = |count| REACHES.taking_bytes() + count * REACHES.task_bytes();
    assert_eq!(passed.at(4) - passed.at(1), 3 * chunk as u64 + tasks(3));

    let under = |jobs, budget| heard(ReadingRun::new(Parallelism::workers(jobs, budget)), &first);
    for (short, count) in [(0, 3), (1, 2)] {
        let _run = under(16, 2 * (passed.at(4) - short));
        assert_eq!((first.ahead_tasks(), second.ahead_tasks()), (count, count), "{short} short");
        assert_eq!(first.runs_ahead(), None, "no reader scans");
    }
    drop(second);
    let _run = under(8, recorded.at(4));
    let _scanning = owner.scanning();
    assert_eq!(first.runs_ahead(), Some(2));
}

/// `path` read through a transport recording every range asked of it.
struct Recording {
    inner: Arc<dyn ByteRangeSource>,
    asked: Mutex<Vec<(u64, usize)>>,
}

impl Recording {
    fn over(path: &std::path::Path) -> (Arc<Recording>, OwnedSource) {
        let file = OwnedSource::from(LocalFileSource::open(path).unwrap());
        file.wrapped(|inner| Recording { inner, asked: Mutex::default() })
    }

    /// Every range asked for, in file order.
    fn asked(&self) -> Vec<(u64, usize)> {
        let mut asked = self.asked.lock().unwrap().clone();
        asked.sort_unstable();
        asked
    }
}

impl ByteRangeSource for Recording {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        self.asked.lock().unwrap().push((offset, len));
        self.inner.read_range(offset, len)
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        self.inner.extent()
    }
}

/// **A fetched pass downloads the object once, whatever runs ahead**: at
/// each count every compressed byte is asked of the transport exactly once,
/// the ranges tiling the object.
#[tokio::test]
async fn a_fetched_pass_downloads_the_object_once_with_tasks_ahead() {
    let payload = gzip_test_payload();
    let (compressed, expected) = gzip_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    for jobs in [1, 2, 4, 8] {
        let (raw, transport) = Recording::over(compressed.path());
        let pass = GzipFirstPass::cut(
            named(compressed.path()),
            Feed::Fetched(transport),
            stored,
            SPACING,
            REACHES,
            &WindowStore::default().unbudgeted(),
        )
        .unwrap();
        read_under(&pass, lifted(jobs));
        let most = payload.len() * 3 / 4;
        let mut got = pass.read_range(0, most).await.unwrap().to_vec();
        got.extend_from_slice(&scanned(&pass, most as u64, 7919).await);
        assert_eq!(got, payload, "at {jobs}");
        assert_eq!(gzip_index_of(pass.dump()), expected, "at {jobs}");

        let mut next = 0;
        for (offset, len) in raw.asked() {
            assert_eq!(offset, next, "at {jobs}: {:?}", raw.asked());
            next += len as u64;
        }
        assert_eq!(next, stored, "at {jobs}: the object, once");
    }
}

/// The test payload as one gzip member flushed every 8 KiB of plaintext, so
/// its deflate blocks end several times a [`REACHES`] reach whatever backend
/// `flate2` is built over, and its complete index at [`SPACING`].
fn flushed_indexed(payload: &[u8]) -> (tempfile::NamedTempFile, GzipIndex) {
    use std::io::Write as _;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    for piece in payload.chunks(8 * 1024) {
        encoder.write_all(piece).unwrap();
        encoder.flush().unwrap();
    }
    let bytes = encoder.finish().unwrap();
    let (file, _) = source_of(&bytes);
    let index = crate::source::gzip_indexed_in_memory(&bytes, SPACING.get());
    (file, index)
}

/// How long a test waits for a task ahead to land before failing: far past
/// what decoding one reach of the test payload takes on a loaded machine.
const LANDING_BOUND: std::time::Duration = std::time::Duration::from_secs(60);

/// A read short of any reach's plaintext, so no read carries the frontier
/// across a whole reach.
const STEP: usize = 1024;

/// Read `pass` on from `got.len()` a [`STEP`] at a time, letting every task
/// it hands out land between reads, until it holds a decode ahead of its
/// frontier: whether it does before the end. A wait for a landing is bounded
/// by [`LANDING_BOUND`].
async fn read_until_a_decode_is_ready(pass: &GzipFirstPass, got: &mut Vec<u8>, end: usize) -> bool {
    while got.len() < end {
        let len = STEP.min(end - got.len());
        got.extend_from_slice(&pass.read_range(got.len() as u64, len).await.unwrap());
        loop {
            let (ready, running) =
                pass.lock().frontier().map_or((0, 0), |frontier| frontier.settle());
            if ready > 0 {
                return true;
            }
            if running == 0 {
                break;
            }
            tokio::time::timeout(LANDING_BOUND, pass.landed().notified())
                .await
                .expect("a task ahead lands within the bound");
        }
    }
    false
}

/// **The frontier takes the reaches its tasks decoded**, on either feed at
/// every count above one, over a member ending several blocks a reach: read a
/// step at a time, every task let land between steps, until a decode is held
/// ahead of the frontier, then read on — at a read size that ends nowhere in
/// particular and at one wider than a reach's plaintext — and that reach is
/// taken. Sequenced rather than raced: whether a decode lands before the
/// frontier comes to it is otherwise the scheduler's
/// (`docs/design/decisions.md`, "D73").
#[tokio::test]
async fn a_lifted_frontier_takes_the_reaches_its_tasks_decoded() {
    let payload = gzip_test_payload();
    let (compressed, expected) = flushed_indexed(&payload);
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    for feed_name in FEEDS {
        for jobs in [2, 4, 8] {
            for read in [4099, 1 << 20] {
                let what = format!("{feed_name} at {jobs}, reads of {read}");
                let pass = GzipFirstPass::cut(
                    named(compressed.path()),
                    feed(feed_name, compressed.path()),
                    stored,
                    SPACING,
                    REACHES,
                    &WindowStore::default().unbudgeted(),
                )
                .unwrap();
                read_under(&pass, lifted(jobs));
                let (mut got, most) = (Vec::new(), payload.len() * 3 / 4);
                let ready = read_until_a_decode_is_ready(&pass, &mut got, most).await;
                assert!(ready, "{what}: no decode landed ahead of the frontier");
                while got.len() < most {
                    let len = read.min(most - got.len());
                    got.extend_from_slice(&pass.read_range(got.len() as u64, len).await.unwrap());
                }
                // Before the end, where the pass hands over and its frontier goes.
                assert!(taken(&pass) > 0, "{what}: every reach decoded by the frontier");
                got.extend_from_slice(&scanned(&pass, most as u64, read).await);
                assert_eq!(got, payload, "{what}");
                assert_eq!(gzip_index_of(pass.dump()), expected, "{what}");
            }
        }
    }
}

/// **A pass resumed with tasks ahead builds the uninterrupted index**, from
/// the index a pass interrupted with tasks ahead saved, inside the member and
/// at its start, on either feed.
#[tokio::test]
async fn a_lifted_pass_resumes_into_the_uninterrupted_index() {
    let payload = gzip_test_payload();
    let (compressed, expected) = gzip_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    for feed_name in FEEDS {
        for stop in [payload.len() / 2, 100] {
            let what = format!("{feed_name}, stopped at {stop}");
            let interrupted = GzipFirstPass::cut(
                named(compressed.path()),
                feed(feed_name, compressed.path()),
                stored,
                SPACING,
                REACHES,
                &WindowStore::default().unbudgeted(),
            )
            .unwrap();
            read_under(&interrupted, lifted(4));
            interrupted.read_range(0, stop).await.unwrap();
            let saved = gzip_index_of(interrupted.dump());
            let resumed = GzipFirstPass::resumed_cut(
                named(compressed.path()),
                feed(feed_name, compressed.path()),
                stored,
                saved,
                REACHES,
                &WindowStore::default().unbudgeted(),
            )
            .unwrap();
            read_under(&resumed, lifted(4));
            let rest = scanned(&resumed, 0, 6007).await;
            assert_eq!(rest, payload, "{what}");
            let built = gzip_index_of(resumed.dump());
            assert_eq!(built, expected, "{what}");
            assert_eq!(windows_of(&built), windows_of(&expected), "{what}");
        }
    }
}

/// **Damage is refused with tasks ahead as without**: a file cut short
/// inside its member fails the read that meets the cut, whichever decoded
/// the reaches before it, on either feed.
#[tokio::test]
async fn a_damaged_file_is_refused_with_tasks_ahead() {
    let payload = gzip_test_payload();
    let (compressed, _) = gzip_indexed(&payload, SPACING.get());
    let bytes = std::fs::read(compressed.path()).unwrap();
    let damaged = bytes[..bytes.len() - 20].to_vec();
    let (file, _source) = source_of(&damaged);
    for feed_name in FEEDS {
        let pass = GzipFirstPass::cut(
            named(file.path()),
            feed(feed_name, file.path()),
            damaged.len() as u64,
            SPACING,
            REACHES,
            &WindowStore::default().unbudgeted(),
        )
        .unwrap();
        read_under(&pass, lifted(4));
        assert!(pass.read_at_most(0, payload.len() + 1).await.is_err(), "{feed_name}");
    }
}

/// **A wait never rests on a thread the runtime has yet to give**: on a runtime
/// of one blocking thread, which the frontier's step holds, every task handed
/// out during a read queues behind it, and behind the thread a pulled frontier
/// keeps between reads (`docs/design/decisions.md`, "D126"). So one read, a
/// step into the first reach, is let land its speculations once that thread is
/// retired, nothing anchored behind them; the next, wider than the reaches they
/// guessed, anchors at the first guess and comes to the decodes it then hands
/// out with none started, a pulled frontier running each it waits for itself.
/// Both feeds reach the end with the serial pass's index. **A fetched
/// frontier's wait is not asserted here**: it steps a
/// piece at a time, going back to the runtime for each, where the decode's own
/// pieces run first, so only a race between threads makes it stand at a decode
/// still running.
#[test]
fn a_frontier_waits_for_a_task_that_nothing_has_started_on_either_feed() {
    // No lead: the guesses the first read lets land are of the first reaches,
    // whose block starts are the chain the wide read anchors. Each reach holds
    // one, so none of those guesses finds nothing and pauses the rest
    // (`docs/design/decisions.md`, "D125").
    let reaches = Reaches { lead: 0, bytes: NonZeroU64::new(64 * 1024).unwrap(), ..REACHES };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_time()
        .build()
        .unwrap();
    let payload: Vec<u8> = (0..10).flat_map(|_| gzip_test_payload()).collect();
    let (compressed, expected) = gzip_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    for feed_name in FEEDS {
        runtime.block_on(async {
            let pass = GzipFirstPass::cut(
                named(compressed.path()),
                feed(feed_name, compressed.path()),
                stored,
                SPACING,
                reaches,
                &WindowStore::default().unbudgeted(),
            )
            .unwrap();
            read_under(&pass, lifted(4));
            let mut got = pass.read_range(0, STEP).await.unwrap().to_vec();
            pass.kept().retire();
            loop {
                let (ready, running) =
                    pass.lock().frontier().map_or((0, 0), |frontier| frontier.settle());
                assert_eq!(ready, 0, "{feed_name}: a decode before the frontier anchored");
                if running == 0 {
                    break;
                }
                tokio::time::timeout(LANDING_BOUND, pass.landed().notified())
                    .await
                    .expect("a task ahead lands within the bound");
            }
            let wide = payload.len() / 2;
            got.extend_from_slice(&pass.read_range(STEP as u64, wide).await.unwrap());
            let (waits, ran_here) = pass.lock().frontier().unwrap().waits();
            if feed_name == "pulled" {
                assert!(waits > 0, "{feed_name}: the frontier waited for no decode");
                assert_eq!(ran_here, waits, "{feed_name}: a wait for a decode started");
            }
            got.extend_from_slice(&scanned(&pass, got.len() as u64, 1 << 20).await);
            assert!(got == payload, "{feed_name}");
            assert_eq!(gzip_index_of(pass.dump()), expected, "{feed_name}");
        });
    }
}

/// Reaches a few BGZF members long, as the shipped reach is many: the frontier
/// then stands at a member start within each reach, passing the guesses it
/// holds as it goes, where in a reach shorter than a member it holds them for
/// reaches at a time.
const BGZF_REACHES: Reaches = Reaches {
    bytes: NonZeroU64::new(64 * 1024).unwrap(),
    limit: 1024 * 1024,
    lead: Reaches::SHIPPED.lead,
};

/// **A fetched BGZF file inflates ahead over one download**, each reach ahead
/// of the frontier read off its members' headers (`pgdt_gzip_seek`'s
/// `a_bgzf_reach_is_read_off_its_members_headers`): at every count above one the frontier takes a reach its tasks decoded —
/// sequenced as [`a_lifted_frontier_takes_the_reaches_its_tasks_decoded`] is —
/// the pass builds the index a forward pass builds, which is the walk's
/// (`docs/design/decisions.md`, "D116"), and every compressed byte is asked of
/// the transport exactly once.
#[tokio::test]
async fn a_fetched_bgzf_file_inflates_ahead_over_one_download() {
    let payload = gzip_test_payload().repeat(12);
    let file = bgzf_compress(&payload);
    let bytes = std::fs::read(file.path()).unwrap();
    let expected = crate::source::gzip_indexed_in_memory(&bytes, SPACING.get());
    let stored = bytes.len() as u64;
    assert!(BGZF_REACHES.count(stored) > 8, "{stored} bytes");
    for jobs in [2, 4, 8] {
        let (raw, transport) = Recording::over(file.path());
        let pass = GzipFirstPass::cut(
            named(file.path()),
            Feed::Fetched(transport),
            stored,
            SPACING,
            BGZF_REACHES,
            &WindowStore::default().unbudgeted(),
        )
        .unwrap();
        read_under(&pass, Parallelism::workers(jobs, 64 * BGZF_REACHES.task_bytes()));
        let (mut got, most) = (Vec::new(), payload.len() * 3 / 4);
        let ready = read_until_a_decode_is_ready(&pass, &mut got, most).await;
        assert!(ready, "at {jobs}: no decode landed ahead of the frontier");
        while got.len() < most {
            let len = 4099.min(most - got.len());
            got.extend_from_slice(&pass.read_range(got.len() as u64, len).await.unwrap());
        }
        assert!(taken(&pass) > 0, "at {jobs}: every reach decoded by the frontier");
        got.extend_from_slice(&scanned(&pass, most as u64, 4099).await);
        assert!(got == payload, "at {jobs}");
        assert_eq!(gzip_index_of(pass.dump()), expected, "at {jobs}");

        let mut next = 0;
        for (offset, len) in raw.asked() {
            assert_eq!(offset, next, "at {jobs}: {:?}", raw.asked());
            next += len as u64;
        }
        assert_eq!(next, stored, "at {jobs}: the object, once");
    }
}

/// `read` read forward from `from` to its end in `chunk`-byte reads by its
/// open-end read, on the calling thread.
fn scanned_blocking(read: &dyn BlockingRead, from: u64, chunk: usize) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let more = read.read_at_most(from + out.len() as u64, chunk).unwrap();
        out.extend_from_slice(&more);
        if more.len() < chunk {
            return out;
        }
    }
}

/// Every thread a pulled read's job has run on in `pass`.
fn served_on(pass: &GzipFirstPass) -> HashSet<std::thread::ThreadId> {
    pass.served_on()
}

/// **A local pass's synchronous read is its frontier's job run on the calling
/// thread, from its first read, and the indexed source's once it has handed
/// over** (`docs/design/decisions.md`, "D126", "D280"): read to the end by its
/// open-end read on a thread no runtime owns, serially and with tasks run
/// ahead, every job runs there, the plaintext whole and the index the serial
/// pass builds; past the end it answers what the async read answers, empty
/// open-ended and a range running past it refused, and no read after the
/// hand-over is a job of the pass's.
#[tokio::test]
async fn a_local_pass_reads_on_the_calling_thread_until_it_hands_over() {
    let payload = gzip_test_payload();
    let (compressed, expected) = gzip_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    let end = payload.len() as u64;
    for jobs in [1, 4] {
        let pass = GzipFirstPass::cut(
            named(compressed.path()),
            feed("pulled", compressed.path()),
            stored,
            SPACING,
            REACHES,
            &WindowStore::default().unbudgeted(),
        )
        .unwrap();
        read_under(&pass, lifted(jobs));
        assert_eq!(pass.ahead_tasks(), jobs - 1, "at {jobs}");
        let read = pass.blocking_read().expect("a local pass gives one before its first read");
        let (reader, got, after) = std::thread::spawn(move || {
            let got = scanned_blocking(&*read, 0, 7919);
            let after = (
                read.read_at_most(end, 10).unwrap(),
                read.read_range(end - 5, 10).unwrap_err(),
                read.read_range(1_000, 5_000).unwrap(),
            );
            (std::thread::current().id(), got, after)
        })
        .join()
        .unwrap();
        assert_eq!(got, payload, "at {jobs}");
        assert_eq!(gzip_index_of(pass.dump()), expected, "at {jobs}");
        assert_eq!(served_on(&pass), HashSet::from([reader]), "at {jobs}: every job, there");
        let (past, refused, behind) = after;
        assert!(past.is_empty(), "at {jobs}");
        let awaited = pass.read_range(end - 5, 10).await.unwrap_err();
        assert_eq!(refused.to_string(), awaited.to_string(), "at {jobs}");
        assert_eq!(&behind[..], &payload[1_000..6_000], "at {jobs}");
    }
}

/// **A local pass's async read is the same body on its kept thread, and a
/// fetched pass declines the synchronous read before the end and after it**
/// (`docs/design/decisions.md`, "D126", "D280"): a local pass read half by
/// its async read and the rest by its synchronous read runs its jobs on two
/// threads, the kept one and the caller's, over one pass, the plaintext whole.
#[tokio::test]
async fn a_pass_shares_its_frontier_between_its_reads_and_a_fetched_one_declines() {
    let payload = gzip_test_payload();
    let compressed = gzip_compress(&payload);
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    let half = payload.len() / 2;
    for feed_name in FEEDS {
        let pass = GzipFirstPass::spaced(
            named(compressed.path()),
            feed(feed_name, compressed.path()),
            stored,
            SPACING,
            &WindowStore::default().unbudgeted(),
        )
        .unwrap();
        let mut got = pass.read_range(0, half).await.unwrap().to_vec();
        let Some(read) = pass.blocking_read() else {
            assert_eq!(feed_name, "fetched", "a local pass gives one");
            got.extend_from_slice(&scanned(&pass, half as u64, 7919).await);
            assert_eq!(got, payload, "{feed_name}");
            assert!(pass.blocking_read().is_none(), "{feed_name}: handed over");
            continue;
        };
        let (reader, rest) = std::thread::spawn(move || {
            (std::thread::current().id(), scanned_blocking(&*read, half as u64, 7919))
        })
        .join()
        .unwrap();
        got.extend_from_slice(&rest);
        assert_eq!(got, payload, "{feed_name}");
        let threads = served_on(&pass);
        assert!(threads.len() == 2 && threads.contains(&reader), "{feed_name}: {threads:?}");
    }
}
