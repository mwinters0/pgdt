use crate::source::compressed::index_refused;
use crate::source::compressed::window::HeldWindows;
use crate::source::compressed::zstd::held::indexed_in_memory;
use crate::test_support::*;
use crate::{
    BuiltOver, ByteRangeSource, CompressionIndex, Extent, KnownCompression, LocalFileSource,
    OpenedDump, Origin, Recognized, Recommendation, WindowStore,
};
use std::num::NonZeroU64;
use std::path::Path;

use super::*;

/// The spacing the tests place checkpoints at: a dozen pallets over the
/// payload, each a few of its 128 KiB blocks.
const SPACING: NonZeroU64 = NonZeroU64::new(200 * 1024).unwrap();

/// The window [`zstd_frame`]'s frames declare: level 3's, its size unknown.
const WINDOW: u64 = 2 << 20;

/// The two feeds a pass reads through: the file pulled from, and the same
/// file fetched through a transport.
const FEEDS: [&str; 2] = ["pulled", "fetched"];

/// A feed over `path` of the kind `name` names.
fn feed(name: &str, path: &Path) -> Feed {
    match name {
        "pulled" => Feed::file(path).unwrap(),
        _ => Feed::Fetched(LocalFileSource::open(path).unwrap().into()),
    }
}

/// What a pass over `path` names it by.
fn named(path: &Path) -> Named {
    Origin::local(path).to_string().into()
}

/// A pass over `path` from its start on the feed `feed_name` names, at the
/// tests' spacing, keeping windows in the temp directory.
fn spaced(feed_name: &str, path: &Path) -> ZstdFirstPass {
    let stored = std::fs::metadata(path).unwrap().len();
    let feed = feed(feed_name, path);
    ZstdFirstPass::spaced(
        named(path),
        feed,
        Some(stored),
        pgdt_zstd_seek::Spacing::uniform(SPACING),
        WINDOW,
        None,
        &WindowStore::default().unbudgeted(),
    )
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

/// The probed bytes of a file `bytes` holds, opening with its frame.
fn head(bytes: &[u8]) -> FrameHead<'_> {
    FrameHead { leading: &bytes[..bytes.len().min(32)], behind: &[], behind_at: 0 }
}

/// `source`'s zstd index.
fn zstd_index_of(dump: &OpenedDump) -> ZstdIndex {
    match dump.compression_index() {
        Some(CompressionIndex::Zstd(index)) => index,
        other => panic!("a zstd first pass answers a zstd index, not {other:?}"),
    }
}

/// Every window `index` holds, read through its provider.
fn windows_of(index: &ZstdIndex) -> Vec<Vec<u8>> {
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
/// exact from it, one worker recommended to a run passing its rows by and a ceiling to
/// one gathering them off a local file, and the complete index, every
/// checkpoint's window read through the provider beside it, equal to
/// `pgdt_zstd_seek`'s own pass's.
#[tokio::test]
async fn a_first_pass_reads_the_file_and_builds_its_index() {
    let payload = zstd_test_payload();
    let (compressed, _) = zstd_indexed(&payload, SPACING.get());
    let file = std::fs::read(compressed.path()).unwrap();
    let expected = indexed_in_memory(&file, SPACING.get(), SPACING.get());
    for feed_name in FEEDS {
        let pass = spaced(feed_name, compressed.path());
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
        assert!(half[..] == payload[..payload.len() / 2], "{feed_name}");
        let Extent::Open { at_least } = pass.extent().await.unwrap() else {
            panic!("{feed_name}: the end is not known halfway");
        };
        assert_eq!(at_least, payload.len() as u64 / 2, "{feed_name}");
        let partial = zstd_index_of(pass.dump());
        assert!(!partial.is_complete() && partial.pallet_count() >= 1, "{feed_name}");

        let rest = scanned(&pass, half.len() as u64, 7919).await;
        assert!(rest[..] == payload[half.len()..], "{feed_name}");
        assert_eq!(pass.extent().await.unwrap(), Extent::Exact(payload.len() as u64));
        let built = zstd_index_of(pass.dump());
        assert_eq!(built, expected, "{feed_name}");
        assert_eq!(windows_of(&built), windows_of(&expected), "{feed_name}");
        pass.complete_reads().await.unwrap();
    }
}

/// **A read behind the frontier is the plaintext, from a closed pallet's own
/// decode or the open pallet's forward one**: reads landing in pallets the
/// frontier has closed, back and forth, decode each from its checkpoint and
/// leave it compared; one inside the pallet the frontier stands in resumes
/// there; and the frontier goes on from where it stood, building the same
/// index.
#[tokio::test]
async fn reads_behind_the_frontier_are_the_plaintext() {
    let payload = zstd_test_payload();
    let (compressed, expected) = zstd_indexed(&payload, SPACING.get());
    for feed_name in FEEDS {
        let pass = spaced(feed_name, compressed.path());
        let ahead = payload.len() * 3 / 5;
        pass.read_range(0, ahead).await.unwrap();
        let partial = zstd_index_of(pass.dump());
        let open = partial.pallet_ranges().last().unwrap().end;
        assert!(open < ahead as u64, "{feed_name}: the frontier has closed some pallets");
        for at in [10_000u64, open - 50_000, 300_000, open + 10, open - 5, 1] {
            let got = pass.read_range(at, 20_000).await.unwrap();
            let at = at as usize;
            assert!(got[..] == payload[at..at + 20_000], "{feed_name}: at {at}");
            // The decode kept is the one the read ended in.
            let closed = at as u64 + 20_000 <= open;
            let kept = pass.lock().behind_is_closed();
            assert_eq!(kept, Some(closed), "{feed_name}: at {at}");
        }
        pass.complete_reads().await.unwrap();
        assert_eq!(pass.lock().behind_is_closed(), None, "{feed_name}: left on completion");
        let rest = scanned(&pass, ahead as u64, 1 << 20).await;
        assert!(rest[..] == payload[ahead..], "{feed_name}");
        assert_eq!(zstd_index_of(pass.dump()), expected, "{feed_name}");
    }
}

/// **A read begun behind the frontier that meets the file's end completes
/// the index**, on both feeds: the decode behind serves it to where the
/// frontier stands and the frontier the rest, so the pass hands over, its
/// extent exact and its index the one a forward pass builds.
#[tokio::test]
async fn a_read_from_behind_the_frontier_meeting_the_end_completes_the_index() {
    let payload = zstd_test_payload();
    let (compressed, expected) = zstd_indexed(&payload, SPACING.get());
    for feed_name in FEEDS {
        let pass = spaced(feed_name, compressed.path());
        let ahead = payload.len() / 2;
        pass.read_range(0, ahead).await.unwrap();
        let from = ahead / 3;
        let read = pass.read_at_most(from as u64, payload.len()).await.unwrap();
        assert!(read[..] == payload[from..], "{feed_name}");
        let exact = Extent::Exact(payload.len() as u64);
        assert_eq!(pass.extent().await.unwrap(), exact, "{feed_name}");
        assert_eq!(zstd_index_of(pass.dump()), expected, "{feed_name}");
        pass.complete_reads().await.unwrap();
    }
}

/// **An instrumented pass begins each decode behind its frontier holding
/// none**, the decode it leaves dropped first (`Sizing::pass_bytes`): the
/// first read behind begins one, a read moving to another closed pallet
/// begins one, and that read's decode run on past its pallet's end into the
/// open one begins the open pallet's, three begun and none holding another,
/// the last a crossing. Counted as differences, the reading being the
/// process's.
#[cfg(feature = "introspect")]
#[tokio::test]
async fn an_instrumented_pass_begins_each_decode_behind_its_frontier_holding_none() {
    use pgdt_core::instrument::behind_reading;
    let payload = zstd_test_payload();
    let (compressed, _) = zstd_indexed(&payload, SPACING.get());
    let pass = spaced("pulled", compressed.path());
    pass.read_range(0, payload.len() * 3 / 5).await.unwrap();
    let open = zstd_index_of(pass.dump()).pallet_ranges().last().unwrap().end;
    let before = behind_reading();
    for (at, len) in [(10_000u64, 20_000), (open - 50_000, 20_000), (open - 5, 20_000)] {
        let got = pass.read_range(at, len).await.unwrap();
        assert!(got[..] == payload[at as usize..at as usize + len], "at {at}");
    }
    let after = behind_reading();
    pass.complete_reads().await.unwrap();
    assert_eq!(after.holding, before.holding, "{before:?} then {after:?}");
    assert!(after.begun >= before.begun + 3, "{before:?} then {after:?}");
    assert!(after.crossed > before.crossed, "{before:?} then {after:?}");
}

/// **A pass resumed from the index an interrupted one saved builds the index
/// an uninterrupted one builds**, on both feeds, reading what lies before its
/// checkpoint through the saved index's windows and what lies after through
/// its own; an index whose last checkpoint lies past the file is refused as
/// not describing it, which `open` turns into a mismatch.
#[tokio::test]
async fn a_resumed_pass_builds_the_index_an_uninterrupted_one_builds() {
    let payload = zstd_test_payload();
    let (compressed, expected) = zstd_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    let interrupted = spaced("pulled", compressed.path());
    interrupted.read_range(0, payload.len() / 2).await.unwrap();
    let saved = zstd_index_of(interrupted.dump());
    let resumed_at = saved.pallet_ranges().last().unwrap().end;
    assert!(resumed_at > 0, "the interrupted pass placed checkpoints");
    for feed_name in FEEDS {
        let bytes = std::fs::read(compressed.path()).unwrap();
        let pass = ZstdFirstPass::resumed(
            named(compressed.path()),
            feed(feed_name, compressed.path()),
            stored,
            saved.clone(),
            head(&bytes),
            None,
            &WindowStore::default().unbudgeted(),
        )
        .unwrap();
        assert_eq!(
            pass.extent().await.unwrap(),
            Extent::Open { at_least: resumed_at },
            "{feed_name}"
        );
        let rest = scanned(&pass, resumed_at, 7919).await;
        assert!(rest[..] == payload[resumed_at as usize..], "{feed_name}");
        let built = zstd_index_of(pass.dump());
        assert_eq!(built, expected, "{feed_name}");
        assert_eq!(windows_of(&built), windows_of(&expected), "{feed_name}");
        let early = pass.read_range(1000, 500).await.unwrap();
        assert!(early[..] == payload[1000..1500], "{feed_name}");
    }

    let (shorter, _) = zstd_indexed(&payload[..payload.len() / 4], SPACING.get());
    let short = std::fs::metadata(shorter.path()).unwrap().len();
    let feed = Feed::file(shorter.path()).unwrap();
    let bytes = std::fs::read(shorter.path()).unwrap();
    let error = ZstdFirstPass::resumed(
        named(shorter.path()),
        feed,
        short,
        saved.clone(),
        head(&bytes),
        None,
        &WindowStore::nameless_in("").unbudgeted(),
    )
    .err()
    .expect("refused");
    assert!(index_refused(&error), "{error}");
    let known = KnownCompression::Compressed(CompressionIndex::Zstd(saved));
    let origin = Origin::local(shorter.path());
    let opened = crate::open(&origin, known, &WindowStore::default().unbudgeted()).await.unwrap();
    assert!(matches!(opened, Recognized::Mismatch));
}

/// **An index whose last window no decode loads is refused as not describing
/// the file**, which `open` turns into a mismatch, whichever byte of the entropy
/// it carries is wrong and whatever then refuses it: the encoding, a table's
/// description, a repeat offset, or libzstd.
#[tokio::test]
async fn a_window_no_decode_loads_is_refused_as_not_the_file_s() {
    use pgdt_zstd_seek::Error as Refused;
    let payload = zstd_test_payload();
    let (compressed, _) = zstd_indexed(&payload, SPACING.get());
    let interrupted = spaced("pulled", compressed.path());
    interrupted.read_range(0, payload.len() / 2).await.unwrap();
    let saved = zstd_index_of(interrupted.dump());
    let windows = windows_of(&saved);
    let window = windows.last().unwrap();
    let pgdt_zstd_seek::Start::Block { entropy, .. } =
        saved.index.checkpoints().last().unwrap().start
    else {
        panic!("the pass stopped inside its frame")
    };
    let resumed = |window: &[u8]| pgdt_zstd_seek::Forward::resume(&saved.index, window).err();
    assert_eq!(resumed(window), None, "as saved");

    let mut seen = [false; 4];
    for at in 0..usize::from(entropy) {
        for byte in [0, window[at] ^ 1, window[at] ^ 0x80, 0xFF] {
            let mut window = window.clone();
            window[at] = byte;
            let Some(refused) = resumed(&window) else { continue };
            seen[match refused {
                Refused::InvalidIndex { .. } => 0,
                Refused::Table { .. } => 1,
                Refused::RepeatOffset { .. } => 2,
                Refused::Zstd { .. } => 3,
                other => panic!("byte {at} as {byte}: {other}"),
            }] = true;
            assert!(index_refused(&zstd_error(refused)), "byte {at} as {byte}");
        }
    }
    assert_eq!(seen, [true; 4], "each refusal met");

    let mut windows = windows.clone();
    windows.last_mut().unwrap()[..4].fill(0);
    let unloadable = saved.with_windows(std::sync::Arc::new(HeldWindows(windows)));
    let known = KnownCompression::Compressed(CompressionIndex::Zstd(unloadable));
    let origin = Origin::local(compressed.path());
    let opened = crate::open(&origin, known, &WindowStore::default().unbudgeted()).await.unwrap();
    assert!(matches!(opened, Recognized::Mismatch));
}

/// **The pass holds its windows in a file with no name, made where it is
/// told**: a pass keeping them in a directory of its own leaves nothing there,
/// halfway or at its end, while every window reads back as `pgdt_zstd_seek`'s
/// own pass placed it.
#[tokio::test]
async fn a_first_pass_keeps_its_windows_where_it_is_told() {
    let payload = zstd_test_payload();
    let (compressed, expected) = zstd_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    let dir = tempfile::tempdir().unwrap();
    let left_in = |dir: &Path| std::fs::read_dir(dir).unwrap().count();
    for feed_name in FEEDS {
        let feed = feed(feed_name, compressed.path());
        let pass = ZstdFirstPass::spaced(
            named(compressed.path()),
            feed,
            Some(stored),
            pgdt_zstd_seek::Spacing::uniform(SPACING),
            WINDOW,
            None,
            &WindowStore::nameless_in(dir.path()).unbudgeted(),
        );
        let half = pass.read_range(0, payload.len() / 2).await.unwrap();
        let partial = zstd_index_of(pass.dump());
        assert!(partial.checkpoint_count() > 1, "{feed_name}: windows were placed");
        assert_eq!(windows_of(&partial), windows_of(&expected)[..partial.checkpoint_count()]);
        assert_eq!(left_in(dir.path()), 0, "{feed_name}: the file has no name");
        scanned(&pass, half.len() as u64, 1 << 20).await;
        assert_eq!(windows_of(&zstd_index_of(pass.dump())), windows_of(&expected), "{feed_name}");
        assert_eq!(left_in(dir.path()), 0, "{feed_name}");
    }
}

/// **A pass fails where the file does, and goes no further**: a frame whose
/// content checksum does not match is refused where the frontier reaches its
/// end, a file cut
/// inside its frame at its end, and any read past either names the
/// earlier failure rather than reading on, what lies before it read as it was.
#[tokio::test]
async fn a_pass_fails_where_the_file_does_and_goes_no_further() {
    let payload = zstd_test_payload();
    let mut encoder = zstd::stream::Encoder::new(Vec::new(), 3).unwrap();
    encoder.include_checksum(true).unwrap();
    std::io::Write::write_all(&mut encoder, &payload).unwrap();
    let checked = encoder.finish().unwrap();
    let mut summed = checked.clone();
    let last = summed.len() - 1;
    summed[last] ^= 0x55;
    let cut = zstd_frame(&payload);
    let cut = &cut[..cut.len() - 3];
    for (name, bytes) in [("its checksum", &summed[..]), ("cut short", cut)] {
        let file = written(bytes);
        let pass = spaced("pulled", file.path());
        let some = payload.len() / 3;
        assert_eq!(pass.read_range(0, some).await.unwrap()[..], payload[..some], "{name}");
        let error = pass.read_at_most(some as u64, payload.len()).await.expect_err("refused");
        assert!(error.codec_cause::<pgdt_zstd_seek::Error>().is_some(), "{name}: {error}");
        let Extent::Open { at_least } = pass.extent().await.unwrap() else {
            panic!("{name}: an end nobody met")
        };
        for at in [at_least, payload.len() as u64] {
            let after = pass.read_at_most(at, 10).await.expect_err("no further");
            assert_eq!(after.to_string(), error.to_string(), "{name}");
            assert_eq!(super::super::ends_inside(&after), name == "cut short", "{name}");
        }
        assert_eq!(pass.read_at_most(0, 10).await.unwrap()[..], payload[..10], "{name}");
        let over = pass.read_at_most(at_least - 10, 20).await.expect_err("over it");
        assert_eq!(over.to_string(), error.to_string(), "{name}");
    }
}

/// **A pass is spaced and charged by its first frame's declared window**,
/// read from the header before any block: `pg_dump`'s 2 MiB keeps the
/// shipped spacing, an 8 MiB window spaces checkpoints twelve windows apart,
/// its parcels at the shipped spacing still, and charges its decodes for four
/// windows each, and a frame after it declaring a wider one keeps the first's
/// spacing. A pass resumed over an
/// index is charged the widest window it or the first header states.
#[tokio::test]
async fn a_pass_is_spaced_and_charged_by_its_first_frames_window() {
    let payload = zstd_test_payload();
    let wide = |log: u32, bytes: &[u8]| {
        let mut encoder = zstd::stream::Encoder::new(Vec::new(), 1).unwrap();
        encoder.window_log(log).unwrap();
        std::io::Write::write_all(&mut encoder, bytes).unwrap();
        encoder.finish().unwrap()
    };
    let mut concatenated = wide(23, &payload[..100_000]);
    concatenated.extend(wide(25, &payload[100_000..]));
    let cases = [
        (
            "pg_dump's",
            zstd_frame(&payload),
            crate::source::compressed::CHECKPOINT_SPACING.get(),
            2u64 << 20,
        ),
        ("8 MiB, then 32 MiB", concatenated, 12 * (8 << 20), 8 << 20),
    ];
    let chunk = crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES;
    for (name, bytes, spacing, window) in cases {
        let file = written(&bytes);
        let stored = bytes.len() as u64;
        let feed = Feed::file(file.path()).unwrap();
        let fresh = ZstdFirstPass::fresh(
            named(file.path()),
            feed,
            Some(stored),
            head(&bytes),
            None,
            &WindowStore::nameless_in("").unbudgeted(),
        )
        .unwrap();
        let advice = fresh.partitions(0..payload.len() as u64, chunk, crate::DEFAULT_MEMORY_BUDGET);
        let charged = advice.worker_memory().at(1);
        assert_eq!(charged, sizing(window).pass_bytes, "{name}");
        assert!(charged > 6 * window, "{name}: three windows a decode");
        let read = fresh.read_at_most(0, payload.len() + 1).await.unwrap();
        assert!(read[..] == payload[..], "{name}");
        let built = zstd_index_of(fresh.dump());
        assert_eq!(built.spacing(), spacing, "{name}");
        assert_eq!(
            built.index.spacing().parcel,
            crate::source::compressed::CHECKPOINT_SPACING,
            "{name}: parcels at gzip's"
        );
        assert_eq!(built.frame_count(), if window == 2 << 20 { 1 } else { 2 }, "{name}");
    }

    let small = zstd_frame(&payload);
    let file = written(&small);
    // An index a pass interrupted before its second checkpoint saved.
    let saved = ZstdIndex {
        index: pgdt_zstd_seek::Forward::new(pgdt_zstd_seek::Spacing::uniform(SPACING)).index(),
        windows: None,
        spend: None,
    };
    let feed = Feed::file(file.path()).unwrap();
    let stored = small.len() as u64;
    let resumed = ZstdFirstPass::resumed(
        named(file.path()),
        feed,
        stored,
        saved,
        head(&small),
        None,
        &WindowStore::nameless_in("").unbudgeted(),
    )
    .unwrap();
    let advice = resumed.partitions(0..payload.len() as u64, chunk, crate::DEFAULT_MEMORY_BUDGET);
    let charged = advice.worker_memory().at(1);
    assert_eq!(charged, sizing(2 << 20).pass_bytes, "the header's, the index counting none");
    let read = resumed.read_at_most(0, payload.len() + 1).await.unwrap();
    assert!(read[..] == payload[..], "resumed at the file's start");
}

/// **A pass whose frontier decode one reader's floor cannot hold refuses its
/// run before a pass reads a byte**: a `long` frame's decode, charged off its
/// header, is the decode no floor shrinks, so an allowance a level-3 frame
/// runs under refuses it, naming the least allowance that reads it, which
/// resolves (`docs/design/decisions.md`, "D288").
#[test]
fn a_long_windows_pass_is_refused_under_an_allowance_below_its_decode() {
    use crate::{Allowance, Arrangement, ArrangementRequest};

    let payload = zstd_test_payload();
    let mut long = zstd::stream::Encoder::new(Vec::new(), 3).unwrap();
    long.long_distance_matching(true).unwrap();
    std::io::Write::write_all(&mut long, &payload).unwrap();
    let long = long.finish().unwrap();
    let allowance = Allowance::Stated(600 << 20);
    for (name, bytes, window) in
        [("level 3", zstd_frame(&payload), WINDOW), ("long", long, 128 << 20)]
    {
        let file = written(&bytes);
        let feed = Feed::file(file.path()).unwrap();
        let stored = bytes.len() as u64;
        let pass = ZstdFirstPass::fresh(
            named(file.path()),
            feed,
            Some(stored),
            head(&bytes),
            None,
            &WindowStore::nameless_in("").unbudgeted(),
        )
        .unwrap();
        let request = ArrangementRequest::of(
            &pass,
            crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES,
            crate::RowWork::Recorded,
            None,
        );
        let memory = request.worker_memory.expect("a pass states its charge");
        assert_eq!(memory.decoder(), sizing(window).decoder_bytes, "{name}: the frontier's decode");
        let resolved = Arrangement::resolve(&allowance, request);
        if window == WINDOW {
            assert!(resolved.is_ok(), "{name}: {resolved:?}");
            continue;
        }
        let refused = resolved.unwrap_err();
        let pgdt_core::Error::LineOutgrowsMemory { needs, holding, least, .. } = &refused else {
            panic!("{name}: {refused:?}");
        };
        assert_eq!((*needs, holding), (memory.decoder(), &pgdt_core::Holding::Decoder), "{name}");
        let least = least.expect("an allowance reads it");
        assert!(Arrangement::resolve(&Allowance::Stated(least), request).is_ok(), "{name}");
        assert!(refused.to_string().contains("decode this compressed input"), "{refused}");
    }
}

/// **A later frame wider than the one a pass was charged is refused where the
/// pass reaches its header**, under a run whose floor holds the first frame's
/// decode and not what the wider one adds: the frame before it reads, and the
/// refusal is worded as the arrangement's, the wider frame's whole decode
/// beside what the floor holds before the charged one, naming the least
/// allowance whose floor holds the difference — which reads the file, as a run
/// with no limit does, on either feed (`docs/design/decisions.md`, "D289").
#[tokio::test]
async fn a_later_wider_frame_past_the_runs_floor_is_refused_at_its_header() {
    use crate::{Allowance, Arrangement, ArrangementRequest, Ledger};

    let payload = zstd_test_payload();
    let framed = |log: u32, bytes: &[u8]| {
        let mut encoder = zstd::stream::Encoder::new(Vec::new(), 1).unwrap();
        encoder.window_log(log).unwrap();
        std::io::Write::write_all(&mut encoder, bytes).unwrap();
        encoder.finish().unwrap()
    };
    let mut bytes = framed(23, &payload[..100_000]);
    let at = bytes.len() as u64;
    bytes.extend(framed(25, &payload[100_000..]));
    let window =
        |at: u64| pgdt_zstd_seek::Descriptor::read(&bytes[at as usize..], at).unwrap().window;
    assert_eq!((window(0), window(at)), (8 << 20, 32 << 20), "the frames' declared windows");
    let (charged, decode) = (sizing(8 << 20).decoder_bytes, sizing(32 << 20).decoder_bytes);
    let file = written(&bytes);
    let stored = bytes.len() as u64;
    for name in FEEDS {
        let pass = || {
            let feed = feed(name, file.path());
            ZstdFirstPass::fresh(
                named(file.path()),
                feed,
                Some(stored),
                head(&bytes),
                None,
                &WindowStore::nameless_in("").unbudgeted(),
            )
            .unwrap()
        };
        let request = ArrangementRequest::of(
            &pass(),
            crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES,
            crate::RowWork::Recorded,
            None,
        );
        assert_eq!(request.worker_memory.map(|memory| memory.decoder()), Some(charged), "{name}");
        // The least allowance whose floor holds the first frame's decode.
        let starved = Arrangement::resolve(&Allowance::Stated(1 << 20), request).unwrap_err();
        let pgdt_core::Error::LineOutgrowsMemory { least: Some(least), .. } = starved else {
            panic!("{name}: {starved:?}");
        };
        let tight = Arrangement::resolve(&Allowance::Stated(least), request).unwrap();
        let floor = tight.ledger().floor().expect("a stated allowance carves a floor");
        assert!(floor.holds < decode - charged, "{name}: {floor:?}");

        // Reached by the frontier, and by a decode behind it reading on past
        // it from the open pallet.
        let mut least = None;
        for behind in [false, true] {
            let refusing = pass();
            refusing.hint_floor(tight.ledger().run_floor());
            if behind {
                let first = refusing.read_at_most(0, 50_000).await.unwrap();
                assert!(first[..] == payload[..50_000], "{name}: the narrow frame reads");
            }
            let refused = refusing.read_at_most(0, payload.len() + 1).await.unwrap_err();
            let pgdt_core::Error::LineOutgrowsMemory { offset, needs, holds, holding, .. } =
                &refused
            else {
                panic!("{name}, {behind}: {refused:?}");
            };
            assert_eq!(*holding, pgdt_core::Holding::Decoder, "{name}");
            let said = (offset.offset(), *needs, *holds);
            assert_eq!(said, (at, decode, floor.holds + charged), "{name}, {behind}");
            assert!(refused.to_string().contains("decode this compressed input"), "{refused}");
            let pgdt_core::Error::LineOutgrowsMemory { least: named, .. } = refused else {
                unreachable!()
            };
            least = named;
        }

        let least = least.expect("an allowance reads it");
        let roomy = Arrangement::resolve(&Allowance::Stated(least), request).unwrap();
        assert!(roomy.ledger().floor().unwrap().holds >= decode - charged, "{name}");
        for ledger in [roomy.ledger(), &Ledger::unlimited()] {
            let reading = pass();
            reading.hint_floor(ledger.run_floor());
            let read = reading.read_at_most(0, payload.len() + 1).await.unwrap();
            assert!(read[..] == payload[..], "{name}: {:?}", ledger.floor());
        }
    }
}

/// `bytes`, a seekable file listing each frame's checksum, with entry
/// `entry`'s checksum flipped where `checksum` names one, and entries `swap`
/// and the next listing one plaintext byte moved from the second to the first
/// where `swap` names them — the table still ending where its frames do.
fn listing(bytes: &[u8], frames: usize, checksum: Option<usize>, swap: Option<usize>) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    let entries = bytes.len() - pgdt_zstd_seek::FOOTER_LEN - frames * 12;
    let field = |entry: usize, at: usize| entries + entry * 12 + at;
    let mut add = |at: usize, by: i64| {
        let value = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        bytes[at..at + 4].copy_from_slice(&((i64::from(value) + by) as u32).to_le_bytes());
    };
    if let Some(entry) = checksum {
        add(field(entry, 8), 1);
    }
    if let Some(entry) = swap {
        add(field(entry, 4), 1);
        add(field(entry + 1, 4), -1);
    }
    bytes
}

/// A pass over `bytes`, written to a file, on the feed `feed_name` names, at
/// the tests' spacing and held to the table its fetch reads.
async fn held_pass(feed_name: &str, bytes: &[u8]) -> (tempfile::NamedTempFile, ZstdFirstPass) {
    let file = written(bytes);
    let source = LocalFileSource::open(file.path()).unwrap();
    let table = super::super::seekable::fetch_table("held", &source, bytes.len() as u64).await;
    let table = table.unwrap().expect("a table listing checksums");
    let feed = feed(feed_name, file.path());
    let stored = bytes.len() as u64;
    let pass = ZstdFirstPass::spaced(
        named(file.path()),
        feed,
        Some(stored),
        pgdt_zstd_seek::Spacing::uniform(SPACING),
        WINDOW,
        Some(&table),
        &WindowStore::default().unbudgeted(),
    );
    (file, pass)
}

/// **A pass held to its seek table checks each frame against its listed
/// checksum**, on both feeds: a table that holds reads through to the index
/// an unheld pass builds; a frame failing its checksum fails the read that
/// reaches its end, the frames before it read; and a table whose lengths
/// the pass contradicts is set aside, the pass reading every frame to the
/// plaintext, a later frame's flipped checksum no longer applied.
#[tokio::test]
async fn a_pass_held_to_its_seek_table_checks_each_frame_s_checksum() {
    const FRAME: usize = 64 * 1024;
    let payload = zstd_test_payload();
    let frames = payload.len().div_ceil(FRAME);
    let bytes = zstd_seekable(&payload, FRAME, true);
    let expected = indexed_in_memory(&bytes, SPACING.get(), SPACING.get());
    for feed_name in FEEDS {
        let (_file, pass) = held_pass(feed_name, &bytes).await;
        let got = pass.read_at_most(0, payload.len() + 1).await.unwrap();
        assert!(got[..] == payload[..], "{feed_name}");
        assert_eq!(zstd_index_of(pass.dump()), expected, "{feed_name}");

        let (_file, pass) = held_pass(feed_name, &listing(&bytes, frames, Some(3), None)).await;
        let before = pass.read_range(0, 3 * FRAME).await.unwrap();
        assert!(before[..] == payload[..3 * FRAME], "{feed_name}");
        let refused = pass.read_range(3 * FRAME as u64, FRAME).await.err().unwrap().to_string();
        assert!(refused.contains("fails its seek table's checksum"), "{feed_name}: {refused}");

        let damaged = listing(&listing(&bytes, frames, Some(5), None), frames, None, Some(2));
        let (_file, pass) = held_pass(feed_name, &damaged).await;
        let got = pass.read_at_most(0, payload.len() + 1).await.unwrap();
        assert!(got[..] == payload[..], "{feed_name}: the table set aside");
    }
}

/// **A resumed pass held to its seek table checks the frames after its
/// checkpoint**: a frame past it failing its listed checksum fails the read
/// reaching its end.
#[tokio::test]
async fn a_resumed_pass_held_to_its_seek_table_checks_the_frames_after_it() {
    const FRAME: usize = 64 * 1024;
    let payload = zstd_test_payload();
    let frames = payload.len().div_ceil(FRAME);
    let bytes = zstd_seekable(&payload, FRAME, true);
    let (_file, interrupted) = held_pass("pulled", &bytes).await;
    interrupted.read_range(0, payload.len() / 2).await.unwrap();
    let saved = zstd_index_of(interrupted.dump());
    let resumed_at = saved.pallet_ranges().last().unwrap().end;
    assert!(resumed_at > 0 && (resumed_at as usize) < (frames - 1) * FRAME);

    let damaged = listing(&bytes, frames, Some(frames - 1), None);
    let file = written(&damaged);
    let source = LocalFileSource::open(file.path()).unwrap();
    let table = super::super::seekable::fetch_table("held", &source, damaged.len() as u64).await;
    let table = table.unwrap().expect("a table listing checksums");
    let pass = ZstdFirstPass::resumed(
        named(file.path()),
        feed("fetched", file.path()),
        damaged.len() as u64,
        saved,
        head(&damaged),
        Some(&table),
        &WindowStore::default().unbudgeted(),
    )
    .unwrap();
    let last = ((frames - 1) * FRAME) as u64;
    let before = pass.read_range(resumed_at, (last - resumed_at) as usize).await.unwrap();
    assert!(before[..] == payload[resumed_at as usize..last as usize]);
    let refused = pass.read_at_most(last, payload.len()).await.err().unwrap().to_string();
    assert!(refused.contains("fails its seek table's checksum"), "{refused}");
}
