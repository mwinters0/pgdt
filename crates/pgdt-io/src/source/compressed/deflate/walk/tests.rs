use std::io::Write;

use crate::source::compressed::CompressedFileSource;
use crate::source::compressed::deflate::GzipFirstPass;
use crate::source::compressed::{Feed, Named};
use crate::test_support::*;
use crate::{
    BuiltOver, ByteRangeSource, CompressionIndex, Extent, KnownCompression, LocalFileSource,
    OpenedDump, Origin, Recognized, WindowStore,
};

use super::*;

/// The spacing the tests coalesce at: several members a pallet over the
/// payload, and several pallets.
const SPACING: NonZeroU64 = NonZeroU64::new(128 * 1024).unwrap();

/// A payload of several hundred kilobytes, so BGZF writes it as a dozen or
/// more members.
fn payload() -> Vec<u8> {
    let mut payload = gzip_test_payload();
    payload.extend_from_slice(&gzip_test_payload());
    payload
}

/// `path` walked.
fn walked(path: &std::path::Path, spacing: NonZeroU64) -> Option<GzipIndex> {
    let stored = std::fs::metadata(path).unwrap().len();
    let named = path.display().to_string();
    walk_file_spaced(&named, &DumpFile::open(path).unwrap(), stored, spacing).unwrap()
}

/// **A BGZF file's index is read off its headers**: complete, every pallet
/// beginning at a member start with no window, pallets of at least the spacing
/// but the last, every member counted though only those beginning a pallet hold
/// a checkpoint, and every pallet read back as its plaintext through the source
/// the index opens.
#[tokio::test]
async fn a_bgzf_file_is_walked_into_its_index() {
    let payload = payload();
    let file = bgzf_compress(&payload);
    let pulled = walked(file.path(), SPACING).unwrap();
    let every_member = walked(file.path(), NonZeroU64::MIN).unwrap();

    assert!(pulled.is_complete());
    assert_eq!(CompressionIndex::Gzip(pulled.clone()).few_places(), None);
    assert_eq!(pulled.uncompressed_size(), payload.len() as u64);
    assert!(pulled.pallet_count() > 2, "{} pallets", pulled.pallet_count());
    assert_eq!(pulled.member_count(), every_member.checkpoint_count());
    assert!(pulled.member_count() > pulled.pallet_count());
    let pallets: Vec<_> = pulled.pallet_ranges().collect();
    for (pallet, range) in pallets.iter().enumerate() {
        assert_eq!(pulled.window_len(pallet), Some(0), "pallet {pallet} begins at a member");
        if pallet + 1 < pallets.len() {
            assert!(range.end - range.start >= SPACING.get(), "pallet {pallet}: {range:?}");
        }
    }

    let source =
        CompressedFileSource::with_index(file.path(), CompressionIndex::Gzip(pulled)).unwrap();
    for range in pallets {
        let got = source.read_range(range.start, (range.end - range.start) as usize).await.unwrap();
        assert!(got[..] == payload[range.start as usize..range.end as usize], "{range:?}");
    }
}

/// **A first pass over a BGZF file builds the walk's index**, on both feeds —
/// the fetched arm's way to it, which reads the file once — and so does one
/// stopped halfway and resumed from the index it had, on the other feed: the
/// same pallets of whole members, every member counted, no window placed.
#[tokio::test]
async fn a_first_pass_over_a_bgzf_file_builds_the_walk_s_index() {
    let payload = payload();
    let file = bgzf_compress(&payload);
    let walk = walked(file.path(), SPACING).unwrap();
    let stored = std::fs::metadata(file.path()).unwrap().len();
    let feed = |name: &str| match name {
        "pulled" => Feed::file(file.path()).unwrap(),
        _ => Feed::Fetched(LocalFileSource::open(file.path()).unwrap().into()),
    };
    let index_of = |dump: &OpenedDump| match dump.compression_index() {
        Some(CompressionIndex::Gzip(index)) => index,
        other => panic!("a gzip first pass answers a gzip index, not {other:?}"),
    };
    let named = Named::from(Origin::local(file.path()).to_string());
    let store = WindowStore::default();
    for (first, then) in [("pulled", "fetched"), ("fetched", "pulled")] {
        let pass =
            GzipFirstPass::spaced(named.clone(), feed(first), stored, SPACING, &store).unwrap();
        let whole = pass.read_at_most(0, payload.len() + 1).await.unwrap();
        assert!(whole[..] == payload[..], "{first}");
        assert_eq!(pass.extent().await.unwrap(), Extent::Exact(payload.len() as u64));
        assert_eq!(index_of(pass.dump()), walk, "{first}: the walk's index");

        let pass =
            GzipFirstPass::spaced(named.clone(), feed(first), stored, SPACING, &store).unwrap();
        let half = pass.read_range(0, payload.len() / 2).await.unwrap();
        let partial = index_of(pass.dump());
        assert!(!partial.is_complete() && partial.pallet_count() >= 1, "{first}");
        assert!(partial.member_count() > partial.checkpoint_count(), "{first}: members counted");
        let resumed =
            GzipFirstPass::resumed(named.clone(), feed(then), stored, partial, &store).unwrap();
        let from = half.len() as u64;
        let rest = resumed.read_at_most(from, payload.len()).await.unwrap();
        assert!(rest[..] == payload[half.len()..], "{first} then {then}");
        let built = index_of(resumed.dump());
        assert_eq!(built, walk, "{first} then {then}: the walk's index");
        assert!((0..built.checkpoint_count()).all(|c| built.window_len(c) == Some(0)));
    }
}

/// **The walk reads ahead**: one read a chunk, never one a member.
#[test]
fn a_walk_reads_a_chunk_at_a_time() {
    let mut payload = Vec::new();
    while payload.len() < 3 * WALK_CHUNK as usize {
        payload.extend_from_slice(&gzip_test_payload());
    }
    let file = std::fs::read(bgzf_compress(&payload).path()).unwrap();
    let mut walk = Walking::begin("bgzf", file.len() as u64, SPACING);
    let (mut reads, mut members) = (0, None);
    while members.is_none() {
        let (offset, len) = walk.next_read();
        assert!(len as u64 <= WALK_CHUNK.max(pgdt_gzip_seek::BGZF_HEADER_LEN as u64 + 4));
        reads += 1;
        let end = (offset as usize + len).min(file.len());
        if let ControlFlow::Break(walked) = walk.supply(offset, &file[offset as usize..end]) {
            members = Some(walked.unwrap().member_count());
        }
    }
    let chunks = file.len().div_ceil(WALK_CHUNK as usize);
    assert!(reads <= chunks + 1, "{reads} reads over {chunks} chunks");
    assert!(members.unwrap() > 4 * reads, "{members:?} members in {reads} reads");
}

/// A BGZF file followed by `tail`, as one file.
fn bgzf_then(payload: &[u8], tail: &[u8]) -> tempfile::NamedTempFile {
    let mut bytes = std::fs::read(bgzf_compress(payload).path()).unwrap();
    bytes.extend_from_slice(tail);
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(&bytes).unwrap();
    file.flush().unwrap();
    file
}

/// **A chain that breaks leaves the file to a first pass**: a BGZF file
/// followed by a member that is not BGZF's — gzip of several members, which
/// `open` then reads whole by its first pass — and one cut short inside a
/// member.
#[tokio::test]
async fn a_broken_chain_is_left_to_a_first_pass() {
    let payload = payload();
    let single = std::fs::read(gzip_compress(b"and a member that is not BGZF's\n").path()).unwrap();
    let mixed = bgzf_then(&payload, &single);
    let whole = std::fs::read(bgzf_compress(&payload).path()).unwrap();
    let mut cut = tempfile::NamedTempFile::new().unwrap();
    cut.write_all(&whole[..whole.len() / 2]).unwrap();
    cut.flush().unwrap();
    assert!(walked(mixed.path(), SPACING).is_none(), "a mixed file");
    assert!(walked(cut.path(), SPACING).is_none(), "a file cut short");

    let Recognized::Source(source) = crate::open(
        &Origin::local(mixed.path()),
        KnownCompression::Unknown,
        &WindowStore::default(),
    )
    .await
    .unwrap() else {
        panic!("claiming nothing is never a mismatch");
    };
    assert!(source.extent().await.unwrap().exact().is_none(), "a first pass, its end open");
    let mut expected = payload.clone();
    expected.extend_from_slice(b"and a member that is not BGZF's\n");
    let got = source.read_at_most(0, expected.len() + 1).await.unwrap();
    assert!(got[..] == expected[..], "the first pass reads every member");
}

/// **`CompressedFileSource::open` refuses a broken chain by the chain**, not
/// as a file that is not BGZF: an embedder opening one directly hears why
/// without the walk's warning, and a file whose first member is not BGZF's is
/// still refused as "not BGZF".
#[test]
fn a_broken_chain_is_refused_by_name() {
    let payload = payload();
    let single = std::fs::read(gzip_compress(b"and a member that is not BGZF's\n").path()).unwrap();
    let mixed = bgzf_then(&payload, &single);
    let whole = std::fs::read(bgzf_compress(&payload).path()).unwrap();
    let mut cut = tempfile::NamedTempFile::new().unwrap();
    cut.write_all(&whole[..whole.len() / 2]).unwrap();
    cut.flush().unwrap();
    for (broken, what) in [(mixed.path(), "a mixed file"), (cut.path(), "a file cut short")] {
        let refused = CompressedFileSource::open(broken).err().unwrap().to_string();
        assert!(refused.contains("chain of members does not hold"), "{what}: {refused}");
        assert!(!refused.contains("not BGZF,"), "{what}: {refused}");
    }
    let plain = gzip_compress(&payload);
    let refused = CompressedFileSource::open(plain.path()).err().unwrap().to_string();
    assert!(refused.contains("not BGZF"), "{refused}");
    assert!(!refused.contains("chain"), "{refused}");
}

/// **`open` walks a BGZF file and builds no first pass**: the source it hands
/// back answers a complete index and an exact extent before any read, as
/// does `CompressedFileSource::open`, which refuses a single member by name.
#[tokio::test]
async fn open_walks_a_bgzf_file() {
    let payload = payload();
    let file = bgzf_compress(&payload);
    let Recognized::Source(source) = crate::open(
        &Origin::local(file.path()),
        KnownCompression::Unknown,
        &WindowStore::default(),
    )
    .await
    .unwrap() else {
        panic!("claiming nothing is never a mismatch");
    };
    let Some(CompressionIndex::Gzip(index)) = source.dump().compression_index() else {
        panic!("a BGZF file is opened over its gzip index");
    };
    assert!(index.is_complete());
    assert_eq!(source.extent().await.unwrap().exact(), Some(payload.len() as u64));

    let direct = CompressedFileSource::open(file.path()).unwrap();
    assert_eq!(direct.dump().compression_index(), Some(CompressionIndex::Gzip(index)));
    let single = gzip_compress(&payload);
    let refused = CompressedFileSource::open(single.path()).err().unwrap();
    assert!(refused.to_string().contains("not BGZF"), "{refused}");
}
