use crate::source::compressed::CompressedFileSource;
use crate::test_support::*;
use crate::{
    BuiltOver, ByteRangeSource, CompressionIndex, Extent, KnownCompression, Origin, Recognized,
    Recommendation, WindowStore,
};

use super::*;

/// The spacing the tests coalesce at: several frames a pallet over the
/// payload, and several pallets.
const SPACING: NonZeroU64 = NonZeroU64::new(200 * 1024).unwrap();

/// The plaintext a test's frames hold: a few dozen frames' worth.
const FRAME: usize = 64 * 1024;

/// `path`'s seek table read at `spacing`.
fn read(path: &std::path::Path, spacing: NonZeroU64) -> Table {
    let stored = std::fs::metadata(path).unwrap().len();
    let named = path.display().to_string();
    read_table_spaced(&named, &DumpFile::open(path).unwrap(), stored, spacing).unwrap()
}

/// `file` with the byte at `at` changed.
fn flipped(file: &[u8], at: usize) -> tempfile::NamedTempFile {
    let mut damaged = file.to_vec();
    damaged[at] ^= 0x55;
    written(&damaged)
}

/// **A seekable file's index is read off its table**, with and without each
/// entry's checksum: complete, every pallet beginning at a frame with the
/// entries it spans as its window, read through the table, each pallet but the
/// last ending at the first frame past a multiple of the spacing, every frame
/// counted, and every pallet read back as
/// its plaintext through the source the index opens — exact and parallel
/// before any read, no pass run.
#[tokio::test]
async fn a_seekable_file_s_index_is_read_from_its_table() {
    let payload = zstd_test_payload();
    for checksums in [false, true] {
        let file = written(&zstd_seekable(&payload, FRAME, checksums));
        let Table::Read(index) = read(file.path(), SPACING) else { panic!("a table that holds") };

        assert!(index.is_complete(), "{checksums}");
        assert_eq!(CompressionIndex::Zstd(index.clone()).few_places(), None, "{checksums}");
        assert!(index.has_windows(), "the table rides beside the index");
        assert_eq!(index.uncompressed_size(), payload.len() as u64);
        assert_eq!(index.frame_count(), payload.len().div_ceil(FRAME) as u64);
        assert_eq!(index.largest_window(), Some(1024));
        assert!(index.pallet_count() > 2, "{} pallets", index.pallet_count());
        let entry = if checksums { 12 } else { 8 };
        let pallets: Vec<_> = index.pallet_ranges().collect();
        for (pallet, range) in pallets.iter().enumerate() {
            let frames = (range.end - range.start).div_ceil(FRAME as u64) as usize;
            assert_eq!(index.window_len(pallet), Some(frames * entry), "pallet {pallet}");
            let mut window = vec![0u8; frames * entry];
            index.read_window(pallet, &mut window).unwrap();
            let lengths =
                window.chunks(entry).map(|e| u32::from_le_bytes(e[4..8].try_into().unwrap()));
            assert_eq!(
                lengths.map(u64::from).sum::<u64>(),
                range.end - range.start,
                "pallet {pallet}"
            );
            if pallet + 1 < pallets.len() {
                let mark = (range.start / SPACING.get() + 1) * SPACING.get();
                assert!(
                    range.end >= mark && range.end - mark < FRAME as u64,
                    "{pallet}: {range:?}"
                );
            }
        }

        let source =
            CompressedFileSource::with_index(file.path(), CompressionIndex::Zstd(index.clone()))
                .unwrap();
        assert_eq!(source.extent().await.unwrap(), Extent::Exact(payload.len() as u64));
        let workers = num_cpus().min(pallets.len());
        assert!(
            matches!(source.default_workers(crate::RowWork::Passed), Recommendation::Workers(n) if n == workers)
        );
        for range in pallets {
            let got =
                source.read_range(range.start, (range.end - range.start) as usize).await.unwrap();
            assert!(got[..] == payload[range.start as usize..range.end as usize], "{range:?}");
        }
        source.complete_reads().await.unwrap();
    }
}

fn num_cpus() -> usize {
    std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get)
}

/// **Every head is its own frame's**, whether a read covers many — small
/// frames, a chunk's worth read at once — or one alone, frames compressing
/// to more than a chunk.
#[test]
fn every_head_read_is_its_own_frame_s() {
    let mut noise = vec![0u8; 3 * HEAD_SPAN as usize];
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    for byte in &mut noise {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        *byte = (state >> 56) as u8;
    }
    let text = zstd_test_payload();
    for (plaintext, frame) in [(&text, 4 * 1024), (&noise, HEAD_SPAN as usize + 4096)] {
        let bytes = zstd_seekable(plaintext, frame, false);
        let file = written(&bytes);
        let footer = bytes[bytes.len() - pgdt_zstd_seek::FOOTER_LEN..].try_into().unwrap();
        let footer = pgdt_zstd_seek::Footer::read(footer, bytes.len() as u64).unwrap().unwrap();
        let range = footer.table_range();
        let table = pgdt_zstd_seek::SeekTable::read(
            footer,
            &bytes[range.start as usize..range.end as usize],
        )
        .unwrap();
        let heads = heads(&DumpFile::open(file.path()).unwrap(), &table).unwrap();
        let expected: Vec<u8> = (0..table.entry_count())
            .flat_map(|entry| {
                let head = table.head(entry).unwrap();
                bytes[head.start as usize..head.end as usize].to_vec()
            })
            .collect();
        assert_eq!(heads, expected, "frames of {frame} bytes");
    }
}

/// **`open` reads a seekable file's table and builds no first pass**: the
/// source it hands back answers a complete index carrying its windows and an
/// exact extent before any read, as does `CompressedFileSource::open`, which
/// refuses a zstd file not in the seekable format by name.
#[tokio::test]
async fn open_reads_a_seekable_file_s_table() {
    let payload = zstd_test_payload();
    let file = written(&zstd_seekable(&payload, FRAME, true));
    let Recognized::Source(source) = crate::open(
        &Origin::local(file.path()),
        KnownCompression::Unknown,
        &WindowStore::default(),
    )
    .await
    .unwrap() else {
        panic!("claiming nothing is never a mismatch");
    };
    let Some(CompressionIndex::Zstd(index)) = source.dump().compression_index() else {
        panic!("a seekable file is opened over its zstd index");
    };
    assert!(index.is_complete() && index.has_windows());
    assert_eq!(source.extent().await.unwrap().exact(), Some(payload.len() as u64));
    let got = source.read_at_most(0, payload.len() + 1).await.unwrap();
    assert!(got[..] == payload[..]);

    let direct = CompressedFileSource::open(file.path()).unwrap();
    assert_eq!(direct.dump().compression_index(), Some(CompressionIndex::Zstd(index)));
    let streamed = written(&zstd_frame(&payload));
    let refused = CompressedFileSource::open(streamed.path()).err().unwrap().to_string();
    assert!(refused.contains("not in the seekable format"), "{refused}");
}

/// **A table that does not hold leaves the file to a first pass**, which
/// reads its frames and skips the table: one listing a frame at another
/// length, and one whose footer sets a reserved bit; and
/// `CompressedFileSource::open` refuses either by its table.
#[tokio::test]
async fn a_table_that_does_not_hold_is_left_to_a_first_pass() {
    let payload = zstd_test_payload();
    let bytes = zstd_seekable(&payload, FRAME, false);
    let entries = pgdt_zstd_seek::FOOTER_LEN + payload.len().div_ceil(FRAME) * 8;
    let first_entry = bytes.len() - entries;
    let footer_descriptor = bytes.len() - 5;
    for (at, what) in [(first_entry, "an entry's length"), (footer_descriptor, "a reserved bit")] {
        let file = flipped(&bytes, at);
        assert!(matches!(read(file.path(), SPACING), Table::Broken), "{what}");

        let Recognized::Source(source) = crate::open(
            &Origin::local(file.path()),
            KnownCompression::Unknown,
            &WindowStore::default(),
        )
        .await
        .unwrap() else {
            panic!("claiming nothing is never a mismatch");
        };
        assert!(source.extent().await.unwrap().exact().is_none(), "{what}: a first pass");
        let got = source.read_at_most(0, payload.len() + 1).await.unwrap();
        assert!(got[..] == payload[..], "{what}: the first pass reads every frame");

        let refused = CompressedFileSource::open(file.path()).err().unwrap().to_string();
        assert!(refused.contains("seek table does not hold"), "{what}: {refused}");
    }
}

/// **A frame header a first pass would refuse is refused at open**, read
/// with the table's though it is not the file's first: one naming a
/// dictionary, and one setting the reserved bit, each listed at its length
/// and cut short inside its header, its rest another entry's. A header that
/// reads, so cut short, leaves the file to a first pass.
#[test]
fn a_frame_header_a_pass_would_refuse_is_refused_at_open() {
    let payload = zstd_test_payload();
    let first = zstd_seekable(&payload[..FRAME], FRAME, false);
    let footer = pgdt_zstd_seek::FOOTER_LEN;
    let frame_len = first.len() - (8 + 8 + footer);
    let at = frame_len as u64;
    // The magic, a descriptor, a window, any dictionary ID, and a raw last
    // block of one byte.
    let named: &[u8] = &[0x28, 0xB5, 0x2F, 0xFD, 0x01, 0x00, 0x07, 0x09, 0x00, 0x00, b'x'];
    let reserved: &[u8] = &[0x28, 0xB5, 0x2F, 0xFD, 0x08, 0x00, 0x09, 0x00, 0x00, b'x'];
    let reads: &[u8] = &[0x28, 0xB5, 0x2F, 0xFD, 0x00, 0x00, 0x09, 0x00, 0x00, b'x'];
    let file = |second: &[u8], listed: &[usize]| {
        let mut bytes = first[..frame_len].to_vec();
        bytes.extend_from_slice(second);
        bytes.extend(0x184D_2A5Eu32.to_le_bytes());
        bytes.extend(((1 + listed.len()) as u32 * 8 + footer as u32).to_le_bytes());
        let seconds = listed.iter().map(|&compressed| (compressed, 1));
        for (compressed, plaintext) in std::iter::once((frame_len, FRAME)).chain(seconds) {
            bytes.extend((compressed as u32).to_le_bytes());
            bytes.extend((plaintext as u32).to_le_bytes());
        }
        bytes.extend((1 + listed.len() as u32).to_le_bytes());
        bytes.push(0);
        bytes.extend(pgdt_zstd_seek::SEEKABLE_MAGIC.to_le_bytes());
        written(&bytes)
    };
    let dictionary = pgdt_zstd_seek::Error::Dictionary { offset: at, id: 7 };
    let bit = pgdt_zstd_seek::Error::Header { offset: at, reason: "the reserved bit is set" };
    for (second, expected) in [(named, dictionary), (reserved, bit)] {
        for listed in [&[second.len()][..], &[5, second.len() - 5]] {
            let file = file(second, listed);
            let stored = file.as_file().metadata().unwrap().len();
            let refused = read_table("named", &DumpFile::open(file.path()).unwrap(), stored)
                .err()
                .unwrap_or_else(|| panic!("{expected} refused, listed {listed:?}"));
            assert_eq!(refused.codec_cause(), Some(&expected), "listed {listed:?}: {refused}");
        }
    }
    assert!(matches!(read(file(reads, &[reads.len()]).path(), SPACING), Table::Read(_)));
    let cut = file(reads, &[5, reads.len() - 5]);
    assert!(matches!(read(cut.path(), SPACING), Table::Broken), "listed shorter than its header");
}

/// **Each frame is held to its table's checksum by the decode**: a table
/// listing another checksum for a frame reads as an index, and the read
/// reaching that frame is refused.
#[tokio::test]
async fn a_frame_is_held_to_its_table_s_checksum() {
    let payload = zstd_test_payload();
    let bytes = zstd_seekable(&payload, FRAME, true);
    let entries = pgdt_zstd_seek::FOOTER_LEN + payload.len().div_ceil(FRAME) * 12;
    let second_checksum = bytes.len() - entries + 12 + 8;
    let file = flipped(&bytes, second_checksum);
    let Table::Read(index) = read(file.path(), SPACING) else { panic!("a table that holds") };
    let source =
        CompressedFileSource::with_index(file.path(), CompressionIndex::Zstd(index)).unwrap();
    let refused = source.read_range(0, payload.len()).await.expect_err("the frame's check");
    assert!(
        matches!(refused.codec_cause(), Some(pgdt_zstd_seek::Error::FrameCheck { .. })),
        "{refused}"
    );
}

/// What [`fetch_table`] makes of `bytes`, fetched through a source.
async fn fetched(bytes: &[u8]) -> Option<pgdt_zstd_seek::SeekTable> {
    let file = written(bytes);
    let source = crate::LocalFileSource::open(file.path()).unwrap();
    fetch_table("fetched", &source, bytes.len() as u64).await.unwrap()
}

/// **A fetched file's table is read for its first pass where it lists
/// checksums**, there being nothing else to hold the pass to: one listing
/// them is read, every frame its entry; one listing none, a file in no
/// seekable format and one too short for a footer are not; and a table that
/// does not hold — a reserved footer bit, its frame's length misstated — is
/// set aside.
#[tokio::test]
async fn a_fetched_file_s_table_is_read_where_it_lists_checksums() {
    let payload = zstd_test_payload();
    let frames = payload.len().div_ceil(FRAME);
    let listed = zstd_seekable(&payload, FRAME, true);
    let table = fetched(&listed).await.expect("a table listing checksums");
    assert_eq!(table.entry_count(), frames);

    assert!(fetched(&zstd_seekable(&payload, FRAME, false)).await.is_none(), "no checksum");
    assert!(fetched(&zstd_frame(&payload)).await.is_none(), "not seekable");
    assert!(fetched(&zstd_frame(&payload)[..4]).await.is_none(), "shorter than a footer");
    let table_len = 8 + frames * 12 + pgdt_zstd_seek::FOOTER_LEN;
    for (at, what) in
        [(listed.len() - 5, "a reserved bit"), (listed.len() - table_len + 4, "length")]
    {
        let mut damaged = listed.clone();
        damaged[at] ^= 0x04;
        assert!(fetched(&damaged).await.is_none(), "{what}");
    }
}
