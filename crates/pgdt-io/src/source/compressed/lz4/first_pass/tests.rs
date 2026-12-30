use crate::source::compressed::index_refused;
use crate::source::compressed::lz4::held::indexed_in_memory;
use crate::test_support::*;
use crate::{
    BuiltOver, ByteRangeSource, CompressionIndex, Extent, KnownCompression, LocalFileSource,
    OpenedDump, Origin, Recognized, Recommendation, WindowStore,
};
use std::path::Path;

use super::*;

/// The spacing the tests place checkpoints at: a dozen pallets over the
/// payload, each a few of its 64 KiB blocks.
const SPACING: NonZeroU64 = NonZeroU64::new(200 * 1024).unwrap();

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
fn spaced(feed_name: &str, path: &Path) -> Lz4FirstPass {
    let stored = std::fs::metadata(path).unwrap().len();
    let feed = feed(feed_name, path);
    Lz4FirstPass::spaced(
        named(path),
        feed,
        Some(stored),
        SPACING,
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

/// `source`'s lz4 index.
fn lz4_index_of(dump: &OpenedDump) -> Lz4Index {
    match dump.compression_index() {
        Some(CompressionIndex::Lz4(index)) => index,
        other => panic!("an lz4 first pass answers an lz4 index, not {other:?}"),
    }
}

/// Every window `index` holds, read through its provider.
fn windows_of(index: &Lz4Index) -> Vec<Vec<u8>> {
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
/// `pgdt_lz4_seek`'s own pass's.
#[tokio::test]
async fn a_first_pass_reads_the_file_and_builds_its_index() {
    let payload = lz4_test_payload();
    let (compressed, _) = lz4_indexed(&payload, SPACING.get());
    let expected = indexed_in_memory(&std::fs::read(compressed.path()).unwrap(), SPACING.get());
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
        let partial = lz4_index_of(pass.dump());
        assert!(!partial.is_complete() && partial.pallet_count() >= 1, "{feed_name}");

        let rest = scanned(&pass, half.len() as u64, 7919).await;
        assert!(rest[..] == payload[half.len()..], "{feed_name}");
        assert_eq!(pass.extent().await.unwrap(), Extent::Exact(payload.len() as u64));
        let built = lz4_index_of(pass.dump());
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
    let payload = lz4_test_payload();
    let (compressed, expected) = lz4_indexed(&payload, SPACING.get());
    for feed_name in FEEDS {
        let pass = spaced(feed_name, compressed.path());
        let ahead = payload.len() * 3 / 5;
        pass.read_range(0, ahead).await.unwrap();
        let partial = lz4_index_of(pass.dump());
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
        assert_eq!(lz4_index_of(pass.dump()), expected, "{feed_name}");
    }
}

/// **A read begun behind the frontier that meets the file's end completes
/// the index**, on both feeds: the decode behind serves it to where the
/// frontier stands and the frontier the rest, so the pass hands over, its
/// extent exact and its index the one a forward pass builds.
#[tokio::test]
async fn a_read_from_behind_the_frontier_meeting_the_end_completes_the_index() {
    let payload = lz4_test_payload();
    let (compressed, expected) = lz4_indexed(&payload, SPACING.get());
    for feed_name in FEEDS {
        let pass = spaced(feed_name, compressed.path());
        let ahead = payload.len() / 2;
        pass.read_range(0, ahead).await.unwrap();
        let from = ahead / 3;
        let read = pass.read_at_most(from as u64, payload.len()).await.unwrap();
        assert!(read[..] == payload[from..], "{feed_name}");
        let exact = Extent::Exact(payload.len() as u64);
        assert_eq!(pass.extent().await.unwrap(), exact, "{feed_name}");
        assert_eq!(lz4_index_of(pass.dump()), expected, "{feed_name}");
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
    let payload = lz4_test_payload();
    let (compressed, _) = lz4_indexed(&payload, SPACING.get());
    let pass = spaced("pulled", compressed.path());
    pass.read_range(0, payload.len() * 3 / 5).await.unwrap();
    let open = lz4_index_of(pass.dump()).pallet_ranges().last().unwrap().end;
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
    let payload = lz4_test_payload();
    let (compressed, expected) = lz4_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    let interrupted = spaced("pulled", compressed.path());
    interrupted.read_range(0, payload.len() / 2).await.unwrap();
    let saved = lz4_index_of(interrupted.dump());
    let resumed_at = saved.pallet_ranges().last().unwrap().end;
    assert!(resumed_at > 0, "the interrupted pass placed checkpoints");
    for feed_name in FEEDS {
        let pass = Lz4FirstPass::resumed(
            named(compressed.path()),
            feed(feed_name, compressed.path()),
            stored,
            saved.clone(),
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
        let built = lz4_index_of(pass.dump());
        assert_eq!(built, expected, "{feed_name}");
        assert_eq!(windows_of(&built), windows_of(&expected), "{feed_name}");
        let early = pass.read_range(1000, 500).await.unwrap();
        assert!(early[..] == payload[1000..1500], "{feed_name}");
    }

    let (shorter, _) = lz4_indexed(&payload[..payload.len() / 4], SPACING.get());
    let short = std::fs::metadata(shorter.path()).unwrap().len();
    let feed = Feed::file(shorter.path()).unwrap();
    let error = Lz4FirstPass::resumed(
        named(shorter.path()),
        feed,
        short,
        saved.clone(),
        &WindowStore::nameless_in("").unbudgeted(),
    )
    .err()
    .expect("refused");
    assert!(index_refused(&error), "{error}");
    let known = KnownCompression::Compressed(CompressionIndex::Lz4(saved));
    let origin = Origin::local(shorter.path());
    let opened = crate::open(&origin, known, &WindowStore::default().unbudgeted()).await.unwrap();
    assert!(matches!(opened, Recognized::Mismatch));
}

/// **The pass holds its windows in a file with no name, made where it is
/// told**: a pass keeping them in a directory of its own leaves nothing there,
/// halfway or at its end, while every window reads back as `pgdt_lz4_seek`'s
/// own pass placed it.
#[tokio::test]
async fn a_first_pass_keeps_its_windows_where_it_is_told() {
    let payload = lz4_test_payload();
    let (compressed, expected) = lz4_indexed(&payload, SPACING.get());
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    let dir = tempfile::tempdir().unwrap();
    let left_in = |dir: &Path| std::fs::read_dir(dir).unwrap().count();
    for feed_name in FEEDS {
        let feed = feed(feed_name, compressed.path());
        let pass = Lz4FirstPass::spaced(
            named(compressed.path()),
            feed,
            Some(stored),
            SPACING,
            &WindowStore::nameless_in(dir.path()).unbudgeted(),
        );
        let half = pass.read_range(0, payload.len() / 2).await.unwrap();
        let partial = lz4_index_of(pass.dump());
        assert!(partial.checkpoint_count() > 1, "{feed_name}: windows were placed");
        assert_eq!(windows_of(&partial), windows_of(&expected)[..partial.checkpoint_count()]);
        assert_eq!(left_in(dir.path()), 0, "{feed_name}: the file has no name");
        scanned(&pass, half.len() as u64, 1 << 20).await;
        assert_eq!(windows_of(&lz4_index_of(pass.dump())), windows_of(&expected), "{feed_name}");
        assert_eq!(left_in(dir.path()), 0, "{feed_name}");
    }
}

/// **A pass fails where the file does, and goes no further**: a block whose
/// checksum does not match is refused where the frontier reads it, a file cut
/// inside its frame at its end, and any read past either names the
/// earlier failure rather than reading on, what lies before it read as it was.
#[tokio::test]
async fn a_pass_fails_where_the_file_does_and_goes_no_further() {
    let payload = lz4_test_payload();
    let info = lz4_flex::frame::FrameInfo::new()
        .block_checksums(true)
        .block_size(lz4_flex::frame::BlockSize::Max64KB);
    let mut encoder = lz4_flex::frame::FrameEncoder::with_frame_info(info, Vec::new());
    std::io::Write::write_all(&mut encoder, &payload).unwrap();
    let mut checked = encoder.finish().unwrap();
    let middle = checked.len() / 2;
    checked[middle] ^= 0x55;
    let cut = lz4_frame(&payload);
    let cut = &cut[..cut.len() - 3];
    for (name, bytes) in [("a block's checksum", &checked[..]), ("cut short", cut)] {
        let file = written(bytes);
        let pass = spaced("pulled", file.path());
        let some = payload.len() / 3;
        assert_eq!(pass.read_range(0, some).await.unwrap()[..], payload[..some], "{name}");
        let error = pass.read_at_most(some as u64, payload.len()).await.expect_err("refused");
        assert!(error.codec_cause::<pgdt_lz4_seek::Error>().is_some(), "{name}: {error}");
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
