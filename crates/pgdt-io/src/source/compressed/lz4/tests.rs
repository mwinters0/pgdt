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

/// The spacing the tests index at: dozens of pallets over the payload, each a
/// few of its 64 KiB blocks.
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
    let payload = lz4_test_payload();
    let (compressed, layout) = lz4_indexed(&payload, SPACING);
    let file = DumpFile::open(compressed.path()).unwrap();
    let stored_size = file.metadata().unwrap().len();
    let codec = Lz4Codec::over(layout.clone(), stored_size).unwrap();

    assert_eq!(codec.name(), "lz4");
    assert_eq!(codec.index(), CompressionIndex::Lz4(layout));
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
    let (compressed, layout) = lz4_indexed(&lz4_test_payload(), SPACING);
    let stored_size = std::fs::metadata(compressed.path()).unwrap().len();

    let error = Lz4Codec::over(layout.clone(), stored_size + 1).err().expect("refused");
    assert!(refuses_index(&error), "{error}");
    assert!(error.to_string().starts_with("lz4 error: "), "{error}");

    let bare = Lz4Index { index: layout.index.clone(), windows: None, spend: None };
    let error = Lz4Codec::over(bare, stored_size).err().expect("no windows");
    assert!(!refuses_index(&error), "{error}");

    let file = std::fs::read(compressed.path()).unwrap();
    let mut pass = pgdt_lz4_seek::Forward::new(NonZeroU64::new(SPACING).unwrap());
    let mut out = vec![0u8; 4096];
    pass.read(&file, &mut out).unwrap();
    let partial = Lz4Index { index: pass.index(), windows: layout.windows.clone(), spend: None };
    assert!(!partial.is_complete());
    let error = Lz4Codec::over(partial, stored_size).err().expect("incomplete");
    assert!(!refuses_index(&error), "{error}");
}

/// The payload's lz4 file with one byte inside pallet `pallet`'s blocks flipped,
/// and the index of the intact file.
fn damaged(pallet: usize) -> (Vec<u8>, tempfile::NamedTempFile, Lz4Index) {
    let payload = lz4_test_payload();
    let (compressed, layout) = lz4_indexed(&payload, SPACING);
    let range = layout.task(pallet).compressed_range();
    let mut bytes = std::fs::read(compressed.path()).unwrap();
    bytes[((range.start + range.end) / 2) as usize] ^= 0x55;
    std::fs::write(compressed.path(), &bytes).unwrap();
    (payload, compressed, layout)
}

/// **A damaged pallet is refused, never read as other bytes**: whichever check
/// meets it first — the block decoder's, the pallet's own CRC-32 or the
/// index's placement — the decode is an lz4 codec error.
#[test]
fn a_damaged_pallet_is_refused() {
    let (_, compressed, layout) = damaged(1);
    let file = DumpFile::open(compressed.path()).unwrap();
    let codec = Lz4Codec::over(layout, file.metadata().unwrap().len()).unwrap();
    let len = codec.plaintext(1).map(|u| u.end - u.start).unwrap() as usize;
    let error = codec.decode(1, &file, &mut vec![0u8; len]).expect_err("refused");
    assert!(error.codec_cause::<pgdt_lz4_seek::Error>().is_some(), "{error}");
    let len = codec.plaintext(0).map(|u| u.end - u.start).unwrap() as usize;
    codec.decode(0, &file, &mut vec![0u8; len]).unwrap();
}

/// Both ways to an lz4 file's bytes over an index handed in: the local file
/// and the same file fetched through a plain source.
async fn arms(path: &std::path::Path, layout: &Lz4Index) -> [crate::OwnedSource; 2] {
    let local = CompressedFileSource::with_index(path, CompressionIndex::Lz4(layout.clone()));
    let transport = OwnedSource::from(LocalFileSource::open(path).unwrap());
    let stored_size = transport.dump().identity().stored_size().await.unwrap();
    let fetched = FetchedCompressedSource::with_index(
        &transport,
        stored_size,
        CompressionIndex::Lz4(layout.clone()),
    );
    [local.unwrap().into(), fetched.unwrap().into()]
}

/// **One file, every arm, one answer**: an lz4 file read through its index
/// is its plaintext on the local and the fetched arm, decoding whole pallets
/// where the budget holds one and in pieces where it does not — in reads
/// that land inside a pallet, straddle a checkpoint and span several, forward
/// and back.
#[tokio::test]
async fn an_lz4_file_read_through_its_index_is_its_plaintext_on_every_arm() {
    let payload = lz4_test_payload();
    let (compressed, layout) = lz4_indexed(&payload, SPACING);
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
                Some(CompressionIndex::Lz4(layout.clone()))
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
        assert!(error.codec_cause::<pgdt_lz4_seek::Error>().is_some(), "{error}");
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

/// **Recognition knows lz4 by its magic, or by the magic behind the
/// skippable frames a file opens with**: such a file opens for its first
/// pass, which builds a complete index at the shipped spacing with its
/// windows, the skippable frames inside its first pallet; a file whose
/// skippable frames hide plain bytes, or run past the probe's bound, is
/// plain, so nothing newly refuses. An index a previous pass built opens the
/// file without building one, and a claim the file is plain is a mismatch. A
/// `CompressedFileSource` opens one only over a complete index.
#[tokio::test]
async fn recognition_reads_lz4_through_its_first_pass_behind_skippable_frames() {
    let payload = lz4_test_payload();
    let frame = lz4_frame(&payload);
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
        let Some(CompressionIndex::Lz4(built)) = first.dump().compression_index() else {
            panic!("{name}: a first pass answers an lz4 index");
        };
        assert!(built.is_complete() && built.has_windows(), "{name}");
        assert_eq!((built.spacing(), built.frame_count()), (CHECKPOINT_SPACING.get(), 1));

        let known = KnownCompression::Compressed(CompressionIndex::Lz4(built));
        let Recognized::Source(cached) =
            crate::open(&origin, known, &WindowStore::default()).await.unwrap()
        else {
            panic!("{name}: an lz4 file opens over its own index");
        };
        assert_eq!(&cached.read_range(1000, 64).await.unwrap()[..], &payload[1000..1064]);
        assert!(matches!(
            crate::open(&origin, KnownCompression::Plain, &WindowStore::default()).await.unwrap(),
            Recognized::Mismatch
        ));
        let refused = CompressedFileSource::open(&path).err().expect("refused");
        assert!(
            matches!(&refused, pgdt_core::Error::SourceNotReadable { why, .. } if why.contains("lz4")),
            "{name}: {refused}"
        );
    }

    let mut hidden = skippable(3, 10);
    hidden.extend(b"COPY public.t (a) FROM stdin;\n");
    let mut many = Vec::new();
    for nibble in 0..=crate::source::compressed::index::SKIPPABLE_PROBES as u8 + 1 {
        many.extend(skippable(nibble, 2));
    }
    many.extend(&frame);
    for (name, bytes) in [("plain behind", hidden), ("past the bound", many)] {
        let (_dir, path) = file_of(&bytes);
        let origin = Origin::local(&path);
        let probe = origin.probe().await.unwrap();
        assert!(!is_lz4(probe.behind_skippable()), "{name}");
        let Recognized::Source(plain) =
            crate::open(&origin, KnownCompression::Unknown, &WindowStore::default()).await.unwrap()
        else {
            panic!("{name}: claiming nothing is never a mismatch");
        };
        assert!(plain.dump().compression_index().is_none(), "{name}: read as plain");
        assert_eq!(&plain.read_range(0, bytes.len()).await.unwrap()[..], &bytes[..], "{name}");
    }
}

/// **An index is persisted as its checkpoints and read back as the same
/// index**, its provider left behind for the reader to attach; parts
/// `pgdt_lz4_seek` would refuse are undecodable rather than an index.
#[cfg(feature = "serde")]
#[test]
fn an_index_reads_back_as_its_checkpoints_and_refuses_parts_pgdt_lz4_seek_would() {
    let config = bincode::config::standard();
    let mut file = lz4_frame(&lz4_test_payload()[..300_000]);
    file.extend(lz4_frame(&lz4_test_payload()[..100_000]));
    let layout = held::indexed_in_memory(&file, SPACING);
    assert_eq!(layout.frame_count(), 2);
    let persisted = CompressionIndex::Lz4(layout.clone());
    let bytes = bincode::serde::encode_to_vec(&persisted, config).unwrap();
    let (back, _): (CompressionIndex, _) =
        bincode::serde::decode_from_slice(&bytes, config).unwrap();
    assert_eq!(back, persisted);
    let CompressionIndex::Lz4(back) = back else { panic!("an lz4 index") };
    assert!(!back.has_windows() && layout.has_windows());
    assert_eq!(back.frame_count(), 2);

    // The same parts claiming fewer frames than its checkpoints show.
    let largest = layout.index.largest_descriptor();
    let parts = pgdt_lz4_seek::Index::from_parts(
        layout.index.spacing(),
        layout.index.checkpoints().to_vec(),
        layout.index.parcel_starts().to_vec(),
        0,
        largest,
        layout.index.end(),
    );
    let refusal = parts.expect_err("pgdt_lz4_seek refuses the parts").to_string();
    let counting = |frames| {
        let index = pgdt_lz4_seek::Index::from_parts(
            layout.index.spacing(),
            vec![layout.index.checkpoints()[0]],
            vec![pgdt_lz4_seek::ParcelStart { plaintext: 0, offset: 0, crc: Some(0) }],
            frames,
            largest,
            Some(pgdt_lz4_seek::End { plaintext: 10, compressed: 20 }),
        )
        .unwrap();
        bincode::serde::encode_to_vec(Lz4Index { index, windows: None, spend: None }, config)
            .unwrap()
    };
    // The frame count is the one byte two counts' encodings differ in.
    let (mut bytes, two) = (counting(1), counting(2));
    let differ: Vec<usize> = (0..bytes.len()).filter(|&i| bytes[i] != two[i]).collect();
    assert_eq!(differ.len(), 1, "the frame count where the test expects it");
    bytes[differ[0]] = 0;
    let refused = bincode::serde::decode_from_slice::<Lz4Index, _>(&bytes, config)
        .expect_err("undecodable")
        .to_string();
    assert!(refused.contains(&refusal), "{refused}");
}

/// **A pallet decode is charged what the file's largest frame makes one
/// hold**, which its index states: a frame of 4 MiB blocks after one of
/// `pg_dump`'s 64 KiB blocks is charged as the larger, and both under the
/// bound a first pass is charged.
#[test]
fn a_pallet_decode_is_charged_the_files_largest_frame() {
    let payload = lz4_test_payload();
    let (compressed, layout) = lz4_indexed(&payload, SPACING);
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    let small = Lz4Codec::over(layout, stored).unwrap().lending_footprint();
    let window = pgdt_lz4_seek::WINDOW_SIZE as u64;
    assert_eq!(small, (64 << 10) * 2 + 4 + 2 * window, "pg_dump's frames");

    let mut file = lz4_frame(&payload);
    let info = lz4_flex::frame::FrameInfo::new().block_size(lz4_flex::frame::BlockSize::Max4MB);
    let mut encoder = lz4_flex::frame::FrameEncoder::with_frame_info(info, Vec::new());
    encoder.write_all(&payload[..300_000]).unwrap();
    file.extend(encoder.finish().unwrap());
    let layout = held::indexed_in_memory(&file, SPACING);
    let large = Lz4Codec::over(layout, file.len() as u64).unwrap().lending_footprint();
    assert_eq!(large, (4 << 20) * 2 + 4 + 2 * window, "the larger frame's, behind the first");
    assert!(large < pgdt_lz4_seek::DECODER_BYTES_MAX, "under the first pass's bound");
}

/// **What a cache keeps beside an index is the index's to say**: an lz4
/// index's every checkpoint has a window, read through its provider, and
/// one attached to the bare checkpoints reads the same windows.
#[test]
fn an_lz4_index_answers_its_window_section() {
    let (_, layout) = lz4_indexed(&lz4_test_payload(), SPACING);
    let index = CompressionIndex::Lz4(layout.clone());
    let count = index.window_count().expect("an lz4 index has windows");
    assert_eq!(count, layout.checkpoint_count());
    let windows: Vec<Vec<u8>> = (0..count)
        .map(|c| {
            let mut window = vec![0u8; index.window_len(c).unwrap()];
            index.read_window(c, &mut window).unwrap();
            window
        })
        .collect();
    assert!(windows[1..].iter().all(|w| w.len() == pgdt_lz4_seek::WINDOW_SIZE));
    let provider = layout.windows.clone().unwrap();
    let bare =
        CompressionIndex::Lz4(Lz4Index { index: layout.index.clone(), windows: None, spend: None });
    let attached = bare.with_windows(provider);
    for (c, window) in windows.iter().enumerate() {
        let mut read = vec![0u8; window.len()];
        attached.read_window(c, &mut read).unwrap();
        assert_eq!(&read, window, "checkpoint {c}");
    }
}

/// **`pg_dump -Fp --compress=lz4` writes one frame at every major that takes
/// it, of the shape [`lz4_frame`] writes** — 64 KiB linked blocks, no size
/// and no checks — holding the plain dump whole, so every test written over
/// `lz4_frame` reads the shape a user hands us. A regenerated fixture is not
/// compared with the committed `default.sql` (D69), so its framing and major
/// are what is checked.
#[test]
fn pg_dump_s_lz4_plain_dump_is_one_frame_of_the_shape_the_tests_write() {
    use std::io::Read as _;
    let written = pgdt_lz4_seek::Descriptor::read(&lz4_frame(b"x"), 0).unwrap();
    for version in pgdt_fixtures::COMPRESS_METHOD_VERSIONS {
        let path = pgdt_fixtures::lz4_fixture(version, "edge_cases", "compress-lz4");
        let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let descriptor = pgdt_lz4_seek::Descriptor::read(&file, 0).unwrap();
        assert_eq!(descriptor, written, "{}", path.display());
        assert!(descriptor.linked && descriptor.block_max == 64 << 10, "{}", path.display());
        assert_eq!(held::indexed_in_memory(&file, SPACING).frame_count(), 1, "{}", path.display());
        let mut dump = String::new();
        lz4_flex::frame::FrameDecoder::new(&file[..]).read_to_string(&mut dump).unwrap();
        assert!(dump.starts_with("--\n-- PostgreSQL database dump\n"), "{}", path.display());
        assert!(
            dump.contains(&format!("\n-- Dumped by pg_dump version {version}.")),
            "{}",
            path.display()
        );
        assert!(dump.contains("\n-- PostgreSQL database dump complete\n"), "{}", path.display());
    }
}
