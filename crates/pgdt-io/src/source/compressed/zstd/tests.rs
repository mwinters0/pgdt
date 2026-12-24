use std::io::Write;
use std::num::NonZeroU64;
use std::ops::Range;

use crate::source::compressed::CHECKPOINT_SPACING;
use crate::source::local::DumpFile;
use crate::test_support::*;
use crate::{
    CompressedFileSource, Extent, FetchedCompressedSource, KnownCompression, LocalFileSource,
    Origin, OwnedSource, Parallelism, Recognized, WindowStore,
};

use super::*;

/// The spacing the tests index at: a dozen pallets over the payload, each a
/// few of its 128 KiB blocks.
const SPACING: u64 = 200 * 1024;

/// A source over a buffer that lends every byte it holds, as a fetched
/// window does: the feed a lending decode takes.
struct Lent(Vec<u8>);

impl Positioned for Lent {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let at = (offset as usize).min(self.0.len());
        let n = buf.len().min(self.0.len() - at);
        buf[..n].copy_from_slice(&self.0[at..at + n]);
        Ok(n)
    }

    fn size(&self) -> std::io::Result<Option<u64>> {
        Ok(Some(self.0.len() as u64))
    }

    fn slice_at(&self, offset: u64, len: usize) -> Option<&[u8]> {
        let at = usize::try_from(offset).ok()?;
        self.0.get(at..at.checked_add(len)?)
    }
}

/// **The codec's pallets are the index's pallets**, as the arms read them: in
/// file order, tiling the plaintext, each decoded whole to its plaintext over
/// a source that lends and over one that does not.
#[test]
fn the_codecs_pallets_are_the_indexs_pallets() {
    let payload = zstd_test_payload();
    let (compressed, layout) = zstd_indexed(&payload, SPACING);
    let file = DumpFile::open(compressed.path()).unwrap();
    let stored_size = file.metadata().unwrap().len();
    let codec = ZstdCodec::over(layout.clone(), stored_size).unwrap();

    assert_eq!(codec.name(), "zstd");
    assert_eq!(codec.index(), CompressionIndex::Zstd(layout));
    assert_eq!(codec.plaintext_size(), payload.len() as u64);
    assert_eq!(codec.compressed_size(), stored_size);
    assert!(codec.pallet_count() > 2, "{} pallets", codec.pallet_count());
    let pallets: Vec<_> = (0..codec.pallet_count()).map(|i| codec.plaintext(i).unwrap()).collect();
    assert_eq!(pallets.first().map(|u| u.start), Some(0));
    assert!(pallets.windows(2).all(|w| w[0].end == w[1].start), "{pallets:?}");
    assert_eq!(pallets.last().map(|u| u.end), Some(codec.plaintext_size()));
    let past_a_multiple = |u: &Range<u64>| u.end >= (u.start / SPACING + 1) * SPACING;
    assert!(pallets[..pallets.len() - 1].iter().all(past_a_multiple), "{pallets:?}");
    assert_eq!(codec.plaintext(codec.pallet_count()), None);
    assert_eq!(codec.pallets_in(pallets[1].start..pallets[1].start + 1), 1..2);
    assert_eq!(codec.pallets_in(pallets[1].start - 1..pallets[2].start + 1), 0..3);
    assert!(codec.pallets_in(codec.plaintext_size()..codec.plaintext_size() + 1).is_empty());
    let largest = pallets.iter().map(|u| u.end - u.start).max();
    assert_eq!(largest, Some(codec.index().largest_pallet()));
    assert!(codec.pulling_footprint() > codec.lending_footprint(), "the input chunk");

    let lent = Lent(std::fs::read(compressed.path()).unwrap());
    for (pallet, range) in pallets.iter().enumerate() {
        let want = &payload[range.start as usize..range.end as usize];
        let mut out = vec![0u8; want.len()];
        codec.decode(pallet, &file, &mut out).unwrap();
        assert!(out == want, "pallet {pallet}, pulled");
        out.fill(0);
        codec.decode(pallet, &lent, &mut out).unwrap();
        assert!(out == want, "pallet {pallet}, lent");
    }
}

/// **An index that does not describe the file is refused as such**, the
/// error [`refuses_index`] names; an incomplete index, or one handed in with
/// nowhere to read its windows, is a caller's error instead.
#[test]
fn an_index_for_another_file_is_refused_as_not_describing_it() {
    let (compressed, layout) = zstd_indexed(&zstd_test_payload(), SPACING);
    let stored_size = std::fs::metadata(compressed.path()).unwrap().len();

    let error = ZstdCodec::over(layout.clone(), stored_size + 1).err().expect("refused");
    assert!(refuses_index(&error), "{error}");
    assert!(error.to_string().starts_with("zstd error: "), "{error}");

    let bare = ZstdIndex { index: layout.index.clone(), windows: None, spend: None };
    let error = ZstdCodec::over(bare, stored_size).err().expect("no windows");
    assert!(!refuses_index(&error), "{error}");

    let file = std::fs::read(compressed.path()).unwrap();
    let spacing = pgdt_zstd_seek::Spacing::uniform(NonZeroU64::new(SPACING).unwrap());
    let mut pass = pgdt_zstd_seek::Forward::new(spacing);
    let mut out = vec![0u8; 4096];
    pass.read(&file, &mut out).unwrap();
    let partial = ZstdIndex { index: pass.index(), windows: layout.windows.clone(), spend: None };
    assert!(!partial.is_complete());
    let error = ZstdCodec::over(partial, stored_size).err().expect("incomplete");
    assert!(!refuses_index(&error), "{error}");
}

/// The payload's zstd file with one byte inside pallet `pallet`'s last block flipped,
/// and the index of the intact file.
fn damaged(pallet: usize) -> (Vec<u8>, tempfile::NamedTempFile, ZstdIndex) {
    let payload = zstd_test_payload();
    let (compressed, layout) = zstd_indexed(&payload, SPACING);
    let range = layout.task(pallet).compressed_range();
    let mut bytes = std::fs::read(compressed.path()).unwrap();
    // Near the pallet's end, so its first block, and a read of its first
    // bytes, decode before the damage is met.
    bytes[(range.end - 16) as usize] ^= 0x55;
    std::fs::write(compressed.path(), &bytes).unwrap();
    (payload, compressed, layout)
}

/// **A damaged pallet is refused, never read as other bytes**: whichever check
/// meets it first — the block decoder's, the pallet's own CRC-32 or the
/// index's placement — the decode is a zstd codec error.
#[test]
fn a_damaged_pallet_is_refused() {
    let (_, compressed, layout) = damaged(1);
    let file = DumpFile::open(compressed.path()).unwrap();
    let codec = ZstdCodec::over(layout, file.metadata().unwrap().len()).unwrap();
    let len = codec.plaintext(1).map(|u| u.end - u.start).unwrap() as usize;
    let error = codec.decode(1, &file, &mut vec![0u8; len]).expect_err("refused");
    assert!(error.codec_cause::<pgdt_zstd_seek::Error>().is_some(), "{error}");
    let len = codec.plaintext(0).map(|u| u.end - u.start).unwrap() as usize;
    codec.decode(0, &file, &mut vec![0u8; len]).unwrap();
}

/// Both ways to a zstd file's bytes over an index handed in: the local file
/// and the same file fetched through a plain source.
async fn arms(path: &std::path::Path, layout: &ZstdIndex) -> [crate::OwnedSource; 2] {
    let local = CompressedFileSource::with_index(path, CompressionIndex::Zstd(layout.clone()));
    let transport = OwnedSource::from(LocalFileSource::open(path).unwrap());
    let stored_size = transport.dump().identity().stored_size().await.unwrap();
    let fetched = FetchedCompressedSource::with_index(
        &transport,
        stored_size,
        CompressionIndex::Zstd(layout.clone()),
    );
    [local.unwrap().into(), fetched.unwrap().into()]
}

/// **One file, every arm, one answer**: a zstd file read through its index
/// is its plaintext on the local and the fetched arm, decoding whole pallets
/// where the budget holds one and in pieces where it does not — in reads
/// that land inside a pallet, straddle a checkpoint and span several, forward
/// and back.
#[tokio::test]
async fn a_zstd_file_read_through_its_index_is_its_plaintext_on_every_arm() {
    let payload = zstd_test_payload();
    let (compressed, layout) = zstd_indexed(&payload, SPACING);
    let starts: Vec<u64> = layout.pallet_ranges().map(|u| u.start).collect();
    for budget in [None, Some(1)] {
        for source in arms(compressed.path(), &layout).await {
            let parallelism = Parallelism::Serial { memory_bytes: budget };
            read_under(&source, parallelism);
            let advice = source.partitions(
                0..payload.len() as u64,
                crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES,
                parallelism.budget_bytes(),
            );
            let partitions = advice.max_partitions();
            match budget {
                None => assert!(partitions > Some(1), "whole pallets: {partitions:?}"),
                Some(_) => assert_eq!(partitions, Some(1), "in pieces"),
            }
            assert_eq!(source.extent().await.unwrap(), Extent::Exact(payload.len() as u64));
            assert_eq!(
                source.dump().compression_index(),
                Some(CompressionIndex::Zstd(layout.clone()))
            );
            let mut offset = 0u64;
            for len in [100usize, 400_000, 3000, 700_000, 1] {
                let at = offset as usize;
                let got = source.read_range(offset, len).await.unwrap();
                assert!(got[..] == payload[at..at + len], "at {offset}, budget {budget:?}");
                offset += len as u64;
            }
            for &start in starts[1..].iter().rev() {
                let at = (start - 10) as usize;
                let got = source.read_range(start - 10, 20).await.unwrap();
                assert_eq!(&got[..], &payload[at..at + 20], "at {start}, budget {budget:?}");
            }
            let end = payload.len() as u64;
            assert!(source.read_range(end - 5, 10).await.is_err(), "past the end");
            source.complete_reads().await.unwrap();
        }
    }
}

/// **A pallet a read stopped inside owes its check until the run ends**, on
/// both piecewise arms: the bytes before a damaged byte go out before the
/// pallet can be checked, and `complete_reads` is what refuses it.
#[tokio::test]
async fn a_pallet_a_read_stopped_inside_is_compared_when_reads_complete() {
    let (payload, compressed, layout) = damaged(1);
    let start = layout.task(1).plaintext_range().start;
    for source in arms(compressed.path(), &layout).await {
        read_under(&source, Parallelism::Serial { memory_bytes: Some(1) });
        let at = start as usize;
        let got = source.read_range(start, 10).await.unwrap();
        assert_eq!(&got[..], &payload[at..at + 10]);
        let error = source.complete_reads().await.expect_err("the pallet's check");
        assert!(error.codec_cause::<pgdt_zstd_seek::Error>().is_some(), "{error}");
        source.complete_reads().await.unwrap();
    }
}

/// A file of `bytes` in a directory of its own, and its path.
fn file_of(bytes: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dump");
    std::fs::File::create(&path).unwrap().write_all(bytes).unwrap();
    (dir, path)
}

/// A skippable frame of `len` bytes, its magic's low nibble `nibble`.
fn skippable(nibble: u8, len: u32) -> Vec<u8> {
    let mut out = (0x184D_2A50u32 | u32::from(nibble & 0xF)).to_le_bytes().to_vec();
    out.extend(len.to_le_bytes());
    out.extend((0..len).map(|i| i as u8));
    out
}

/// **Recognition knows zstd by its magic, or by the magic behind the
/// skippable frames a file opens with**, as lz4's does: such a file opens for
/// its first pass, which reads its frame header there and builds a complete
/// index at the shipped spacing with its windows. An index a previous pass
/// built opens the file without building one, a claim the file is plain is a
/// mismatch, and a `CompressedFileSource` opens one only over a complete
/// index. A first frame naming a dictionary is refused at open, by its ID and
/// where its header is.
#[tokio::test]
async fn recognition_reads_zstd_through_its_first_pass_behind_skippable_frames() {
    let payload = zstd_test_payload();
    let frame = zstd_frame(&payload);
    let mut behind = skippable(0, 40);
    behind.extend(skippable(7, 0));
    behind.extend(&frame);
    for (name, bytes) in [("framed", frame.clone()), ("behind skippable frames", behind)] {
        let (_dir, path) = file_of(&bytes);
        let origin = Origin::local(&path);
        let Recognized::Source(first) =
            crate::open(&origin, KnownCompression::Unknown, &WindowStore::default()).await.unwrap()
        else {
            panic!("{name}: claiming nothing is never a mismatch");
        };
        assert_eq!(first.extent().await.unwrap(), Extent::Open { at_least: 0 }, "{name}");
        let read = first.read_at_most(0, payload.len() + 1).await.unwrap();
        assert!(read[..] == payload[..], "{name}");
        let Some(CompressionIndex::Zstd(built)) = first.dump().compression_index() else {
            panic!("{name}: a first pass answers a zstd index");
        };
        assert!(built.is_complete() && built.has_windows(), "{name}");
        assert_eq!(CompressionIndex::Zstd(built.clone()).few_places(), None, "{name}");
        assert_eq!((built.spacing(), built.frame_count()), (CHECKPOINT_SPACING.get(), 1));
        assert_eq!(built.largest_window(), Some(2 << 20), "{name}: level 3's window");

        let known = KnownCompression::Compressed(CompressionIndex::Zstd(built));
        let Recognized::Source(cached) =
            crate::open(&origin, known, &WindowStore::default()).await.unwrap()
        else {
            panic!("{name}: a zstd file opens over its own index");
        };
        assert_eq!(&cached.read_range(1000, 64).await.unwrap()[..], &payload[1000..1064]);
        assert!(matches!(
            crate::open(&origin, KnownCompression::Plain, &WindowStore::default()).await.unwrap(),
            Recognized::Mismatch
        ));
        let refused = CompressedFileSource::open(&path).err().expect("refused");
        assert!(
            matches!(&refused, pgdt_core::Error::SourceNotReadable { why, .. } if why.contains("zstd")),
            "{name}: {refused}"
        );
    }

    // A header naming dictionary 0x1234: the single-segment flag clear, so a
    // window descriptor, then a two-byte ID, then a block nobody reads.
    let mut named = skippable(2, 4);
    let at = named.len() as u64;
    named.extend(pgdt_zstd_seek::FRAME_MAGIC.to_le_bytes());
    named.extend([0b0000_0010, 0x50, 0x34, 0x12]);
    named.extend([1, 0, 0]);
    let (_dir, path) = file_of(&named);
    let origin = Origin::local(&path);
    let opened = crate::open(&origin, KnownCompression::Unknown, &WindowStore::default()).await;
    let error = opened.err().expect("a frame naming a dictionary is refused at open");
    assert_eq!(
        error.codec_cause::<pgdt_zstd_seek::Error>(),
        Some(&pgdt_zstd_seek::Error::Dictionary { offset: at, id: 0x1234 }),
        "{error}"
    );
}

/// **A first frame declaring a window past the largest libzstd decodes is
/// refused at open**, from the header the probe brought back, behind
/// skippable frames too, before any decoder is built or charged
/// (`docs/design/decisions.md`, "D288"): whether its window descriptor
/// states the window or a single segment's content size does.
#[tokio::test]
async fn a_first_frame_declaring_a_window_past_the_largest_is_refused_at_open() {
    let past_descriptor = [0, 21 << 3 | 1];
    let mut past_single_segment = vec![0b1110_0000];
    past_single_segment.extend((pgdt_zstd_seek::WINDOW_MAX + 1).to_le_bytes());
    for (leading, header) in [(0, &past_descriptor[..]), (2, &past_single_segment[..])] {
        let mut file: Vec<u8> = (0..leading).flat_map(|magic| skippable(magic, 4)).collect();
        let at = file.len() as u64;
        file.extend(pgdt_zstd_seek::FRAME_MAGIC.to_le_bytes());
        file.extend(header);
        file.extend([1, 0, 0]);
        let (_dir, path) = file_of(&file);
        let opened =
            crate::open(&Origin::local(&path), KnownCompression::Unknown, &WindowStore::default())
                .await;
        let error = opened.err().expect("a window past the largest is refused at open");
        assert_eq!(
            error.codec_cause::<pgdt_zstd_seek::Error>(),
            Some(&pgdt_zstd_seek::Error::Header {
                offset: at,
                reason: "a window past the largest libzstd decodes"
            }),
            "{error}"
        );
    }
}

/// **Frames concatenated are read by the one pass**, skippable frames
/// between them: the index
/// counts both, the shipped spacing kept from the first, and states the
/// wider window of the two, which a pallet decode is charged.
#[tokio::test]
async fn concatenated_frames_are_read_by_one_pass() {
    let payload = zstd_test_payload();
    let mut wide = zstd::stream::Encoder::new(Vec::new(), 1).unwrap();
    wide.window_log(23).unwrap();
    wide.write_all(&payload[200_000..]).unwrap();
    let mut file = zstd_frame(&payload[..200_000]);
    file.extend(skippable(5, 12));
    file.extend(wide.finish().unwrap());
    let (_dir, path) = file_of(&file);
    let Recognized::Source(first) =
        crate::open(&Origin::local(&path), KnownCompression::Unknown, &WindowStore::default())
            .await
            .unwrap()
    else {
        panic!("claiming nothing is never a mismatch");
    };
    let read = first.read_at_most(0, payload.len() + 1).await.unwrap();
    assert!(read[..] == payload[..]);
    let Some(CompressionIndex::Zstd(built)) = first.dump().compression_index() else {
        panic!("a zstd index");
    };
    assert_eq!(built.frame_count(), 2);
    assert_eq!(built.spacing(), CHECKPOINT_SPACING.get(), "the first frame's");
    assert_eq!(built.largest_window(), Some(8 << 20), "the second frame's");
    let codec = ZstdCodec::over(built, file.len() as u64).unwrap();
    assert_eq!(codec.lending_footprint(), decoder_bytes(8 << 20));
}

/// **An index is persisted as its checkpoints and read back as the same
/// index**, its two spacings and its parcel starts between checkpoints among
/// them, its provider left behind for the reader to attach; parts
/// `pgdt_zstd_seek` would refuse are undecodable rather than an index.
#[cfg(feature = "serde")]
#[test]
fn an_index_reads_back_as_its_checkpoints_and_refuses_parts_pgdt_zstd_seek_would() {
    let config = bincode::config::standard();
    let mut file = zstd_frame(&zstd_test_payload()[..900_000]);
    file.extend(zstd_frame(&zstd_test_payload()[..100_000]));
    let parcel = NonZeroU64::new(SPACING).unwrap();
    let checkpoint = parcel.saturating_mul(NonZeroU64::new(3).unwrap());
    let layout = held::indexed_spaced(&file, pgdt_zstd_seek::Spacing { parcel, checkpoint });
    assert_eq!(layout.frame_count(), 2);
    assert!(layout.parcel_count() > layout.pallet_count(), "parcels inside pallets");
    assert!(layout.index.checkpoints().iter().any(|c| c.window_len() > 0), "block checkpoints");
    let persisted = CompressionIndex::Zstd(layout.clone());
    let bytes = bincode::serde::encode_to_vec(&persisted, config).unwrap();
    let (back, _): (CompressionIndex, _) =
        bincode::serde::decode_from_slice(&bytes, config).unwrap();
    assert_eq!(back, persisted);
    let CompressionIndex::Zstd(back) = back else { panic!("a zstd index") };
    assert!(!back.has_windows() && layout.has_windows());
    assert_eq!((back.frame_count(), back.largest_window()), (2, Some(2 << 20)));

    // Parts claiming fewer frames than their checkpoints show.
    let counting = |frames| {
        let index = pgdt_zstd_seek::Index::from_parts(
            layout.index.spacing(),
            vec![layout.index.checkpoints()[0]],
            vec![pgdt_zstd_seek::ParcelStart { plaintext: 0, offset: 0, crc: Some(0) }],
            frames,
            Some(2 << 20),
            Some(pgdt_zstd_seek::End { plaintext: 10, compressed: 20 }),
        )
        .unwrap();
        bincode::serde::encode_to_vec(ZstdIndex { index, windows: None, spend: None }, config)
            .unwrap()
    };
    // The frame count is the one byte two counts' encodings differ in.
    let (mut bytes, two) = (counting(1), counting(2));
    let differ: Vec<usize> = (0..bytes.len()).filter(|&i| bytes[i] != two[i]).collect();
    assert_eq!(differ.len(), 1, "the frame count where the test expects it");
    bytes[differ[0]] = 0;
    let refused = bincode::serde::decode_from_slice::<ZstdIndex, _>(&bytes, config)
        .expect_err("undecodable")
        .to_string();
    assert!(refused.contains("fewer frames than its checkpoints show"), "{refused}");
}

/// **A seek table's index persists as its checkpoints too**: each pallet's
/// entry count and whether its entries carry checksums, read back as the
/// same index (`docs/design/decisions.md`, "D290").
#[cfg(feature = "serde")]
#[test]
fn a_seek_table_s_index_reads_back_as_its_checkpoints() {
    let config = bincode::config::standard();
    let listed = |plaintext, offset, entries| pgdt_zstd_seek::Checkpoint {
        plaintext,
        offset,
        start: pgdt_zstd_seek::Start::Seekable { entries, checksums: true },
    };
    let unchecked =
        |plaintext, offset| pgdt_zstd_seek::ParcelStart { plaintext, offset, crc: None };
    let index = pgdt_zstd_seek::Index::from_parts(
        pgdt_zstd_seek::Spacing::uniform(NonZeroU64::new(SPACING).unwrap()),
        vec![listed(0, 0, 3), listed(300_000, 9_000, 2)],
        vec![unchecked(0, 0), unchecked(300_000, 9_000)],
        5,
        Some(1 << 20),
        Some(pgdt_zstd_seek::End { plaintext: 500_000, compressed: 16_000 }),
    )
    .unwrap();
    let persisted = CompressionIndex::Zstd(ZstdIndex { index, windows: None, spend: None });
    let bytes = bincode::serde::encode_to_vec(&persisted, config).unwrap();
    let (back, _): (CompressionIndex, _) =
        bincode::serde::decode_from_slice(&bytes, config).unwrap();
    assert_eq!(back, persisted);
    let CompressionIndex::Zstd(back) = back else { panic!("a zstd index") };
    assert_eq!((back.window_len(0), back.window_len(1)), (Some(36), Some(24)));
}

/// **A pallet decode is charged what the widest window any frame declares
/// makes one hold**, which a complete index states: `pg_dump`'s 2 MiB, three
/// windows and the one read as it begins.
#[test]
fn a_pallet_decode_is_charged_the_widest_window() {
    let payload = zstd_test_payload();
    let (compressed, layout) = zstd_indexed(&payload, SPACING);
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    let codec = ZstdCodec::over(layout, stored).unwrap();
    let window = 2u64 << 20;
    assert_eq!(codec.lending_footprint(), decoder_bytes(window));
    assert!(codec.lending_footprint() >= 4 * window, "three windows held, one read");
}

/// **What a cache keeps beside an index is the index's to say**: a zstd
/// index's every checkpoint has a window, read through its provider, empty
/// between frames and the entropy and history inside one, and one attached to
/// the bare checkpoints reads the same windows.
#[test]
fn a_zstd_index_answers_its_window_section() {
    let (_, layout) = zstd_indexed(&zstd_test_payload(), SPACING);
    let index = CompressionIndex::Zstd(layout.clone());
    let count = index.window_count().expect("a zstd index has windows");
    assert_eq!(count, layout.checkpoint_count());
    let windows: Vec<Vec<u8>> = (0..count)
        .map(|c| {
            let mut window = vec![0u8; index.window_len(c).unwrap()];
            index.read_window(c, &mut window).unwrap();
            window
        })
        .collect();
    assert!(windows[0].is_empty() && windows[1..].iter().all(|w| !w.is_empty()));
    let provider = layout.windows.clone().unwrap();
    let bare = CompressionIndex::Zstd(ZstdIndex {
        index: layout.index.clone(),
        windows: None,
        spend: None,
    });
    let attached = bare.with_windows(provider);
    for (c, window) in windows.iter().enumerate() {
        let mut read = vec![0u8; window.len()];
        attached.read_window(c, &mut read).unwrap();
        assert_eq!(&read, window, "checkpoint {c}");
    }
}

/// **A frame whose window spaces its checkpoints past twice gzip's spacing has
/// few places to read from, its writer's doing**: one declaring 8 MiB spaces
/// its checkpoints twelve windows apart, so a file under that spacing and over
/// twice gzip's is one pallet, its parcels ending at gzip's spacing still
/// (`docs/design/decisions.md`, "D19", "D286").
#[test]
fn a_window_spacing_checkpoints_past_twice_gzips_spacing_leaves_few_places() {
    let line = b"0123456789abcdef\n";
    let payload: Vec<u8> =
        line.iter().copied().cycle().take(2 * CHECKPOINT_SPACING.get() as usize + 1).collect();
    let mut encoder = zstd::stream::Encoder::new(Vec::new(), 1).unwrap();
    encoder.window_log(23).unwrap();
    encoder.write_all(&payload).unwrap();
    let file = encoder.finish().unwrap();
    let spacing = pgdt_zstd_seek::spacing(CHECKPOINT_SPACING, 8 << 20);
    let layout = held::indexed_spaced(&file, spacing);
    assert_eq!(layout.pallet_count(), 1);
    assert_eq!(layout.parcel_count(), 3, "a parcel ending at each multiple of gzip's spacing");
    assert_eq!(CompressionIndex::Zstd(layout).few_places(), Some(crate::FewPlaces::Writer));
}

/// **`pg_dump -Fp --compress=zstd` writes one frame at every major that takes
/// it, of the shape a libzstd stream writes at its level** — no content size
/// and no checksum, the window level 3's, or long mode's under `:long` —
/// holding the plain dump whole, so every test written over [`zstd_frame`]
/// reads the shape a user hands us, and a long frame's is a long stream's. A
/// regenerated fixture is not compared with the committed `default.sql`
/// (D69), so its framing and major are what is checked.
#[test]
fn pg_dump_s_zstd_plain_dump_is_one_frame_of_the_shape_the_tests_write() {
    let descriptor_of = |frame: &[u8]| pgdt_zstd_seek::Descriptor::read(frame, 0).unwrap();
    let mut long = zstd::stream::Encoder::new(Vec::new(), 3).unwrap();
    long.long_distance_matching(true).unwrap();
    long.write_all(b"x").unwrap();
    let written = [
        ("compress-zstd", descriptor_of(&zstd_frame(b"x")), 2 << 20),
        ("compress-zstd-long", descriptor_of(&long.finish().unwrap()), 128 << 20),
    ];
    for (flag_set, written, window) in written {
        assert_eq!((written.window, written.content_size, written.checksum), (window, None, false));
        for version in pgdt_fixtures::COMPRESS_METHOD_VERSIONS {
            let path = pgdt_fixtures::zstd_fixture(version, "edge_cases", flag_set);
            let at = path.display().to_string();
            let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{at}: {e}"));
            assert_eq!(descriptor_of(&file), written, "{at}");
            assert_eq!(held::indexed_in_memory(&file, SPACING, SPACING).frame_count(), 1, "{at}");
            let dump = String::from_utf8(zstd::stream::decode_all(&file[..]).unwrap()).unwrap();
            assert!(dump.starts_with("--\n-- PostgreSQL database dump\n"), "{at}");
            assert!(dump.contains(&format!("\n-- Dumped by pg_dump version {version}.")), "{at}");
            assert!(dump.contains("\n-- PostgreSQL database dump complete\n"), "{at}");
        }
    }
}
