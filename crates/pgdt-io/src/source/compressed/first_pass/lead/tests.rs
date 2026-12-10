use std::num::NonZeroU64;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::source::compressed::first_pass::{CodecPass, Feed, FirstPass};
use crate::source::compressed::{CompressionIndex, Lz4FirstPass, ZstdFirstPass};
use crate::test_support::*;
use crate::{ByteRangeSource, Origin, Parallelism};

use super::Lead;

/// The spacing the tests place checkpoints at, so the lead, one unit, is
/// a few of the reads below.
const SPACING: NonZeroU64 = NonZeroU64::new(200 * 1024).unwrap();

/// The window `zstd_frame`'s frames declare.
const WINDOW: u64 = 2 << 20;

/// The reads a scan makes, and the lead's chunks.
const READ: usize = 64 * 1024;

/// A leading zstd pass over `path`, at the tests' spacing.
fn zstd_pass(path: &Path) -> ZstdFirstPass {
    let stored = std::fs::metadata(path).unwrap().len();
    let feed = Feed::file(path).unwrap();
    let named = Origin::local(path).to_string();
    ZstdFirstPass::spaced(named, feed, stored, SPACING, WINDOW, None, &std::env::temp_dir())
        .leading()
}

/// A leading lz4 pass over `path`, at the tests' spacing.
fn lz4_pass(path: &Path) -> Lz4FirstPass {
    let stored = std::fs::metadata(path).unwrap().len();
    let feed = Feed::file(path).unwrap();
    let named = Origin::local(path).to_string();
    Lz4FirstPass::spaced(named, feed, stored, SPACING, &std::env::temp_dir()).leading()
}

/// `pass` told it runs at `jobs` workers with room for each, reading
/// [`READ`]-byte chunks.
fn hinted<P: CodecPass>(pass: &FirstPass<P>, jobs: usize) {
    pass.hint_parallelism(Parallelism::workers(jobs, 1 << 30));
    pass.hint_read_size(READ);
}

/// `source` read forward from `from` to its end in [`READ`]-byte reads.
async fn scanned(source: &dyn ByteRangeSource, from: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let read = source.read_at_most(from + out.len() as u64, READ).await.unwrap();
        out.extend_from_slice(&read);
        if read.len() < READ {
            return out;
        }
    }
}

/// Wait up to ten seconds for `done` to hold.
fn waited(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// **A leading pass reads what a serial one reads and builds its index**,
/// zstd's and lz4's: the frontier decodes on a thread of its own once the
/// first read has started it, a read behind the queue is the plaintext as
/// the shell's own read behind the frontier answers it, the scan goes on
/// from the queue, and the thread stops once it has met the end.
#[tokio::test]
async fn a_leading_pass_reads_what_a_serial_one_reads_and_builds_its_index() {
    let payload = zstd_test_payload();
    let (zstd, zstd_expected) = zstd_indexed(&payload, SPACING.get());
    let (lz4, lz4_expected) = lz4_indexed(&payload, SPACING.get());
    let half = (payload.len() / 2) as u64;

    let pass = zstd_pass(zstd.path());
    hinted(&pass, 2);
    let read = scanned_to(&pass, half).await;
    assert!(read[..] == payload[..half as usize], "zstd: the first half");
    let behind = pass.read_range(1000, 20_000).await.unwrap();
    assert!(behind[..] == payload[1000..21_000], "zstd: a read behind the queue");
    let rest = scanned(&pass, half).await;
    assert!(rest[..] == payload[half as usize..], "zstd: the rest");
    let reads = payload.len().div_ceil(READ);
    let answered = pass.lead().expect("zstd: the first read started the lead").answered();
    assert!(answered + 3 >= reads, "zstd: {answered} of {reads} reads from the queue");
    assert!(pass.served_on().len() >= 2, "zstd: the frontier decoded on a thread of its own");
    let Some(CompressionIndex::Zstd(built)) = pass.compression_index() else { panic!("zstd") };
    assert_eq!(built, zstd_expected, "zstd: the index a serial pass builds");
    let lead = pass.lead().unwrap();
    waited("zstd: the thread stops at the end", || lead.stopped() == (true, false));
    pass.complete_reads().await.unwrap();

    let pass = lz4_pass(lz4.path());
    hinted(&pass, 2);
    let read = scanned(&pass, 0).await;
    assert!(read[..] == payload[..], "lz4: the whole file");
    let answered = pass.lead().expect("lz4: the first read started the lead").answered();
    assert!(answered + 2 >= payload.len().div_ceil(READ), "lz4: {answered} from the queue");
    let Some(CompressionIndex::Lz4(built)) = pass.compression_index() else { panic!("lz4") };
    assert_eq!(built, lz4_expected, "lz4: the index a serial pass builds");
    pass.complete_reads().await.unwrap();
}

/// `pass` read forward from its start in [`READ`]-byte reads up to `to`.
async fn scanned_to(pass: &dyn ByteRangeSource, to: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while (out.len() as u64) < to {
        let len = READ.min((to - out.len() as u64) as usize);
        out.extend_from_slice(&pass.read_range(out.len() as u64, len).await.unwrap());
    }
    out
}

/// **The queue holds a unit and the thread then waits**: a reader that has
/// stopped reading leaves the lead at its bound, not decoding on, and a
/// read from where it stopped is still answered from the queue.
#[tokio::test]
async fn a_lead_holds_one_unit_and_waits_for_its_reader() {
    let payload = zstd_test_payload();
    let (zstd, _) = zstd_indexed(&payload, SPACING.get());
    let pass = zstd_pass(zstd.path());
    hinted(&pass, 2);
    pass.read_range(0, READ).await.unwrap();
    let lead = pass.lead().expect("started");
    waited("the lead fills its unit", || lead.held() + READ as u64 > SPACING.get());
    std::thread::sleep(Duration::from_millis(50));
    let held = lead.held();
    assert!(held <= lead.bound(), "{held} past {}", lead.bound());
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(lead.held(), held, "the thread waits while the queue holds a unit");
    assert_eq!(lead.stopped(), (false, false));
    let next = pass.read_range(READ as u64, READ).await.unwrap();
    assert!(next[..] == payload[READ..2 * READ]);
    assert_eq!(lead.answered(), 1, "answered from the queue");
}

/// **No second worker, no lead**: a pass at one job reads serially, on the
/// reader's thread alone, and builds the same index.
#[tokio::test]
async fn a_pass_at_one_worker_does_not_lead() {
    let payload = zstd_test_payload();
    let (zstd, expected) = zstd_indexed(&payload, SPACING.get());
    let pass = zstd_pass(zstd.path());
    hinted(&pass, 1);
    assert!(scanned(&pass, 0).await[..] == payload[..]);
    assert!(pass.lead().is_none(), "one worker leaves nothing to lead on");
    assert_eq!(pass.served_on().len(), 1, "every decode on the kept thread");
    let Some(CompressionIndex::Zstd(built)) = pass.compression_index() else { panic!() };
    assert_eq!(built, expected);
}

/// **A pass dropped short of the end stops its lead**: the thread holds the
/// pass only while it decodes a chunk, so the last holder's drop tells it
/// to stop.
#[tokio::test]
async fn a_pass_dropped_short_of_the_end_stops_its_lead() {
    let payload = zstd_test_payload();
    let (zstd, _) = zstd_indexed(&payload, SPACING.get());
    let pass = zstd_pass(zstd.path());
    hinted(&pass, 2);
    pass.read_range(0, READ).await.unwrap();
    let lead: Arc<Lead> = pass.lead().expect("started");
    drop(pass);
    waited("the dropped pass's lead stops", || lead.stopped() == (true, true));
}

/// **A runtime shutting down stops the lead it was started on**, rather than
/// waiting on a thread that waits on its reader: the parked task's guard
/// stops it as the runtime drops its tasks.
#[test]
fn a_runtime_shutting_down_stops_its_lead() {
    let payload = zstd_test_payload();
    let (zstd, _) = zstd_indexed(&payload, SPACING.get());
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).build().unwrap();
    let pass = runtime.block_on(async {
        let pass = zstd_pass(zstd.path());
        hinted(&pass, 2);
        pass.read_range(0, READ).await.unwrap();
        pass
    });
    let lead = pass.lead().expect("started");
    drop(runtime);
    assert!(lead.stopped().0, "stopped as the runtime shut down");
    drop(pass);
}

/// **A frontier failing ahead of the reader fails the read reaching it**, and
/// every read after it names the earlier failure, as a serial pass's does.
#[tokio::test]
async fn a_frontier_failing_ahead_fails_the_read_reaching_it() {
    let payload = zstd_test_payload();
    let mut encoder = zstd::stream::Encoder::new(Vec::new(), 3).unwrap();
    encoder.include_checksum(true).unwrap();
    std::io::Write::write_all(&mut encoder, &payload).unwrap();
    let mut summed = encoder.finish().unwrap();
    let last = summed.len() - 1;
    summed[last] ^= 0x55;
    let file = written(&summed);
    let pass = zstd_pass(file.path());
    hinted(&pass, 2);
    let mut at = 0u64;
    let error = loop {
        match pass.read_at_most(at, READ).await {
            Ok(read) => {
                assert!(read[..] == payload[at as usize..][..read.len()], "at {at}");
                assert_eq!(read.len(), READ, "no read ends short before the failure");
                at += read.len() as u64;
            }
            Err(error) => break error,
        }
    };
    assert!(pass.lead().is_some(), "the lead ran");
    assert!(error.codec_cause::<pgdt_zstd_seek::Error>().is_some(), "{error}");
    for at in [0, payload.len() as u64] {
        let after = pass.read_at_most(at, 10).await.expect_err("no further");
        assert!(after.to_string().contains("does not continue past a failure"), "{after}");
    }
}

/// **A fetched pass never leads**: its frontier steps between fetches on the
/// runtime, so it reads serially, says so, and is charged no lead.
#[tokio::test]
async fn a_fetched_pass_does_not_lead() {
    let payload = zstd_test_payload();
    let (zstd, _) = zstd_indexed(&payload, SPACING.get());
    let path = zstd.path();
    let stored = std::fs::metadata(path).unwrap().len();
    let feed = Feed::Fetched(Arc::new(crate::LocalFileSource::open(path).unwrap()));
    let named = Origin::local(path).to_string();
    let pass =
        ZstdFirstPass::spaced(named, feed, stored, SPACING, WINDOW, None, &std::env::temp_dir())
            .leading();
    hinted(&pass, 2);
    assert_eq!(pass.ahead_tasks(), 0, "no lead to afford");
    assert!(scanned(&pass, 0).await[..] == payload[..]);
    assert!(pass.lead().is_none());
}
