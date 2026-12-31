//! A pass decoding ahead of its readers: what they read against what a pass
//! decoding in its reader's read answers, how far ahead it goes and when it does
//! not, and what becomes of the parcels it filed.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use crate::partition::{HeldBack, Placed};
use crate::source::RegisteredRun;
use crate::source::compressed::parcels::{Claim, DecodedParcel, Held, ParcelKey, Stream};
use crate::source::compressed::{Codec, CompressedFileSource};
use crate::source::holdings::Scanning;
use crate::test_support::{bare_holdings, xz_compress, xz_test_payload};

use super::*;

/// The bytes fetched, exactly those asked for.
impl ByteRangeSource for Counted {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(async move {
            let mut read = vec![0; len];
            let got = self.read_at(offset, &mut read).unwrap();
            assert_eq!(got, len, "a read past the object's end");
            // As a body arrives, later than it is asked for.
            tokio::task::yield_now().await;
            Ok(read.into())
        })
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async move { Ok(Extent::Exact(self.bytes.len() as u64)) })
    }
}

impl crate::Ownerless for Counted {}

/// Of an object of no time, its bytes all there is to tell it by.
impl crate::Identity for Counted {
    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        Box::pin(async { Ok(None) })
    }

    fn stored_size(&self) -> Pin<Box<dyn Future<Output = Result<u64>> + Send + '_>> {
        Box::pin(async { Ok(self.bytes.len() as u64) })
    }
}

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

    /// The pass over `stream`, pulled or fetched, its windows unbudgeted.
    fn over(&self, stream: &Arc<Counted>) -> OwnedSource {
        let stream = Arc::clone(stream);
        let feed = match self.fetched {
            true => Feed::Fetched(OwnedSource::ownerless(stream)),
            false => Feed::Pulled { stream, owner: bare_holdings() },
        };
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
        // A fetched one is read on the runtime alone.
        let next = match pass.blocking_read().filter(|_| here) {
            Some(read) => read.read_at_most(at, len),
            None => pass.read_at_most(at, len).await,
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
    for passes in Passes::fed(&payload) {
        let serial = passes.fresh(&WindowStore::default().unbudgeted());
        read_out(&*serial, 0, &payload, passes.codec).await;
        let expected = serial.dump().compression_index().unwrap();
        for (len, here) in [(10_007, true), (64 << 10, false), (700_000, true), (1, true)] {
            let what = format!("{}, {len} at a time, here: {here}", passes.called());
            let stream = passes.counted();
            let pass = passes.over(&stream);
            let _reading = gathering(&pass, 8);
            if len == 1 {
                // A byte at a time, for one parcel's end alone.
                reads_bytes(&pass, &payload).await;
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
async fn reads_bytes(pass: &OwnedSource, payload: &[u8]) {
    let here = pass.blocking_read();
    // Past the longest a parcel of any codec runs here.
    for (at, byte) in payload.iter().enumerate().take(SLOT as usize + 10) {
        let read = match &here {
            Some(read) => read.read_range(at as u64, 1),
            None => pass.read_range(at as u64, 1).await,
        };
        assert_eq!(read.unwrap()[..], [*byte], "at {at}");
    }
}

/// **A pass goes no further ahead than a few parcels, whatever the count**, and
/// goes on as its readers come to each.
#[tokio::test(flavor = "multi_thread")]
async fn a_pass_goes_a_few_parcels_ahead_whatever_the_count() {
    let payload = lz4_test_payload();
    for passes in Passes::fed(&payload) {
        for jobs in [2, 64] {
            let what = format!("{} at {jobs}", passes.called());
            let pass = passes.over(&passes.counted());
            let _reading = gathering(&pass, jobs);
            for at in (0..payload.len() / 2).step_by(50_000) {
                let read = pass.read_range(at as u64, 50_000).await.unwrap();
                assert!(read[..] == payload[at..at + 50_000], "{what}: at {at}");
                // The reader's own, and what is filed past it.
                let past = if at == 0 { 2 * SPACING.get() } else { at as u64 + 50_000 };
                let ahead = reaches(&pass, past).await;
                assert!(ahead <= at as u64 + 4 * SLOT, "{what}: {ahead} at {at}");
            }
            let cache = &pass.holdings().decoding().parcels;
            assert!(cache.retention.lock().unwrap().parcels.len() <= 4, "{what}");
        }
    }
}

/// **A read coming to the frontier over parcels nobody has read is filed one more**,
/// whatever room is left: the text past it is the next read's, decoded once.
#[tokio::test(flavor = "multi_thread")]
async fn a_read_past_the_parcels_unread_is_filed_its_own() {
    let payload = lz4_test_payload();
    for passes in Passes::fed(&payload) {
        let what = passes.called();
        let pass = passes.over(&passes.counted());
        let _reading = gathering(&pass, 8);
        pass.read_range(0, 1000).await.unwrap();
        let retained = || {
            let decoding = pass.holdings().decoding();
            let retention = decoding.parcels.retention.lock().unwrap();
            retention.parcels.iter().filter(|held| held.unread).count()
        };
        let started = Instant::now();
        while retained() < 3 {
            assert!(started.elapsed() < Duration::from_secs(20), "{what}");
            tokio::task::yield_now().await;
        }
        let at = reaches(&pass, 0).await;
        let read = pass.read_range(at, 1000).await.unwrap();
        assert!(read[..] == payload[at as usize..at as usize + 1000], "{what}");
        let end = reaches(&pass, at).await;
        assert!(end >= at + SPACING.get() / 2, "{what}: {at} to {end}");
    }
}

/// **The decode stays in its reader's read where running ahead buys nothing or
/// is not billed**: at one worker, where nobody gathers or checks what is read,
/// where what the pass's workers are billed holds no parcels beside its decodes,
/// and where as many scan as there are workers.
#[tokio::test(flavor = "multi_thread")]
async fn a_pass_stays_in_step_where_running_ahead_buys_nothing() {
    let payload = lz4_test_payload();
    for passes in Passes::fed(&payload) {
        for case in ["one worker", "nothing gathered", "a small bill", "as many scan"] {
            let what = format!("{}, {case}", passes.called());
            let pass = passes.over(&passes.counted());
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
    for passes in Passes::fed(&payload) {
        let fresh = || passes.over(&passes.counted());
        let bill = fresh().default_worker_memory(chunk, crate::RowWork::Recorded).unwrap();
        for jobs in [1, 2, 3, 4, 8, 24] {
            let what = format!("{} at {jobs}", passes.called());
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
        assert!(
            ahead(&fresh(), Parallelism::workers(2, held)).await.is_some(),
            "{}",
            passes.called()
        );
        assert!(ahead(&fresh(), Parallelism::workers(2, short)).await.is_none());
        assert_eq!(bill.affords(short, 8), 1, "{}: a carve of one", passes.called());
    }
}

/// **A fetched pass is billed as a local one is, and the pieces its download holds**
/// with it: two for the frontier, once whatever the count, and two for each task
/// ahead of it (`docs/design/decisions.md`, "D344"). It recommends one worker
/// whatever its rows, and what alone keeps it from running ahead is what would keep
/// a local one ("D2", "D64").
#[tokio::test(flavor = "multi_thread")]
async fn a_fetched_pass_is_billed_its_download_with_its_pass() {
    use crate::RowWork::{Passed, Recorded, Replayed};
    let payload = lz4_test_payload();
    let chunk = 1 << 20;
    for passes in Passes::all(&payload) {
        let local = passes.over(&passes.counted());
        let passes = Passes { fetched: true, ..passes };
        let fetched = passes.over(&passes.counted());
        for work in [Recorded, Passed, Replayed] {
            assert_eq!(fetched.default_workers(work), Recommendation::Workers(1), "{work:?}");
            let bill = |pass: &OwnedSource| pass.default_worker_memory(chunk, work).unwrap();
            for jobs in [1, 2, 3, 8] {
                let what = format!("{} at {jobs}, {work:?}", passes.codec);
                // The payload's gzip is one reach, so none has a task here.
                let piece = if passes.codec == "gzip" { 4 << 20 } else { 1 << 20 };
                assert_eq!(bill(&fetched).at(jobs), bill(&local).at(jobs) + 2 * piece, "{what}");
            }
        }
        for pass in [&fetched, &local] {
            let run = ReadingRun::new(Parallelism::workers(8, 1));
            let _registered = run.register(pass);
            let held_back = || pass.partitions(0..payload.len() as u64, chunk, 1).held_back();
            assert_eq!(held_back(), Some(HeldBack::RowsPassed), "{}", passes.codec);
            let _scanning = pass.holdings().scanning();
            let bill = pass.default_worker_memory(chunk, Recorded).unwrap();
            assert_eq!(held_back(), Some(HeldBack::Budget(bill)), "{}", passes.codec);
        }
    }
}

/// A transport over a file's bytes, failing or silent from an offset on.
struct Failing {
    inner: Counted,
    from: u64,
    how: Mutex<Fails>,
    /// How many reads are waiting for bytes that never come.
    waiting: Arc<()>,
}

#[derive(Clone, Copy, PartialEq)]
enum Fails {
    /// Not at all.
    Never,
    Cancelled,
    Refused,
    Changed,
    Silent,
}

impl ByteRangeSource for Failing {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(async move {
            let how = *self.how.lock().unwrap();
            if offset + (len as u64) <= self.from {
                return self.inner.read_range(offset, len).await;
            }
            match how {
                Fails::Never => self.inner.read_range(offset, len).await,
                Fails::Cancelled => {
                    Err(pgdt_core::Error::ScanCancelled { scanned_through: offset })
                }
                Fails::Refused => {
                    Err(pgdt_core::Error::Remote { url: "u".into(), message: "gone".into() })
                }
                Fails::Changed => {
                    Err(pgdt_core::Error::SourceChangedWhileRead { differences: "d".into() })
                }
                Fails::Silent => {
                    let _waiting = Arc::clone(&self.waiting);
                    std::future::pending().await
                }
            }
        })
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        self.inner.extent()
    }
}

impl crate::Ownerless for Failing {}

impl crate::Identity for Failing {
    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        self.inner.modified()
    }

    fn stored_size(&self) -> Pin<Box<dyn Future<Output = Result<u64>> + Send + '_>> {
        self.inner.stored_size()
    }
}

impl Failing {
    /// Of `passes`' file, from four fifths of it on, past a gzip download's first
    /// piece.
    fn over(passes: &Passes, how: Fails) -> Arc<Self> {
        let inner = Arc::into_inner(passes.counted()).unwrap();
        let from = passes.stored() * 4 / 5;
        Arc::new(Self { inner, from, how: Mutex::new(how), waiting: Arc::default() })
    }
}

/// The pass over a payload long enough to fail far from its ends, and that payload.
fn long_payload() -> Vec<u8> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let word = |_| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        format!("{state:016x}\n").into_bytes()
    };
    (0..600_000).flat_map(word).collect()
}

/// **What stops a fetch stops the pass there, told to each read that comes to it in
/// its own words and kind**, however far ahead it was met; and a cancellation, which
/// is the run's and no failure of the stream, stops nothing for good: a later run
/// reads on, every byte.
#[tokio::test(flavor = "multi_thread")]
async fn a_fetch_failing_ahead_is_told_to_each_read_that_comes_to_it() {
    let payload = long_payload();
    for passes in Passes::fed(&payload).into_iter().filter(|passes| passes.fetched) {
        for how in [Fails::Refused, Fails::Changed, Fails::Cancelled] {
            let what = passes.called();
            let transport = Failing::over(&passes, how);
            let feed = Feed::Fetched(OwnedSource::ownerless(Arc::clone(&transport)));
            let pass = passes.fresh_over(feed, &WindowStore::default().unbudgeted());
            let _reading = gathering(&pass, 4);
            pass.holdings().set_read_size(30_000);
            let mut at = 0;
            let stopped = loop {
                match pass.read_at_most(at, 30_000).await {
                    Ok(read) => {
                        assert!(read[..] == payload[at as usize..][..read.len()], "{what}: {at}");
                        at += read.len() as u64;
                    }
                    Err(stopped) => break stopped,
                }
            };
            assert!(at > payload.len() as u64 / 3, "{what}: {at} read before it");
            let again = pass.read_at_most(at, 30_000).await.unwrap_err();
            for stopped in [stopped, again] {
                let told = match stopped {
                    pgdt_core::Error::ScanCancelled { .. } => Fails::Cancelled,
                    pgdt_core::Error::Remote { .. } => Fails::Refused,
                    pgdt_core::Error::SourceChangedWhileRead { .. } => Fails::Changed,
                    other => panic!("{what}: {other}"),
                };
                assert!(told == how, "{what}");
            }
            if how == Fails::Cancelled {
                *transport.how.lock().unwrap() = Fails::Never;
                let (read, stopped) = reads(&pass, 30_000, false).await;
                assert!(stopped.is_none() && read == payload, "{what}: {stopped:?}");
            }
        }
    }
}

/// **A fetched pass dropped while its decode ahead waits for bytes leaves the fetch**,
/// which might never end, and nothing it filed.
#[tokio::test(flavor = "multi_thread")]
async fn a_fetched_pass_dropped_leaves_its_fetch() {
    let payload = long_payload();
    // A gzip task fetching for itself outlives the pass it is of.
    let one_decode = |passes: &Passes| passes.fetched && passes.codec != "gzip";
    for passes in Passes::fed(&payload).into_iter().filter(one_decode) {
        let transport = Failing::over(&passes, Fails::Silent);
        let feed = Feed::Fetched(OwnedSource::ownerless(Arc::clone(&transport)));
        let pass = passes.fresh_over(feed, &WindowStore::default().unbudgeted());
        let holdings = pass.holdings().clone();
        holdings.hear(ReadingRun::new(Parallelism::workers(4, 4 << 30)), true);
        let _scanning = holdings.scanning();
        let waits = || Arc::strong_count(&transport.waiting) > 1;
        let started = Instant::now();
        let mut at = 0;
        while !waits() {
            assert!(started.elapsed() < Duration::from_secs(20), "{}", passes.called());
            let read = pass.read_at_most(at, 30_000);
            if let Ok(read) = tokio::time::timeout(Duration::from_millis(200), read).await {
                at += read.unwrap().len() as u64;
            }
        }
        drop(pass);
        let cache = &holdings.decoding().parcels;
        while waits() || !cache.retention.lock().unwrap().parcels.is_empty() {
            assert!(started.elapsed() < Duration::from_secs(20), "{}", passes.called());
            tokio::task::yield_now().await;
        }
    }
}

/// **What stops the frontier is heard by the read that comes to it, past the
/// text before it**, however far ahead it was met: what decoded within a read's
/// length of it is lost, as it is to the read that fails in step with it.
#[tokio::test(flavor = "multi_thread")]
async fn a_pass_ahead_fails_where_one_in_step_does() {
    let payload = lz4_test_payload();
    for passes in Passes::fed(&payload) {
        let whole = std::fs::read(passes.file.path()).unwrap();
        let mut damaged = whole.clone();
        let at = damaged.len() * 3 / 5;
        damaged[at..at + 4000].fill(0xFF);
        let cut = whole[..whole.len() * 3 / 5].to_vec();
        for (how, bytes) in [("damaged", damaged), ("cut short", cut)] {
            let passes =
                Passes { codec: passes.codec, file: written(&bytes), fetched: passes.fetched };
            let serial = passes.fresh(&WindowStore::default().unbudgeted());
            let expected = reads(&serial, 30_000, true).await;
            assert!(expected.1.is_some(), "{}, {how}", passes.called());
            for here in [true, false] {
                let what = format!("{}, {how}, here: {here}", passes.called());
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
    for passes in Passes::fed(&payload) {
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
            assert!(started.elapsed() < Duration::from_secs(20), "{}", passes.called());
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
    for passes in Passes::fed(&payload) {
        for (from, hands_over) in [(0, false), (payload.len() - 450_000, true)] {
            for hinted in [true, false] {
                let what = format!("{}, over: {hands_over}, hinted: {hinted}", passes.called());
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
                let indexed = || {
                    let retention = cache.retention.lock().unwrap();
                    let indexed = |held: &Held<_>| matches!(held.key.stream, Stream::Indexed(_));
                    retention.parcels.iter().any(indexed)
                };
                let started = Instant::now();
                loop {
                    // What it filed is its index's, and then the pass handed over: a
                    // fetched one's end is met before its last parcel is filed.
                    let over = indexed() && pass.extent().await.unwrap().exact().is_some();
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
    for passes in Passes::fed(&payload) {
        let stream = passes.counted();
        let pass = passes.over(&stream);
        let (_registered, scanning) = gathering(&pass, 8);
        pass.read_range(0, SLOT as usize).await.unwrap();
        let advice = pass.partitions(0..u64::MAX, 30_000, 1 << 30);
        assert!(advice.placing().is_some() && advice.decoded().is_none(), "{}", passes.called());
        let bill = advice.worker_memory();
        assert!(bill.at(1) >= 2 * bill.decoder(), "{}: two decodes", passes.called());
        assert_eq!(advice.mapping_memory(30_000), bill, "{}: its line in it", passes.called());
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
        assert!(!filed(), "{}: not dropped", passes.called());
        for again in 0..2 {
            let decoded = stream.read.load(Ordering::Relaxed);
            let read = |at: usize| {
                let pass = pass.clone();
                tokio::spawn(async move { (at, pass.read_range(at as u64, 900).await.unwrap()) })
            };
            for read in (0..8).map(|reader| read(1000 * reader)).collect::<Vec<_>>() {
                let (at, read) = read.await.unwrap();
                assert!(read[..] == payload[at..at + 900], "{} at {at}", passes.called());
            }
            let what = format!("{}, again: {again}", passes.called());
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
    for passes in Passes::fed(&payload) {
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
            assert_eq!(shifted, Placed::At(end - 100), "{}", passes.called());
        }
        pass.hint_folded(Some(from));
        let (mut at, mut out, mut pieces) = (from, std::collections::VecDeque::new(), 0);
        let mut read = payload[..from as usize].to_vec();
        loop {
            let moved = placing.moved();
            match placing.piece_end(at) {
                Placed::At(end) if out.len() < 4 => {
                    assert!(end > at && end - at <= SLOT, "{}: {at}..{end}", passes.called());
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
        assert!(read == payload, "{}", passes.called());
        assert!(pieces > 5, "{}: {pieces}", passes.called());
        let again = stream.read.load(Ordering::Relaxed) - passes.stored();
        assert!(again < passes.stored() / 100, "{}: {again} bytes read again", passes.called());
    }
}
