//! A pass decoding ahead of its readers: what they read against what a pass
//! decoding in its reader's read answers, how far ahead it goes and when it does
//! not, and what becomes of the parcels it filed.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::partition::{HeldBack, Placed};
use crate::source::RegisteredRun;
use crate::source::compressed::parcels::{Claim, DecodedParcel, ParcelKey};
use crate::source::compressed::{Codec, CompressedFileSource};
use crate::source::holdings::Scanning;
use crate::test_support::{bare_holdings, xz_compress, xz_test_payload};

use super::*;

/// The furthest a parcel of [`SPACING`]'s runs, its slot.
const SLOT: u64 = 2 * SPACING.get();

/// A stream of a file's bytes, counting those read of it.
struct Counted {
    bytes: Vec<u8>,
    read: AtomicU64,
}

impl Positioned for Counted {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let held = &self.bytes[self.bytes.len().min(offset as usize)..];
        let n = held.len().min(buf.len());
        buf[..n].copy_from_slice(&held[..n]);
        self.read.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }

    fn size(&self) -> std::io::Result<Option<u64>> {
        Ok(Some(self.bytes.len() as u64))
    }
}

impl Passes {
    fn counted(&self) -> Arc<Counted> {
        let bytes = std::fs::read(self.file.path()).unwrap();
        Arc::new(Counted { bytes, read: AtomicU64::new(0) })
    }

    /// The pass over `stream`, its windows unbudgeted.
    fn over(&self, stream: &Arc<Counted>) -> OwnedSource {
        let stream = Arc::clone(stream) as Arc<dyn Positioned>;
        let feed = Feed::Pulled { stream, owner: bare_holdings() };
        self.fresh_over(feed, &WindowStore::default().unbudgeted())
    }
}

/// `pass` read by a run of `jobs` workers whose reader scans rows it gathers.
fn gathering(pass: &OwnedSource, jobs: usize) -> (RegisteredRun<'_>, Scanning) {
    let run = ReadingRun::new(Parallelism::workers(jobs, 4 << 30));
    (run.register(pass), pass.holdings().scanning())
}

/// Read `len` bytes at a time to where `pass` ends or fails: what each read
/// answered, on this thread or through the pass's own.
async fn reads(pass: &OwnedSource, len: usize, here: bool) -> (Vec<u8>, Option<String>) {
    let mut read = Vec::new();
    loop {
        let at = read.len() as u64;
        let next = match here {
            true => pass.blocking_read().unwrap().read_at_most(at, len),
            false => pass.read_at_most(at, len).await,
        };
        match next {
            Ok(next) if next.is_empty() => return (read, None),
            Ok(next) => read.extend_from_slice(&next),
            Err(error) => return (read, Some(error.to_string())),
        }
    }
}

/// How far `pass` has read, asked until it is past `past`.
async fn reaches(pass: &OwnedSource, past: u64) -> u64 {
    let started = Instant::now();
    loop {
        let at = match pass.extent().await.unwrap() {
            Extent::Exact(end) => return end,
            Extent::Open { at_least } => at_least,
        };
        if at > past {
            return at;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "at {at}, not past {past}");
        tokio::task::yield_now().await;
    }
}

/// **A pass decoding ahead answers what one decoding in its reader's read does,
/// and builds its index**, whatever the codec, the read's length and the thread
/// it is made on, each compressed byte decoded once: what was filed and unread
/// as the pass handed over is the indexed source's.
#[tokio::test(flavor = "multi_thread")]
async fn a_pass_ahead_of_its_readers_answers_as_one_in_step_with_them() {
    let payload = lz4_test_payload();
    for passes in Passes::all(&payload) {
        let serial = passes.fresh(&WindowStore::default().unbudgeted());
        read_out(&*serial, 0, &payload, passes.codec).await;
        let expected = serial.dump().compression_index().unwrap();
        for (len, here) in [(10_007, true), (64 << 10, false), (700_000, true), (1, true)] {
            let what = format!("{}, {len} at a time, here: {here}", passes.codec);
            let stream = passes.counted();
            let pass = passes.over(&stream);
            let _reading = gathering(&pass, 8);
            if len == 1 {
                // A byte at a time, for one parcel's end alone.
                let end = reads_bytes(&pass, &payload);
                assert!(end > SPACING.get(), "{what}");
                continue;
            }
            let (read, error) = reads(&pass, len, here).await;
            assert!(error.is_none() && read == payload, "{what}: {} read, {error:?}", read.len());
            assert_eq!(pass.dump().compression_index().unwrap(), expected, "{what}");
            // A decode behind the frontier, or of a parcel again, reads its pallet's.
            let again = stream.read.load(Ordering::Relaxed) - passes.stored();
            assert!(again < passes.stored() / 20, "{what}: {again} bytes read again");
        }
    }
}

/// Read `pass` a byte at a time past its first parcel's end.
fn reads_bytes(pass: &OwnedSource, payload: &[u8]) -> u64 {
    let read = pass.blocking_read().unwrap();
    // Past the longest a parcel of any codec runs here.
    for (at, byte) in payload.iter().enumerate().take(SLOT as usize + 10) {
        assert_eq!(read.read_range(at as u64, 1).unwrap()[..], [*byte], "at {at}");
    }
    SLOT + 10
}

/// **A pass goes no further ahead than a few parcels, whatever the count**, and
/// goes on as its readers come to each.
#[tokio::test(flavor = "multi_thread")]
async fn a_pass_goes_a_few_parcels_ahead_whatever_the_count() {
    let payload = lz4_test_payload();
    for passes in Passes::all(&payload) {
        for jobs in [2, 64] {
            let what = format!("{} at {jobs}", passes.codec);
            let pass = passes.over(&passes.counted());
            let _reading = gathering(&pass, jobs);
            let mut held = Vec::new();
            for at in (0..payload.len() / 2).step_by(50_000) {
                let read = pass.read_range(at as u64, 50_000).await.unwrap();
                assert!(read[..] == payload[at..at + 50_000], "{what}: at {at}");
                // The reader's own, and what is filed past it.
                let ahead = reaches(&pass, at as u64 + 50_000).await;
                assert!(ahead <= at as u64 + 4 * SLOT, "{what}: {ahead} at {at}");
                held.push(ahead - at as u64);
            }
            let furthest = *held.iter().max().unwrap();
            assert!(furthest > 2 * SPACING.get(), "{what}: {held:?}");
            let cache = &pass.holdings().decoding().parcels;
            assert!(cache.retention.lock().unwrap().parcels.len() <= 4, "{what}");
        }
    }
}

/// **The decode stays in its reader's read where running ahead buys nothing or
/// is not billed**: at one worker, where nobody gathers or checks what is read,
/// where what the pass's workers are billed holds no parcels beside its decodes,
/// and where as many scan as there are workers.
#[tokio::test(flavor = "multi_thread")]
async fn a_pass_stays_in_step_where_running_ahead_buys_nothing() {
    let payload = lz4_test_payload();
    for passes in Passes::all(&payload) {
        for case in ["one worker", "nothing gathered", "a small bill", "as many scan"] {
            let what = format!("{}, {case}", passes.codec);
            let pass = passes.fresh(&WindowStore::default().unbudgeted());
            let bytes = if case == "a small bill" { 4 * SPACING.get() } else { 4 << 30 };
            let jobs = if case == "one worker" { 1 } else { 4 };
            let run = ReadingRun::new(Parallelism::workers(jobs, bytes));
            let _registered = run.register(&pass);
            let scans = match case {
                "nothing gathered" => 0,
                "as many scan" => jobs,
                _ => 1,
            };
            let _scanning: Vec<_> = (0..scans).map(|_| pass.holdings().scanning()).collect();
            for at in (0..payload.len() / 2).step_by(50_000) {
                let read = pass.read_range(at as u64, 50_000).await.unwrap();
                assert!(read[..] == payload[at..at + 50_000], "{what}");
                let through = Extent::Open { at_least: at as u64 + 50_000 };
                assert_eq!(pass.extent().await.unwrap(), through, "{what}");
            }
            let cache = &pass.holdings().decoding().parcels;
            assert!(cache.retention.lock().unwrap().parcels.is_empty(), "{what}");
        }
    }
}

/// **A pass runs ahead from two workers under the carve its own bill made, and
/// states that bill again as it does** (`docs/design/decisions.md`, "D344"),
/// each codec's: at two workers held to a byte under what it and one reader hold it
/// stays in step.
#[tokio::test(flavor = "multi_thread")]
async fn a_pass_runs_ahead_from_two_workers_under_its_own_bill() {
    let payload = lz4_test_payload();
    let chunk = 1 << 20;
    let ahead = async |pass: &OwnedSource, run: Parallelism| {
        let run = ReadingRun::new(run);
        let _registered = run.register(pass);
        let _scanning = pass.holdings().scanning();
        pass.holdings().set_read_size(chunk);
        pass.read_range(0, 1000).await.unwrap();
        let filed = pass.holdings().decoding().parcels.retention.lock().unwrap().parcels.len();
        let advice = pass.partitions(0..payload.len() as u64, chunk, 1 << 30);
        (filed > 0).then(|| advice.worker_memory())
    };
    for passes in Passes::all(&payload) {
        let fresh = || passes.fresh(&WindowStore::default().unbudgeted());
        let bill = fresh().default_worker_memory(chunk, crate::RowWork::Recorded).unwrap();
        for jobs in [1, 2, 3, 4, 8, 24] {
            let what = format!("{} at {jobs}", passes.codec);
            let pass = fresh();
            let work = crate::RowWork::Recorded;
            let request = crate::ArrangementRequest::of(&*pass, chunk, work, Some(jobs));
            assert_eq!(request.worker_memory, Some(bill), "{what}");
            let allowance = crate::Allowance::Stated(4480 << 20);
            let run = crate::Arrangement::resolve(&allowance, request).unwrap().parallelism();
            assert_eq!(run, Parallelism::workers(jobs, bill.at(jobs)), "{what}");
            assert_eq!(ahead(&pass, run).await, (jobs > 1).then_some(bill), "{what}");
        }
        let (held, short) = (bill.at(2), bill.at(2) - 1);
        assert!(ahead(&fresh(), Parallelism::workers(2, held)).await.is_some(), "{}", passes.codec);
        assert!(ahead(&fresh(), Parallelism::workers(2, short)).await.is_none());
        assert_eq!(bill.affords(short, 8), 1, "{}: a carve of one", passes.codec);
    }
}

/// **A fetched pass files nothing, whatever its run holds, and is billed a
/// worker**, where a local one recording nothing is billed once and a read for
/// each beside it (`docs/design/decisions.md`, "D344").
#[tokio::test(flavor = "multi_thread")]
async fn a_fetched_pass_never_runs_ahead_of_its_readers() {
    let payload = lz4_test_payload();
    let chunk = 1 << 20;
    for passes in Passes::all(&payload).into_iter().skip(2) {
        let fetched =
            Feed::Fetched(crate::LocalFileSource::open(passes.file.path()).unwrap().into());
        let fetched = passes.fresh_over(fetched, &WindowStore::default().unbudgeted());
        let local = passes.fresh(&WindowStore::default().unbudgeted());
        let bill = |pass: &OwnedSource, work| pass.default_worker_memory(chunk, work).unwrap();
        let recorded = bill(&fetched, crate::RowWork::Recorded);
        assert_eq!(recorded.at(4), 4 * recorded.at(1), "{}", passes.codec);
        assert_eq!(recorded, bill(&fetched, crate::RowWork::Passed), "{}", passes.codec);
        let passed = bill(&local, crate::RowWork::Passed);
        assert_eq!(passed.at(4), passed.at(1) + (3 << 20), "{}", passes.codec);
        assert_eq!(passed.at(1), bill(&local, crate::RowWork::Recorded).at(1), "{}", passes.codec);

        // Short of memory too, or its rows only passed, it is still its source that
        // leaves it one reader.
        for (pass, short) in [(&fetched, false), (&local, true)] {
            let run = ReadingRun::new(Parallelism::workers(8, 1));
            let _registered = run.register(pass);
            let held_back = || pass.partitions(0..payload.len() as u64, chunk, 1).held_back();
            let passed = short.then_some(HeldBack::RowsPassed);
            assert_eq!(held_back(), passed, "{}", passes.codec);
            let _scanning = pass.holdings().scanning();
            let budget = |held| matches!(held, HeldBack::Budget(_));
            assert_eq!(held_back().map(budget), short.then_some(true), "{}", passes.codec);
        }
        let _reading = gathering(&fetched, 8);
        let advice = fetched.partitions(0..payload.len() as u64, chunk, 1 << 30);
        assert_eq!(advice.worker_memory(), recorded, "{}: as it is billed", passes.codec);
        for at in (0..payload.len() / 2).step_by(50_000) {
            let read = fetched.read_range(at as u64, 50_000).await.unwrap();
            assert!(read[..] == payload[at..at + 50_000], "{}", passes.codec);
            let cache = &fetched.holdings().decoding().parcels;
            assert!(cache.retention.lock().unwrap().parcels.is_empty(), "{}", passes.codec);
        }
    }
}

/// **What stops the frontier is heard by the read that comes to it, past the
/// text before it**, however far ahead it was met: what decoded within a read's
/// length of it is lost, as it is to the read that fails in step with it.
#[tokio::test(flavor = "multi_thread")]
async fn a_pass_ahead_fails_where_one_in_step_does() {
    let payload = lz4_test_payload();
    for passes in Passes::all(&payload) {
        let whole = std::fs::read(passes.file.path()).unwrap();
        let mut damaged = whole.clone();
        let at = damaged.len() * 3 / 5;
        damaged[at..at + 4000].fill(0xFF);
        let cut = whole[..whole.len() * 3 / 5].to_vec();
        for (how, bytes) in [("damaged", damaged), ("cut short", cut)] {
            let passes = Passes { codec: passes.codec, file: written(&bytes) };
            let serial = passes.fresh(&WindowStore::default().unbudgeted());
            let expected = reads(&serial, 30_000, true).await;
            assert!(expected.1.is_some(), "{}, {how}", passes.codec);
            for here in [true, false] {
                let what = format!("{}, {how}, here: {here}", passes.codec);
                let pass = passes.over(&passes.counted());
                let _reading = gathering(&pass, 8);
                pass.holdings().set_read_size(30_000);
                let read = reads(&pass, 30_000, here).await;
                let short = expected.0.len() - read.0.len();
                assert!(read.0 == expected.0[..read.0.len()] && short <= 30_000, "{what}: {short}");
                assert_eq!(read.1, expected.1, "{what}");
            }
        }
    }
}

/// **A pass dropped ahead of its readers leaves nothing it filed**, the decode it
/// was in the last, though the run reads another source of its owner on.
#[tokio::test(flavor = "multi_thread")]
async fn a_pass_dropped_ahead_leaves_nothing_filed() {
    let payload = lz4_test_payload();
    for passes in Passes::all(&payload) {
        let pass = passes.over(&passes.counted());
        let holdings = pass.holdings().clone();
        holdings.hear(ReadingRun::new(Parallelism::workers(8, 4 << 30)), true);
        let _scanning = holdings.scanning();
        pass.read_range(0, 1000).await.unwrap();
        reaches(&pass, 1000 + SPACING.get()).await;
        drop(pass);
        let started = Instant::now();
        let cache = &holdings.decoding().parcels;
        while !cache.retention.lock().unwrap().parcels.is_empty() || holdings.passes() > 0 {
            assert!(started.elapsed() < Duration::from_secs(20), "{}", passes.codec);
            tokio::task::yield_now().await;
        }
    }
}

/// An index of another stream, of ten parcels.
fn another() -> Arc<dyn Codec> {
    let file = xz_compress(&xz_test_payload(), &["--block-size=2048"]);
    Arc::clone(&CompressedFileSource::open(file.path()).unwrap().codec)
}

/// **Where a fold stands is told to the parcels the pass filed, before the pass
/// hands over as after it** (`docs/design/decisions.md`, "D342"): those behind it
/// go before the one it stands in, though no read ever came for them, where
/// without it the furthest would have gone.
#[tokio::test(flavor = "multi_thread")]
async fn a_pass_keeps_what_a_fold_stands_in() {
    let payload = lz4_test_payload();
    for passes in Passes::all(&payload) {
        for (from, hands_over) in [(0, false), (payload.len() - 450_000, true)] {
            for hinted in [true, false] {
                let what = format!("{}, over: {hands_over}, hinted: {hinted}", passes.codec);
                let stream = passes.counted();
                let pass = passes.over(&stream);
                let (_registered, scanning) = gathering(&pass, 8);
                // In step with its reader to there, and ahead of it from there.
                drop(scanning);
                pass.read_range(0, from).await.unwrap();
                let _scanning = pass.holdings().scanning();
                pass.read_range(from as u64, 1000).await.unwrap();
                let budget = pass.holdings().decoding();
                let cache = &budget.parcels;
                let unread =
                    || cache.retention.lock().unwrap().parcels.iter().filter(|p| p.unread).count();
                let started = Instant::now();
                loop {
                    let over = pass.extent().await.unwrap().exact().is_some();
                    if over && hands_over || unread() == 3 && !hands_over {
                        break;
                    }
                    assert!(started.elapsed() < Duration::from_secs(20), "{what}: {}", unread());
                    tokio::task::yield_now().await;
                }
                assert!(unread() > 1, "{what}");

                let last = reaches(&pass, from as u64 + 1000).await - 10;
                pass.hint_folded(hinted.then_some(last));
                let other = another();
                for parcel in 0..6 {
                    let Claim::Decode(decoding) = cache.claim(&other, parcel) else {
                        panic!("{what}: a miss")
                    };
                    let slot = cache.slot_among(SLOT as usize, 2);
                    drop(decoding.land(DecodedParcel { slot, len: 1 }));
                }
                assert_eq!(cache.retention.lock().unwrap().parcels.len(), 2, "{what}");
                let before = stream.read.load(Ordering::Relaxed);
                let read = pass.read_range(last, 10).await.unwrap();
                assert!(read[..] == payload[last as usize..last as usize + 10], "{what}");
                let kept = stream.read.load(Ordering::Relaxed) == before;
                assert_eq!(kept, hinted, "{what}");
            }
        }
    }
}

/// **Text its parcels are gone from is read again by the pass's one decode behind its
/// frontier**, whichever readers come for it at once, into the read alone: no parcel
/// is filed of it, the pass is billed that decode beside the frontier's ("D344"), and
/// an open stream's advice leaves a piece none to draw for ("D348").
#[tokio::test(flavor = "multi_thread")]
async fn text_no_parcel_holds_is_decoded_inside_the_pass_s_bill() {
    let payload = lz4_test_payload();
    for passes in Passes::all(&payload) {
        let stream = passes.counted();
        let pass = passes.over(&stream);
        let (_registered, scanning) = gathering(&pass, 8);
        pass.read_range(0, SLOT as usize).await.unwrap();
        let advice = pass.partitions(0..u64::MAX, 30_000, 1 << 30);
        assert!(advice.placing().is_some() && advice.decoded().is_none(), "{}", passes.codec);
        let bill = advice.worker_memory();
        assert!(bill.at(1) >= 2 * bill.decoder(), "{}: two decodes", passes.codec);
        assert_eq!(advice.mapping_memory(30_000), bill, "{}: its line in it", passes.codec);
        // Its rows gathered, the frontier goes no further.
        drop(scanning);

        let cache = &pass.holdings().decoding().parcels;
        let other = another();
        for parcel in 0..6 {
            let Claim::Decode(decoding) = cache.claim(&other, parcel) else { panic!("a miss") };
            let slot = cache.slot_among(SLOT as usize, 2);
            drop(decoding.land(DecodedParcel { slot, len: 1 }));
        }
        // The parcel of the text read again below.
        let filed = || {
            let retention = cache.retention.lock().unwrap();
            let others = |key: &ParcelKey| {
                key.is(&ParcelKey { stream: (&other).into(), parcel: key.parcel })
            };
            retention.parcels.iter().any(|held| held.key.parcel == 0 && !others(&held.key))
        };
        assert!(!filed(), "{}: not dropped", passes.codec);
        for again in 0..2 {
            let decoded = stream.read.load(Ordering::Relaxed);
            let read = |at: usize| {
                let pass = pass.clone();
                tokio::spawn(async move { (at, pass.read_range(at as u64, 900).await.unwrap()) })
            };
            for read in (0..8).map(|reader| read(1000 * reader)).collect::<Vec<_>>() {
                let (at, read) = read.await.unwrap();
                assert!(read[..] == payload[at..at + 900], "{} at {at}", passes.codec);
            }
            let what = format!("{}, again: {again}", passes.codec);
            assert!(stream.read.load(Ordering::Relaxed) > decoded, "{what}: no decode");
            assert!(!filed(), "{what}: filed");
        }
    }
}

/// **A pass running ahead places a leader's pieces**, each a parcel it filed, a
/// piece's end waited for where it is not decoded yet: from inside the read the
/// leader made in step with it, whose text the first piece reads back, to the
/// stream's end, **every compressed byte decoded once**.
#[tokio::test(flavor = "multi_thread")]
async fn a_pass_places_a_leader_s_pieces_and_decodes_nothing_twice() {
    let payload = lz4_test_payload();
    for passes in Passes::all(&payload) {
        let stream = passes.counted();
        let pass = passes.over(&stream);
        let run = ReadingRun::new(Parallelism::workers(8, 4 << 30));
        let _registered = run.register(&pass);
        pass.holdings().set_read_size(30_000);
        // A preamble's read, and its scan's, from where the preamble ended.
        pass.read_range(0, 30_000).await.unwrap();
        pass.read_range(500, 30_000).await.unwrap();
        let scanning = pass.holdings().scanning();
        let _threads = scanning.leads(4);
        let from = 1000;
        let advice = pass.partitions(from..u64::MAX, 30_000, 1 << 30);
        let placing = advice.placing().cloned().expect("it runs ahead");
        // An entry's, or a tar's member's, is counted from its own first byte.
        let shifted = advice.clone().counted_from(100);
        let ends = (placing.piece_end(from), shifted.placing().unwrap().piece_end(from - 100));
        if let (Placed::At(end), shifted) = ends {
            assert_eq!(shifted, Placed::At(end - 100), "{}", passes.codec);
        }
        pass.hint_folded(Some(from));
        let (mut at, mut out, mut pieces) = (from, std::collections::VecDeque::new(), 0);
        let mut read = payload[..from as usize].to_vec();
        loop {
            let moved = placing.moved();
            match placing.piece_end(at) {
                Placed::At(end) if out.len() < 4 => {
                    assert!(end > at && end - at <= SLOT, "{}: {at}..{end}", passes.codec);
                    let source = pass.clone();
                    let len = (end - at) as usize;
                    out.push_back(tokio::spawn(async move { source.read_range(at, len).await }));
                    (at, pieces) = (end, pieces + 1);
                    continue;
                }
                Placed::Over if out.is_empty() => break,
                Placed::At(_) | Placed::Over => {}
                Placed::Coming | Placed::Resting if out.is_empty() => {
                    tokio::time::timeout(Duration::from_secs(20), moved).await.unwrap();
                    continue;
                }
                Placed::Coming | Placed::Resting => {}
            }
            let folded = out.pop_front().expect("one is out").await.unwrap().unwrap();
            read.extend_from_slice(&folded);
            pass.hint_folded(Some(read.len() as u64));
        }
        pass.hint_folded(None);
        assert!(read == payload, "{}", passes.codec);
        assert!(pieces > 5, "{}: {pieces}", passes.codec);
        let again = stream.read.load(Ordering::Relaxed) - passes.stored();
        assert!(again < passes.stored() / 100, "{}: {again} bytes read again", passes.codec);
    }
}
