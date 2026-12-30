use crate::source::compressed::first_pass::codec::Decode;
use crate::source::compressed::{CompressionIndex, GzipIndex, zlib_indexed_in_memory};
use crate::test_support::*;
use crate::{BuiltOver, ByteRangeSource, Extent, LocalFileSource, OpenedDump, Recommendation};

use super::*;

/// The spacing the tests place checkpoints at: a dozen pallets over the
/// payload.
const SPACING: NonZeroU64 = NonZeroU64::new(200 * 1024).unwrap();

/// `bytes` as a zlib stream at `level`: 0 stored blocks, 1 one static block,
/// 6 `pg_dump`'s.
fn stream_at(bytes: &[u8], level: u32) -> Vec<u8> {
    use std::io::Write;
    let level = flate2::Compression::new(level);
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), level);
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

/// The two feeds a pass reads through: `path` pulled from, and fetched.
fn feeds(path: &std::path::Path) -> [Feed; 2] {
    let fetched = Feed::Fetched(LocalFileSource::open(path).unwrap().into());
    [Feed::file(path).unwrap(), fetched]
}

fn spaced(feed: Feed, end: u64) -> ZlibFirstPass {
    let store = WindowStore::default().unbudgeted();
    ZlibFirstPass::spaced("zlib".into(), feed, Some(end), SPACING, &store).unwrap()
}

fn index_of(dump: &OpenedDump) -> GzipIndex {
    match dump.compression_index() {
        Some(CompressionIndex::Gzip(index)) => index,
        other => panic!("a zlib first pass answers a gzip index, not {other:?}"),
    }
}

/// Every window `index` holds, read through its provider.
fn windows_of(index: &GzipIndex) -> Vec<Vec<u8>> {
    let window = |c| {
        let mut window = vec![0u8; index.window_len(c).unwrap()];
        index.read_window(c, &mut window).unwrap();
        window
    };
    (0..index.checkpoint_count()).map(window).collect()
}

/// **A first pass reads the stream and builds the index a forward pass over it
/// builds**, on both feeds and whatever blocks its writer made: its framing
/// zlib's, every parcel's Adler-32 beside its CRC-32, and every checkpoint's
/// window read back; a read behind the frontier decodes a closed pallet or the
/// open one, and the source it hands over to reads each pallet from its
/// checkpoint.
#[tokio::test]
async fn a_first_pass_reads_the_stream_and_builds_its_index() {
    let payload = lz4_test_payload();
    for level in [0, 1, 6] {
        let stream = stream_at(&payload, level);
        let expected = zlib_indexed_in_memory(&stream, SPACING.get());
        assert!(expected.pallet_count() > 5, "level {level}");
        let file = written(&stream);
        for feed in feeds(file.path()) {
            let pass = spaced(feed, stream.len() as u64);
            assert_eq!(
                pass.default_workers(crate::RowWork::Passed),
                Recommendation::Workers(1),
                "level {level}"
            );
            let half = payload.len() / 2;
            let read = pass.read_range(0, half).await.unwrap();
            assert!(read[..] == payload[..half], "level {level}");
            let partial = index_of(pass.dump());
            let open = partial.pallet_ranges().last().unwrap().end as usize;
            assert!(!partial.is_complete() && open < half, "level {level}");
            for (at, closed) in [(open + 10, false), (1000, true), (open - 50_000, true)] {
                let read = pass.read_range(at as u64, 100).await.unwrap();
                assert!(read[..] == payload[at..at + 100], "level {level}: at {at}");
                assert_eq!(pass.lock().behind_is_closed(), Some(closed), "level {level}: at {at}");
            }
            let rest = pass.read_at_most(half as u64, payload.len()).await.unwrap();
            assert!(rest[..] == payload[half..], "level {level}");
            pass.complete_reads().await.unwrap();

            assert_eq!(pass.extent().await.unwrap(), Extent::Exact(payload.len() as u64));
            let built = index_of(pass.dump());
            assert_eq!(built, expected, "level {level}");
            assert!(built.is_zlib(), "level {level}");
            assert!(windows_of(&built) == windows_of(&expected), "level {level}");
            for at in (0..payload.len() - 100).step_by(130_001).rev() {
                let read = pass.read_range(at as u64, 100).await.unwrap();
                assert!(read[..] == payload[at..at + 100], "level {level}: at {at}");
            }
        }
    }
}

/// **A pass fails where the stream does**: at a trailer that does not match,
/// at bytes after it and at a cut inside it, the last alone the stream ending
/// inside itself, and any read past there names the earlier failure.
#[tokio::test]
async fn a_pass_fails_where_the_stream_does() {
    let payload = lz4_test_payload();
    let stream = zlib_stream(&payload);
    let mut mismatched = stream.clone();
    *mismatched.last_mut().unwrap() ^= 1;
    let trailed = [&stream[..], b"x"].concat();
    let cut = &stream[..stream.len() - 1];
    for (what, bytes, inside) in [
        ("its check", &mismatched[..], false),
        ("bytes after it", &trailed, false),
        ("a cut trailer", cut, true),
    ] {
        let file = written(bytes);
        for feed in feeds(file.path()) {
            let pass = spaced(feed, bytes.len() as u64);
            let error = pass.read_at_most(0, payload.len() + 1).await.expect_err(what);
            assert!(error.codec_cause::<pgdt_gzip_seek::Error>().is_some(), "{what}: {error}");
            assert_eq!(super::super::super::ends_inside(&error), inside, "{what}: {error}");
            assert_eq!(pass.read_at_most(0, 10).await.unwrap()[..], payload[..10], "{what}");
            let end = payload.len() as u64;
            let after = pass.read_at_most(end, 10).await.expect_err(what);
            assert_eq!(after.to_string(), error.to_string(), "{what}");
            assert_eq!(super::super::super::ends_inside(&after), inside, "{what}: {after}");
        }
    }
}

/// **A step given any input moves**, a closed pallet's decode and a forward
/// one alike, however little it is given and whatever blocks the writer made:
/// what the pass's feed holds a codec's decode to, refusing one that stands
/// still.
#[test]
fn a_step_given_any_input_moves() {
    let payload = &gzip_test_payload()[..100_000];
    let spacing = NonZeroU64::new(16 * 1024).unwrap();
    let mut out = vec![0; 5000];
    let mut run = |decode: &mut dyn Decode, stream: &[u8], feed: usize| {
        let mut plain = Vec::new();
        let end = decode.input_end().unwrap_or(stream.len() as u64) as usize;
        loop {
            let at = decode.compressed_position() as usize;
            let input = &stream[at..end.min(at + feed)];
            let step = decode.step(input, &mut out).unwrap();
            assert!(step.moved || input.is_empty(), "{feed} bytes at {at}");
            plain.extend_from_slice(&out[..step.produced]);
            if decode.pallet_ended() || !step.moved {
                return plain;
            }
        }
    };
    for level in [0, 1, 6] {
        let stream = stream_at(payload, level);
        let index = zlib_indexed_in_memory(&stream, spacing.get());
        for feed in [1, 2, 3, 7, 1000, stream.len()] {
            let mut forward = pgdt_gzip_seek::Forward::new(Framing::Zlib, spacing).unwrap();
            assert!(run(&mut forward, &stream, feed) == payload, "level {level}");
            for (at, window) in windows_of(&index).iter().enumerate() {
                let task = index.task(at);
                let plain = task.plaintext_range();
                let read = run(&mut task.begin(window).unwrap(), &stream, feed);
                assert!(read == payload[plain.start as usize..plain.end as usize], "{level}: {at}");
            }
        }
    }
}
