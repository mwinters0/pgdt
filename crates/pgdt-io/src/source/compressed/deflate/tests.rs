use std::num::NonZeroU64;

use crate::memory::DEFAULT_MEMORY_BUDGET;
use crate::source::compressed::charge::{StreamCharge, StreamCost};
use crate::source::local::DumpFile;
use crate::test_support::*;
use crate::{
    ByteRangeSource, CompressedFileSource, Extent, FetchedCompressedSource, KnownCompression,
    LocalFileSource, Origin, OwnedSource, Parallelism, Recognized, WindowStore,
};

use super::*;

/// The spacing the tests index at: a few dozen pallets over the payload, each
/// past several deflate blocks.
const SPACING: u64 = 32 * 1024;

/// **A pallet of the spacing is declined whole-block decode under the
/// default budget, as an ordinary `.xz` block is** (`docs/design/
/// decisions.md`, "D3", "D113"): a library caller stating no budget
/// reads a single member's pallets piecewise. Asserted with no decoder
/// charged, so it holds whatever the inflater's footprint (D113).
#[test]
fn the_default_budget_declines_a_pallet_of_the_spacing() {
    let parcel = usize::try_from(CHECKPOINT_SPACING.get()).unwrap();
    let charge = StreamCharge::over(bare_holdings().decoding(), StreamCost::of(Some(parcel), 0, 0));
    let chunk = crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES as u64;
    assert!(!charge.affordable(chunk, DEFAULT_MEMORY_BUDGET));
}

/// **The checkpoints are held at a stated cost per entry** — what is left of
/// `KD26` for gzip, an index the size of its offsets: a checkpoint is its
/// plaintext offset, its bit and its kind with its window's length, a parcel
/// start its plaintext offset, its bit and its parcel's checks, and a change to
/// `pgdt_gzip_seek` growing either fails here rather than silently moving the
/// account.
#[test]
fn a_checkpoint_is_held_at_a_stated_cost() {
    assert_eq!(std::mem::size_of::<pgdt_gzip_seek::Checkpoint>(), 24);
    assert_eq!(std::mem::size_of::<pgdt_gzip_seek::ParcelStart>(), 32);
}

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
/// file order, tiling the plaintext, each compressed extent reaching its
/// checks, each decoded whole to its plaintext over a source that lends and
/// over one that does not.
#[test]
fn the_codecs_pallets_are_the_indexs_pallets() {
    let payload = gzip_test_payload();
    let (compressed, layout) = gzip_indexed(&payload, SPACING);
    let file = DumpFile::open(compressed.path()).unwrap();
    let stored_size = file.metadata().unwrap().len();
    let codec = DeflateCodec::over(layout.clone(), stored_size).unwrap();

    assert_eq!(codec.name(), "gzip");
    assert_eq!(codec.index(), CompressionIndex::Gzip(layout));
    assert_eq!(codec.plaintext_size(), payload.len() as u64);
    assert_eq!(codec.compressed_size(), stored_size);
    assert!(codec.pallet_count() > 2, "{} pallets", codec.pallet_count());
    let pallets: Vec<_> = (0..codec.pallet_count()).map(|i| codec.plaintext(i).unwrap()).collect();
    assert_eq!(pallets.first().map(|u| u.start), Some(0));
    assert!(pallets.windows(2).all(|w| w[0].end == w[1].start), "{pallets:?}");
    assert_eq!(pallets.last().map(|u| u.end), Some(codec.plaintext_size()));
    assert!(pallets[..pallets.len() - 1].iter().all(|u| u.end - u.start >= SPACING), "{pallets:?}");
    assert_eq!(codec.plaintext(codec.pallet_count()), None);
    assert_eq!(codec.pallets_in(pallets[1].start..pallets[1].start + 1), 1..2);
    assert_eq!(codec.pallets_in(pallets[1].start - 1..pallets[2].start + 1), 0..3);
    assert!(codec.pallets_in(codec.plaintext_size()..codec.plaintext_size() + 1).is_empty());
    let widest = (0..codec.pallet_count())
        .map(|i| codec.compressed(i).map(|c| c.end - c.start).unwrap())
        .max();
    assert_eq!(codec.parcels().count(), codec.pallet_count(), "a pallet a parcel");
    // A parcel's extent reaches back over what a decode stopped before its
    // start may still read, a pallet's first parcel's too.
    let lagged = (0..codec.pallet_count())
        .map(|i| codec.compressed(i).map(|c| c.end - c.start.saturating_sub(STOP_LAG)).unwrap())
        .max();
    assert_eq!(lagged, Some(codec.parcels().widest_compressed()));
    assert!(widest < lagged);
    let largest = pallets.iter().map(|u| u.end - u.start).max();
    assert_eq!(largest, Some(codec.index().largest_pallet()));
    assert!(codec.pulling_footprint() > codec.lending_footprint(), "the input chunk");

    // Every pallet decoded whole, pulled from the file and fed from bytes lent.
    let lent = Lent(std::fs::read(compressed.path()).unwrap());
    for (pallet, range) in pallets.iter().enumerate() {
        let want = &payload[range.start as usize..range.end as usize];
        let mut out = vec![0u8; want.len()];
        codec.decode(pallet, &file, &mut out).unwrap();
        assert_eq!(out, want, "pallet {pallet}, pulled");
        out.fill(0);
        codec.decode(pallet, &lent, &mut out).unwrap();
        assert_eq!(out, want, "pallet {pallet}, lent");
    }
}

/// **An index that does not describe the file is refused as such**, the
/// error [`refuses_index`] names and recognition turns into a mismatch; an
/// incomplete index, or one handed in with nowhere to read its windows, is a
/// caller's error instead, and no claim about the file.
#[test]
fn an_index_for_another_file_is_refused_as_not_describing_it() {
    let (compressed, layout) = gzip_indexed(&gzip_test_payload(), SPACING);
    let stored_size = std::fs::metadata(compressed.path()).unwrap().len();

    let error = DeflateCodec::over(layout.clone(), stored_size + 1).err().expect("refused");
    assert!(refuses_index(&error), "{error}");
    assert!(error.to_string().starts_with("gzip error: "), "{error}");

    let bare = GzipIndex { index: layout.index.clone(), windows: None, spend: None };
    let error = DeflateCodec::over(bare, stored_size).err().expect("no windows");
    assert!(!refuses_index(&error), "{error}");

    let file = std::fs::read(compressed.path()).unwrap();
    let mut pass = pgdt_gzip_seek::Forward::new(
        pgdt_gzip_seek::Framing::Gzip,
        NonZeroU64::new(SPACING).unwrap(),
    )
    .unwrap();
    let mut out = vec![0u8; 4096];
    pass.read(&file, &mut out).unwrap();
    let partial = GzipIndex { index: pass.index(), windows: layout.windows.clone(), spend: None };
    assert!(!partial.is_complete());
    let error = DeflateCodec::over(partial, stored_size).err().expect("incomplete");
    assert!(!refuses_index(&error), "{error}");
}

/// The payload's gzip file with one byte inside pallet `pallet`'s deflate data
/// flipped, and the index of the intact file.
fn damaged(pallet: usize) -> (Vec<u8>, tempfile::NamedTempFile, GzipIndex) {
    let payload = gzip_test_payload();
    let (compressed, layout) = gzip_indexed(&payload, SPACING);
    let range = layout.task(pallet).compressed_range();
    let mut bytes = std::fs::read(compressed.path()).unwrap();
    bytes[((range.start + range.end) / 2) as usize] ^= 0x55;
    std::fs::write(compressed.path(), &bytes).unwrap();
    (payload, compressed, layout)
}

/// **A damaged pallet is refused, never read as other bytes**: whichever check
/// meets it first — the inflater's, the pallet's own CRC-32 or the index's
/// placement — the decode is a gzip codec error.
#[test]
fn a_damaged_pallet_is_refused() {
    let (_, compressed, layout) = damaged(1);
    let file = DumpFile::open(compressed.path()).unwrap();
    let codec = DeflateCodec::over(layout, file.metadata().unwrap().len()).unwrap();
    let len = codec.plaintext(1).map(|u| u.end - u.start).unwrap() as usize;
    let error = codec.decode(1, &file, &mut vec![0u8; len]).expect_err("refused");
    assert!(error.codec_cause::<pgdt_gzip_seek::Error>().is_some(), "{error}");
    // Its neighbours are untouched.
    let len = codec.plaintext(0).map(|u| u.end - u.start).unwrap() as usize;
    codec.decode(0, &file, &mut vec![0u8; len]).unwrap();
}

/// **A read of the dump failing as a pallet decodes names the dump**: the
/// gzip adapter's `?` hands back the [`Error::File`] the read carried, so no
/// codec's message stands between the user and the path.
#[test]
fn a_failing_read_of_the_dump_names_it() {
    let (compressed, layout) = gzip_indexed(&gzip_test_payload(), SPACING);
    let codec =
        DeflateCodec::over(layout, std::fs::metadata(compressed.path()).unwrap().len()).unwrap();
    let unreadable = DumpFile::unreadable(compressed.path());
    let len = codec.plaintext(1).map(|u| u.end - u.start).unwrap() as usize;
    let error = codec.decode(1, &unreadable, &mut vec![0u8; len]).expect_err("refused");
    let Error::File { doing, path, .. } = &error else { panic!("not named: {error:?}") };
    assert_eq!((*doing, path.as_path()), ("read the dump at", compressed.path()));
}

/// Both ways to a gzip file's bytes over an index handed in: the local file
/// and the same file fetched through a plain source.
async fn arms(path: &std::path::Path, layout: &GzipIndex) -> [crate::OwnedSource; 2] {
    let local = CompressedFileSource::with_index(path, CompressionIndex::Gzip(layout.clone()));
    let transport = OwnedSource::from(LocalFileSource::open(path).unwrap());
    let stored_size = transport.dump().identity().stored_size().await.unwrap();
    let fetched = FetchedCompressedSource::with_index(
        &transport,
        stored_size,
        CompressionIndex::Gzip(layout.clone()),
    );
    [local.unwrap().into(), fetched.unwrap().into()]
}

/// **One file, every arm, one answer**: a gzip file read through its index is
/// its plaintext on the local and the fetched arm, decoding whole pallets where
/// the budget holds one and in pieces where it does not — in reads that land
/// inside a pallet, straddle a checkpoint and span several, forward and back.
#[tokio::test]
async fn a_gzip_file_read_through_its_index_is_its_plaintext_on_every_arm() {
    let payload = gzip_test_payload();
    let (compressed, layout) = gzip_indexed(&payload, SPACING);
    let starts: Vec<u64> = layout.pallet_ranges().map(|u| u.start).collect();
    for budget in [None, Some(1)] {
        for source in arms(compressed.path(), &layout).await {
            let parallelism = Parallelism::Serial { memory_bytes: budget };
            read_under(&source, parallelism);
            // The arm under test, asserted through the trait the planner
            // reads, the piecewise arm advising one partition
            // (`docs/design/decisions.md`, "D73").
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
                Some(CompressionIndex::Gzip(layout.clone()))
            );
            assert_eq!(
                source.dump().identity().stored_size().await.unwrap(),
                std::fs::metadata(compressed.path()).unwrap().len()
            );
            let mut offset = 0u64;
            for len in [100usize, 40_000, 3000, 70_000, 1] {
                let at = offset as usize;
                let got = source.read_range(offset, len).await.unwrap();
                assert_eq!(&got[..], &payload[at..at + len], "at {offset}, budget {budget:?}");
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
        assert!(error.codec_cause::<pgdt_gzip_seek::Error>().is_some(), "{error}");
        source.complete_reads().await.unwrap();
    }
}

/// **The parcel path cuts at checkpoints**: a source whose budget holds a
/// pallet advises partitions at the pallets' starts, as an `.xz` one does at its
/// blocks'.
#[tokio::test]
async fn a_gzip_file_partitions_at_its_checkpoints() {
    let payload = gzip_test_payload();
    let (compressed, layout) = gzip_indexed(&payload, SPACING);
    let starts: Vec<u64> = layout.pallet_ranges().map(|u| u.start).collect();
    let source =
        CompressedFileSource::with_index(compressed.path(), CompressionIndex::Gzip(layout))
            .unwrap();
    let advice =
        source.partitions(0..payload.len() as u64, crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES, 64 << 20);
    let crate::PartitionBoundaries::At(cuts) = advice.boundaries() else {
        panic!("a parcel-path source cuts at its pallets: {advice:?}");
    };
    assert!(cuts.iter().all(|cut| starts.contains(cut)), "{cuts:?} against {starts:?}");
}

/// **Recognition knows gzip by its magic**: an index a previous pass built
/// opens the file without building one, an index for another file or a claim
/// that the file is plain is a mismatch, and with nothing known the file opens
/// for its first pass, which builds a complete index at the shipped spacing
/// with its windows. A `CompressedFileSource` opens one only over a complete
/// index.
#[tokio::test]
async fn recognition_reads_gzip_through_an_index_or_its_first_pass() {
    let payload = gzip_test_payload();
    let (compressed, layout) = gzip_indexed(&payload, SPACING);
    let origin = Origin::local(compressed.path());

    let known = KnownCompression::Compressed(CompressionIndex::Gzip(layout));
    let Recognized::Source(source) =
        crate::open(&origin, known, &WindowStore::default()).await.unwrap()
    else {
        panic!("a gzip file opens over its own index");
    };
    assert_eq!(&source.read_range(0, 64).await.unwrap()[..], &payload[..64]);

    let (other, other_layout) = gzip_indexed(&payload[..payload.len() / 2], SPACING);
    drop(other);
    let foreign = KnownCompression::Compressed(CompressionIndex::Gzip(other_layout));
    assert!(matches!(
        crate::open(&origin, foreign, &WindowStore::default()).await.unwrap(),
        Recognized::Mismatch
    ));
    // A zlib stream's index of the file's very length is of no gzip file.
    let (_, stream) = zlib_indexed(&payload, SPACING);
    let index = &stream.index;
    let stored = std::fs::metadata(compressed.path()).unwrap().len();
    let end = pgdt_gzip_seek::End { compressed: stored, ..index.end().unwrap() };
    let index = pgdt_gzip_seek::Index::from_parts(
        index.framing(),
        index.spacing(),
        index.checkpoints().to_vec(),
        index.parcel_starts().to_vec(),
        index.member_count(),
        Some(end),
    );
    let stream = GzipIndex { index: index.unwrap(), ..stream };
    let known = KnownCompression::Compressed(CompressionIndex::Gzip(stream));
    assert!(matches!(
        crate::open(&origin, known, &WindowStore::default()).await.unwrap(),
        Recognized::Mismatch
    ));
    assert!(matches!(
        crate::open(&origin, KnownCompression::Plain, &WindowStore::default()).await.unwrap(),
        Recognized::Mismatch
    ));

    let Recognized::Source(first) =
        crate::open(&origin, KnownCompression::Unknown, &WindowStore::default()).await.unwrap()
    else {
        panic!("claiming nothing is never a mismatch");
    };
    assert_eq!(first.extent().await.unwrap(), Extent::Open { at_least: 0 });
    let read = first.read_at_most(0, payload.len() + 1).await.unwrap();
    assert_eq!(&read[..], &payload[..]);
    assert_eq!(first.extent().await.unwrap(), Extent::Exact(payload.len() as u64));
    let Some(CompressionIndex::Gzip(built)) = first.dump().compression_index() else {
        panic!("a first pass answers a gzip index");
    };
    assert!(built.is_complete() && built.has_windows());
    assert_eq!(built.spacing(), CHECKPOINT_SPACING.get());

    let refused = CompressedFileSource::open(compressed.path()).err().expect("refused");
    assert!(
        matches!(&refused, pgdt_core::Error::SourceNotReadable { why, .. } if why.contains("gzip")),
        "{refused}"
    );
}

/// **An index is persisted as its checkpoints and read back as the same
/// index**, its provider left behind for the reader to attach; parts
/// `pgdt_gzip_seek` would refuse are undecodable rather than an index, so a damaged
/// cache never hands one out. A zlib stream's keeps its framing and every
/// parcel's Adler-32, and in the other framing is no index.
#[cfg(feature = "serde")]
#[test]
fn an_index_reads_back_as_its_checkpoints_and_refuses_parts_pgdt_gzip_seek_would() {
    let config = bincode::config::standard();
    let payload = gzip_test_payload();
    for (zlib, (_, layout)) in
        [(false, gzip_indexed(&payload, SPACING)), (true, zlib_indexed(&payload, SPACING))]
    {
        let persisted = CompressionIndex::Gzip(layout.clone());
        let bytes = bincode::serde::encode_to_vec(&persisted, config).unwrap();
        let (back, _): (CompressionIndex, _) =
            bincode::serde::decode_from_slice(&bytes, config).unwrap();
        assert_eq!(back, persisted);
        let CompressionIndex::Gzip(back) = back else { panic!("a gzip index") };
        assert!(!back.has_windows() && layout.has_windows());
        assert_eq!(back.is_zlib(), zlib);
        assert!(back.parcel_count() > 2);
        let adler = |s: &pgdt_gzip_seek::ParcelStart| s.check.unwrap().adler;
        assert!(back.index.parcel_starts().iter().all(|s| adler(s).is_some() == zlib));

        let mut parts = checkpoints::Parts::of(&layout, 0);
        parts.framing = if zlib { checkpoints::Framing::Gzip } else { checkpoints::Framing::Zlib };
        assert!(parts.index().is_err(), "zlib {zlib}: read in the other framing");
    }

    // The persisted parts, whole, with a first checkpoint past the file's
    // start: well-formed input that only `from_parts` refuses.
    let spacing = NonZeroU64::new(SPACING).unwrap();
    let damaged = checkpoints::Parts {
        framing: checkpoints::Framing::Gzip,
        spacing,
        checkpoints: vec![checkpoints::Point { plaintext: 1, bit: 0, window: None, symbol: None }],
        parcel_starts: Vec::new(),
        members: 1,
        end: Some(checkpoints::End { plaintext: 10, compressed: 20 }),
        spend: None,
    };
    let refusal = pgdt_gzip_seek::Index::from_parts(
        pgdt_gzip_seek::Framing::Gzip,
        spacing,
        vec![pgdt_gzip_seek::Checkpoint {
            plaintext: 1,
            bit: 0,
            start: pgdt_gzip_seek::Start::Member,
        }],
        Vec::new(),
        1,
        Some(pgdt_gzip_seek::End { plaintext: 10, compressed: 20 }),
    )
    .expect_err("pgdt_gzip_seek refuses the parts")
    .to_string();
    let bytes = bincode::serde::encode_to_vec(&damaged, config).unwrap();
    let refused = bincode::serde::decode_from_slice::<GzipIndex, _>(&bytes, config)
        .expect_err("undecodable")
        .to_string();
    assert!(refused.contains(&refusal), "{refused}");
}

/// **`pg_dump`'s own `-Z` output reads through its index** at every routine
/// major, on both arms, as the plaintext another decoder makes of it.
#[tokio::test]
async fn pg_dump_s_compressed_dump_reads_through_its_index() {
    use std::io::Read;
    for version in pgdt_fixtures::VERSIONS {
        let path = pgdt_fixtures::gzip_fixture(version, "edge_cases", "compress");
        let file = std::fs::read(&path).unwrap();
        let mut plaintext = Vec::new();
        flate2::read::GzDecoder::new(&file[..]).read_to_end(&mut plaintext).unwrap();
        let layout = held::indexed_in_memory(&file, 1024);
        for source in arms(&path, &layout).await {
            let got = source.read_range(0, plaintext.len()).await.unwrap();
            assert_eq!(&got[..], &plaintext[..], "{}", path.display());
            source.complete_reads().await.unwrap();
        }
    }
}
