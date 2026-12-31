//! A first pass fed through a positioned read stating no length, as an
//! archive's entry gives it: the pass learns its stream's end from the read
//! that meets it.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::source::compressed::INPUT_CHUNK;
use crate::test_support::bare_holdings;

use super::*;

/// Bytes whose length nothing states, a read falling short where they end.
struct Unstated {
    bytes: Vec<u8>,
    /// How many bytes its reads have asked for past its end.
    asked_past: AtomicU64,
    /// Whether the next read fails.
    failing: AtomicBool,
}

impl Unstated {
    fn new(bytes: &[u8]) -> Arc<Unstated> {
        Arc::new(Unstated {
            bytes: bytes.to_vec(),
            asked_past: AtomicU64::new(0),
            failing: AtomicBool::new(false),
        })
    }
}

impl Positioned for Unstated {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.failing.swap(false, Ordering::Relaxed) {
            return Err(std::io::Error::other("the read failed"));
        }
        let from = self.bytes.len().min(offset as usize);
        let held = &self.bytes[from..];
        let n = held.len().min(buf.len());
        buf[..n].copy_from_slice(&held[..n]);
        if n < buf.len() {
            self.asked_past.fetch_add((buf.len() - n) as u64, Ordering::Relaxed);
        }
        Ok(n)
    }

    fn size(&self) -> std::io::Result<Option<u64>> {
        Ok(None)
    }
}

/// The feed over `stream`, a stream of a dump of nothing.
fn feed(stream: &Arc<Unstated>) -> Feed {
    Feed::Pulled { stream: Arc::clone(stream) as Arc<dyn Positioned>, owner: bare_holdings() }
}

/// The codecs whose pass is serial, each over `payload` repeated until it takes
/// several input chunks, a frame each time or one zlib stream, and that
/// plaintext.
fn long(payload: &[u8]) -> Vec<(Passes, Vec<u8>)> {
    let serial = Passes::all(payload).into_iter().filter(|passes| passes.codec != "gzip");
    let long = serial.map(|passes| {
        let once = std::fs::read(passes.file.path()).unwrap();
        let times = (3 * INPUT_CHUNK as usize).div_ceil(once.len());
        let plaintext = payload.repeat(times);
        let file = match passes.codec {
            "zlib" => written(&zlib_stream(&plaintext)),
            _ => written(&once.repeat(times)),
        };
        (Passes { codec: passes.codec, file, fetched: false }, plaintext)
    });
    long.collect()
}

/// `codec`'s `bytes` made to end `past` bytes past an input chunk's end, their
/// plaintext the same: behind a skippable frame, which lz4 and zstd share, and
/// a zlib stream by empty stored blocks behind its header, five bytes each.
fn ending(codec: &str, bytes: &[u8], past: usize) -> Vec<u8> {
    let chunk = INPUT_CHUNK as usize;
    if codec == "zlib" {
        let blocks = (0..chunk).find(|n| (bytes.len() + 5 * n) % chunk == past).unwrap();
        let empty = [0, 0, 0, 0xff, 0xff].repeat(blocks);
        return [&bytes[..2], &empty, &bytes[2..]].concat();
    }
    let len = (bytes.len() + 8).next_multiple_of(chunk) + past;
    let body = len - bytes.len() - 8;
    let head = [0x184D_2A50, u32::try_from(body).unwrap()].map(u32::to_le_bytes).concat();
    [&head[..], &vec![0; body], bytes].concat()
}

/// Every window `index` holds, as stored.
fn windows(index: &CompressionIndex) -> Vec<Vec<u8>> {
    let count = index.window_count().unwrap();
    (0..count).map(|at| index.stored_window(at).unwrap()).collect()
}

/// **A pass told no length builds the index a file's builds**, its plaintext
/// the same and its extent open until the read that meets the end: reads behind
/// the frontier while the end is unmet, in a closed pallet and in the open one,
/// leave it as it was, and the indexed source it hands over to reads the
/// stream the pass read.
#[tokio::test]
async fn a_stream_of_unmet_end_is_passed_as_a_file_is() {
    let store = WindowStore::default().unbudgeted();
    for (passes, payload) in long(&lz4_test_payload()) {
        let codec = passes.codec;
        let file = passes.fresh(&store);
        read_out(&*file, 0, &payload, codec).await;
        let expected = file.dump().compression_index().unwrap();

        let stream = Unstated::new(&std::fs::read(passes.file.path()).unwrap());
        let pass = passes.serial(feed(&stream), None, &store);
        let half = payload.len() / 2;
        let read = pass.read_range(0, half).await.unwrap();
        assert!(read[..] == payload[..half], "{codec}");
        for at in [half - 200, 10, half / 2, half - 100] {
            let read = pass.read_range(at as u64, 100).await.unwrap();
            assert!(read[..] == payload[at..at + 100], "{codec}: behind at {at}");
        }
        pass.complete_reads().await.unwrap();
        let asked_past = || stream.asked_past.load(Ordering::Relaxed);
        assert_eq!(asked_past(), 0, "{codec}: the end is unmet halfway");
        let open = Extent::Open { at_least: half as u64 };
        assert_eq!(pass.extent().await.unwrap(), open, "{codec}");

        read_out(&*pass, half, &payload, codec).await;
        let exact = Extent::Exact(payload.len() as u64);
        assert_eq!(pass.extent().await.unwrap(), exact, "{codec}: handed over");
        let built = pass.dump().compression_index().unwrap();
        assert_eq!(built, expected, "{codec}");
        assert!(windows(&built) == windows(&expected), "{codec}");
        for at in (0..payload.len() - 100).step_by(700_001).rev() {
            let read = pass.blocking_read().unwrap().read_range(at as u64, 100).unwrap();
            assert!(read[..] == payload[at..at + 100], "{codec}: at {at}");
        }
        assert!(asked_past() < INPUT_CHUNK, "{codec}: the end met by one read");
    }
}

/// **A stream ending where a refill ends meets its end by a read of nothing**,
/// and once met it is held to: no read past it is made again, and the decode
/// behind the frontier may be the one to meet it.
#[tokio::test]
async fn an_end_is_met_once_whichever_read_meets_it() {
    let store = WindowStore::default().unbudgeted();
    for (passes, payload) in long(&lz4_test_payload()) {
        let codec = passes.codec;
        let bytes = std::fs::read(passes.file.path()).unwrap();
        let stream = Unstated::new(&ending(codec, &bytes, 0));
        let pass = passes.serial(feed(&stream), None, &store);
        read_out(&*pass, 0, &payload, codec).await;
        assert_eq!(stream.asked_past.load(Ordering::Relaxed), INPUT_CHUNK, "{codec}: one read");
        assert_eq!(pass.extent().await.unwrap(), Extent::Exact(payload.len() as u64), "{codec}");

        // Read a little at a time, each followed by one behind it in the open
        // pallet, whose decode refills from its checkpoint and so reaches the
        // end while the frontier's last refill is still to come.
        let stream = Unstated::new(&ending(codec, &bytes, 100 << 10));
        let pass = passes.serial(feed(&stream), None, &store);
        let asked_past = || stream.asked_past.load(Ordering::Relaxed);
        let mut at = 0;
        while asked_past() == 0 {
            pass.read_range(at as u64, 10_000).await.unwrap();
            assert_eq!(asked_past(), 0, "{codec}: the frontier met it first, at {at}");
            at += 10_000;
            let behind = pass.read_range(at as u64 - 100, 100).await.unwrap();
            assert!(behind[..] == payload[at - 100..at], "{codec}: behind at {at}");
        }
        let asked = asked_past();
        read_out(&*pass, at, &payload, codec).await;
        assert_eq!(asked_past(), asked, "{codec}: held to it");
    }
}

/// **A stream cut inside a frame is refused where its end is met**, as a file
/// told its cut length is, and a stream told a length it falls short of is
/// refused by that length.
#[tokio::test]
async fn a_stream_cut_short_is_refused() {
    let store = WindowStore::default().unbudgeted();
    for (passes, payload) in long(&lz4_test_payload()) {
        let codec = passes.codec;
        let bytes = std::fs::read(passes.file.path()).unwrap();
        let cut = &bytes[..bytes.len() - 1000];
        let refused = async |end| {
            let pass = passes.serial(feed(&Unstated::new(cut)), end, &store);
            pass.read_at_most(0, payload.len() + 1).await.unwrap_err().to_string()
        };
        assert_eq!(refused(None).await, refused(Some(cut.len() as u64)).await, "{codec}");
        let short = refused(Some(bytes.len() as u64)).await;
        assert!(short.contains("ended before the length it was opened at"), "{codec}: {short}");
    }
}

/// **A read failing leaves the pass fed nothing**, whatever the codec, so the
/// read after it, from the start or from a saved checkpoint, reads the stream's
/// own bytes.
#[tokio::test]
async fn a_failed_read_feeds_the_pass_nothing() {
    let store = WindowStore::default().unbudgeted();
    let payload = lz4_test_payload();
    for passes in Passes::all(&payload) {
        let codec = passes.codec;
        let stopped = passes.fresh(&store);
        stopped.read_range(0, payload.len() / 2).await.unwrap();
        let partial = stopped.dump().compression_index().unwrap();
        let resumes = checkpoints(&partial).last().unwrap().0 as usize;
        let stream = Unstated::new(&std::fs::read(passes.file.path()).unwrap());
        let fresh = passes.fresh_over(feed(&stream), &store);
        let resumed = passes
            .resumes()
            .then(|| (passes.resumed_over(feed(&stream), partial, &store), resumes));
        for (pass, from) in [(fresh, 0)].into_iter().chain(resumed) {
            stream.failing.store(true, Ordering::Relaxed);
            let failed = pass.read_range(from as u64, 100).await.unwrap_err().to_string();
            assert!(failed.contains("the read failed"), "{codec}: {failed}");
            read_out(&*pass, from, &payload, codec).await;
        }
    }
}
