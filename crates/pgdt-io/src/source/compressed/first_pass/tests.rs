use std::num::NonZeroU64;

use super::super::{
    CompressionIndex, FrameHead, GzipFirstPass, Lz4FirstPass, ZlibFirstPass, ZstdFirstPass,
};
use crate::test_support::{
    gzip_compress, lz4_indexed, lz4_test_payload, written, zlib_stream, zstd_indexed,
};
use crate::{CheckpointBudget, OwnedSource, Parallelism, ReadingRun, WindowStore};

use super::*;

mod ahead;
mod unmet;

/// **The indexed source a pass hands over to is built over the pass's
/// owner** and draws from the decode budget the pass did: a run registered and
/// a reader parked with the pair before the end reach it with nothing replayed, the tasks ahead of the frontier afforded
/// by the owner's runs, and a run ending after the hand-over is heard there
/// once (`docs/design/decisions.md`, "D324", "D327", "D332").
#[tokio::test]
async fn the_indexed_source_is_built_over_the_pass_s_owner() {
    let payload = lz4_test_payload();
    let file = gzip_compress(&payload);
    let stored = std::fs::metadata(file.path()).unwrap().len();
    let feed = Feed::file(file.path()).unwrap();
    let pass = GzipFirstPass::fresh("gzip".into(), feed, stored, &WindowStore::default());
    let pass = Arc::new(pass.unwrap());
    let owned = crate::OwnedSource::built(Arc::clone(&pass));
    let run = ReadingRun::new(Parallelism::workers(4, 1 << 30));
    let registered = run.register(&owned);
    let parked = crate::ParkedReader::park(&owned);
    assert_eq!(pass.holdings.together(), Parallelism::workers(4, 1 << 30), "what tasks see");
    read_out(&*owned, 0, &payload, "gzip").await;
    assert!(pass.done.get().is_some(), "handed over");
    assert!(Arc::ptr_eq(&pass.budget, &owned.holdings().decoding()), "one budget");
    assert_eq!((owned.holdings().seated(), owned.holdings().parked()), (3, 1));
    drop(parked);
    drop(registered);
    assert_eq!(owned.holdings().seated(), 0, "the run ended once");
}

/// **A dump is recommended the workers its length can feed** (`docs/design/decisions.md`,
/// "D2"), whatever its codec: one while it is stored in a parcel's bytes, and from
/// there a ceiling at one for the pass and one a parcel where its rows are gathered,
/// never under the count a run passing them by takes. Only its length is asked, so
/// each is a short dump with holes behind it.
#[tokio::test]
async fn a_dump_is_recommended_the_workers_its_length_can_feed() {
    use crate::RowWork::{Passed, Recorded};
    let payload = lz4_test_payload();
    let given = crate::cores::given();
    for codec in Passes::all(&payload).iter().filter(|codec| codec.resumes()) {
        for (mib, ceiling) in [(1, None), (2, Some(3)), (9, Some(10)), (4096, Some(4097))] {
            let what = format!("{}, {mib} MiB", codec.codec);
            codec.file.as_file().set_len(mib << 20).unwrap();
            let origin = crate::Origin::local(codec.file.path());
            let store = WindowStore::default();
            let opened = crate::open(&origin, crate::KnownCompression::Unknown, &store).await;
            let crate::Recognized::Source(source) = opened.unwrap() else { panic!("{what}") };
            assert_eq!(source.dump().in_first_pass(), Some(codec.codec), "{what}");
            let Recommendation::Workers(passing) = source.default_workers(Passed) else {
                panic!("{what}: a count")
            };
            let (recorded, workers) = match ceiling {
                None => (Recommendation::Workers(1), 1),
                Some(most) => (Recommendation::Ceiling(given.min(most)), given.min(most)),
            };
            assert_eq!(source.default_workers(Recorded), recorded, "{what}");
            assert!(passing <= workers, "{what}: {passing}");
        }
    }
}

/// A codec's file of one member or frame, and how a test opens a pass over it:
/// from its start at [`SPACING`], or resumed over an index. "zlib" is gzip's
/// other framing, one stream and nothing after it.
struct Passes {
    codec: &'static str,
    file: tempfile::NamedTempFile,
    /// Whether a pass over a counted stream of it fetches that.
    fetched: bool,
}

/// The spacing the budget's tests place checkpoints at: a dozen pallets or so
/// over the payload, whose windows outweigh any share of it.
const SPACING: NonZeroU64 = NonZeroU64::new(200 * 1024).unwrap();

impl Passes {
    fn all(payload: &[u8]) -> Vec<Passes> {
        let of = |codec, file| Passes { codec, file, fetched: false };
        vec![
            of("gzip", gzip_compress(payload)),
            of("zlib", written(&zlib_stream(payload))),
            of("lz4", lz4_indexed(payload, SPACING.get()).0),
            of("zstd", zstd_indexed(payload, SPACING.get()).0),
        ]
    }

    /// Each codec's, and each again to be fetched.
    fn fed(payload: &[u8]) -> Vec<Passes> {
        let fetched = Self::all(payload).into_iter().map(|of| Passes { fetched: true, ..of });
        Self::all(payload).into_iter().chain(fetched).collect()
    }

    /// The codec, and how its stream comes, as a failure names it.
    fn called(&self) -> String {
        format!("{}, fetched: {}", self.codec, self.fetched)
    }

    /// Whether an unfinished index of its is ever resumed over: an archive's
    /// entry's, which a zlib stream is, is saved nowhere
    /// (`docs/design/decisions.md`, "D333").
    fn resumes(&self) -> bool {
        self.codec != "zlib"
    }

    fn stored(&self) -> u64 {
        std::fs::metadata(self.file.path()).unwrap().len()
    }

    fn fresh(&self, store: &WindowStore) -> OwnedSource {
        self.fresh_over(Feed::file(self.file.path()).unwrap(), store)
    }

    /// The pass over `feed`, told the file's length.
    fn fresh_over(&self, feed: Feed, store: &WindowStore) -> OwnedSource {
        let (named, stored) = (self.codec.into(), self.stored());
        match self.codec {
            "gzip" => GzipFirstPass::spaced(named, feed, stored, SPACING, store).unwrap().into(),
            _ => self.serial(feed, Some(stored), store),
        }
    }

    /// The serial pass over `feed`, told its stream ends at `end`.
    fn serial(&self, feed: Feed, end: Option<u64>, store: &WindowStore) -> OwnedSource {
        let named = self.codec.into();
        match self.codec {
            "zlib" => ZlibFirstPass::spaced(named, feed, end, SPACING, store).unwrap().into(),
            "lz4" => Lz4FirstPass::spaced(named, feed, end, SPACING, store).into(),
            "zstd" => {
                let window = 2 << 20;
                let spacing = pgdt_zstd_seek::Spacing::uniform(SPACING);
                ZstdFirstPass::spaced(named, feed, end, spacing, window, None, store).into()
            }
            other => unreachable!("{other}'s pass is not the serial one"),
        }
    }

    fn resumed(&self, index: CompressionIndex, store: &WindowStore) -> OwnedSource {
        self.resumed_over(Feed::file(self.file.path()).unwrap(), index, store)
    }

    fn resumed_over(
        &self,
        feed: Feed,
        index: CompressionIndex,
        store: &WindowStore,
    ) -> OwnedSource {
        let (named, stored) = (self.codec.into(), self.stored());
        match index {
            CompressionIndex::Gzip(index) => {
                GzipFirstPass::resumed(named, feed, stored, index, store).unwrap().into()
            }
            CompressionIndex::Lz4(index) => {
                Lz4FirstPass::resumed(named, feed, stored, index, store).unwrap().into()
            }
            CompressionIndex::Zstd(index) => {
                let bytes = std::fs::read(self.file.path()).unwrap();
                let head = FrameHead { leading: &bytes[..32], behind: &[], behind_at: 0 };
                let pass = ZstdFirstPass::resumed(named, feed, stored, index, head, None, store);
                pass.unwrap().into()
            }
            CompressionIndex::Xz(_) => unreachable!("no first pass builds an xz table"),
        }
    }
}

/// Each checkpoint's plaintext and compressed offset.
fn checkpoints(index: &CompressionIndex) -> Vec<(u64, u64)> {
    match index {
        CompressionIndex::Gzip(index) => {
            index.index.checkpoints().iter().map(|c| (c.plaintext, c.bit / 8)).collect()
        }
        CompressionIndex::Lz4(index) => {
            index.index.checkpoints().iter().map(|c| (c.plaintext, c.offset)).collect()
        }
        CompressionIndex::Zstd(index) => {
            index.index.checkpoints().iter().map(|c| (c.plaintext, c.offset)).collect()
        }
        CompressionIndex::Xz(_) => unreachable!("no first pass builds an xz table"),
    }
}

/// The bytes each checkpoint's window takes, stored.
fn stored_windows(index: &CompressionIndex) -> Vec<u64> {
    let count = index.window_count().unwrap();
    (0..count).map(|c| index.stored_window(c).unwrap().len() as u64).collect()
}

/// `pass`, read on from `from` to its end: what is left of `payload`.
async fn read_out(pass: &dyn ByteRangeSource, from: usize, payload: &[u8], what: &str) {
    let read = pass.read_at_most(from as u64, payload.len() + 1).await.unwrap();
    assert!(read[..] == payload[from..], "{what}");
}

/// **A pass places its checkpoints within its budget, whatever the codec**: each
/// the spacing owes is kept where its window fits the share of the bytes before
/// it and passed over where it does not, so the index is inside the share at
/// every checkpoint, holds only places the unbudgeted index holds where no place
/// but the start needs no window, as here, and says what
/// it took and how many it passed over; each pallet, wider, reads back.
///
/// **A pass stopped anywhere and resumed builds the index one pass builds**, its
/// spend the same, going on within the share the index was placed within and
/// not the one its own store states.
#[tokio::test]
async fn a_pass_places_its_checkpoints_within_its_budget() {
    let payload = lz4_test_payload();
    for passes in Passes::all(&payload) {
        let codec = passes.codec;
        let pass = passes.fresh(&WindowStore::default().unbudgeted());
        read_out(&*pass, 0, &payload, codec).await;
        let every = pass.dump().compression_index().unwrap();
        let spend = every.window_spend().unwrap();
        assert_eq!(spend.stored, stored_windows(&every).iter().sum::<u64>(), "{codec}");
        assert_eq!(spend.passed_over, 0, "{codec}");

        // Half of what they all take.
        let points = spend.stored * 10_000 / passes.stored() / 2;
        let budget = CheckpointBudget::basis_points(u32::try_from(points).unwrap());
        let store = WindowStore::default().budgeted(budget);
        let pass = passes.fresh(&store);
        read_out(&*pass, 0, &payload, codec).await;
        let within = pass.dump().compression_index().unwrap();
        let (placed, windows) = (checkpoints(&within), stored_windows(&within));
        let mut taken = 0;
        for (&(_, passed), window) in placed.iter().zip(&windows) {
            taken += window;
            assert!(taken <= passed * points / 10_000, "{codec}: {taken} bytes {passed} in");
        }
        assert!(placed.len() > 2, "{codec}: {placed:?}");
        assert!(placed.iter().all(|at| checkpoints(&every).contains(at)), "{codec}");
        let spend = within.window_spend().unwrap();
        assert_eq!((spend.budget, spend.stored), (budget, taken), "{codec}");
        assert_eq!(spend.passed_over as usize, checkpoints(&every).len() - placed.len(), "{codec}");
        for at in (0..payload.len() - 100).step_by(70_001).rev() {
            let read = pass.read_range(at as u64, 100).await.unwrap();
            assert!(read[..] == payload[at..at + 100], "{codec}: at {at}");
        }

        if !passes.resumes() {
            continue;
        }
        for stop in (0..payload.len()).step_by(payload.len() / 7) {
            let what = format!("{codec}, stopped at {stop}");
            let stopped = passes.fresh(&store);
            stopped.read_range(0, stop).await.unwrap();
            let partial = stopped.dump().compression_index().unwrap();
            let resumes = checkpoints(&partial).last().unwrap().0 as usize;
            let resumed = passes.resumed(partial, &WindowStore::default().unbudgeted());
            read_out(&*resumed, resumes, &payload, &what).await;
            let index = resumed.dump().compression_index().unwrap();
            assert_eq!(index, within, "{what}");
            assert_eq!(index.window_spend(), within.window_spend(), "{what}");
        }
    }
}

/// **No budget keeps only the checkpoints needing no window**: a file of one
/// member or frame whose places all need one is one pallet, each passed over, and
/// reads back;
/// one of several is cut at each member's or frame's start.
#[tokio::test]
async fn no_budget_keeps_only_the_checkpoints_needing_no_window() {
    let payload = lz4_test_payload();
    let store = WindowStore::nameless_in("/nowhere").budgeted(CheckpointBudget::NONE);
    for passes in Passes::all(&payload) {
        let codec = passes.codec;
        let pass = passes.fresh(&store);
        read_out(&*pass, 0, &payload, codec).await;
        let index = pass.dump().compression_index().unwrap();
        assert_eq!(index.pallet_count(), 1, "{codec}");
        let spend = index.window_spend().unwrap();
        assert_eq!((spend.budget, spend.stored), (CheckpointBudget::NONE, 0), "{codec}");
        assert!(spend.passed_over > 2, "{codec}: {spend:?}");
        assert!(pass.read_range(300_000, 100).await.unwrap()[..] == payload[300_000..300_100]);

        if codec == "zlib" {
            continue;
        }
        let once = std::fs::read(passes.file.path()).unwrap();
        let twice = Passes { codec, file: written(&[&once[..], &once].concat()), fetched: false };
        let pass = twice.fresh(&store);
        read_out(&*pass, 0, &[&payload[..], &payload].concat(), codec).await;
        let index = pass.dump().compression_index().unwrap();
        let at = checkpoints(&index);
        assert_eq!(at, [(0, 0), (payload.len() as u64, once.len() as u64)], "{codec}");
    }
}

/// **A pass its window store stops answers an index a later pass resumes
/// from, whatever the codec**: the checkpoint whose window could not be kept is
/// taken back, so every window the index names reads back, the one a pass from
/// the start holds and those one resumed was handed alike; and a pass resumed
/// from it builds the index an unstopped pass builds.
#[tokio::test]
async fn a_pass_its_store_stops_answers_an_index_that_resumes() {
    let payload = lz4_test_payload();
    let store = WindowStore::default().unbudgeted();
    let refusing = WindowStore::nameless_in("/nowhere").unbudgeted();
    for passes in Passes::all(&payload) {
        let codec = passes.codec;
        let whole = passes.fresh(&store);
        read_out(&*whole, 0, &payload, codec).await;
        let expected = whole.dump().compression_index().unwrap();

        let halfway = passes.fresh(&store);
        halfway.read_range(0, payload.len() / 2).await.unwrap();
        let partial = halfway.dump().compression_index().unwrap();
        let resumed = passes.resumes().then(|| {
            let held = checkpoints(&partial);
            (passes.resumed(partial, &refusing), held)
        });
        let fresh = (passes.fresh(&refusing), vec![(0, 0)]);
        for (pass, held) in [fresh].into_iter().chain(resumed) {
            let from = held.last().unwrap().0;
            let refused = pass.read_at_most(from, payload.len()).await.unwrap_err().to_string();
            assert!(refused.contains("/nowhere"), "{codec}: {refused}");
            let index = pass.dump().compression_index().unwrap();
            assert_eq!(checkpoints(&index), held, "{codec}");
            assert_eq!(stored_windows(&index), stored_windows(&expected)[..held.len()], "{codec}");
            if passes.resumes() {
                let again = passes.resumed(index, &store);
                read_out(&*again, from as usize, &payload, codec).await;
                let built = again.dump().compression_index().unwrap();
                assert_eq!(built, expected, "{codec}, from {from}");
                assert_eq!(built.window_spend(), expected.window_spend(), "{codec}, from {from}");
            }
        }
    }
}

/// **A file replaced by rename during its pass is read as the file the pass
/// opened, whatever the codec**: the indexed source it hands over to reads the
/// pass's descriptor, not the path, so reads behind the end read the original's
/// bytes, and the length and time the pass answers are the original's.
#[tokio::test]
async fn a_file_renamed_over_during_its_pass_is_read_as_opened() {
    let payload = lz4_test_payload();
    let half = payload.len() / 2;
    for passes in Passes::all(&payload) {
        let codec = passes.codec;
        let (stored, modified) = {
            let meta = std::fs::metadata(passes.file.path()).unwrap();
            (meta.len(), meta.modified().unwrap())
        };
        let pass = passes.fresh(&WindowStore::default());
        let read = pass.read_range(0, half).await.unwrap();
        assert!(read[..] == payload[..half], "{codec}");

        let replacement = written(b"another file entirely, of another length");
        std::fs::rename(replacement.path(), passes.file.path()).unwrap();

        read_out(&*pass, half, &payload, codec).await;
        let extent = pass.extent().await.unwrap();
        assert_eq!(extent, Extent::Exact(payload.len() as u64), "{codec}: handed over");
        for at in (0..payload.len() - 100).step_by(70_001).rev() {
            let read = pass.read_range(at as u64, 100).await.unwrap();
            assert!(read[..] == payload[at..at + 100], "{codec}: at {at}");
        }
        assert_eq!(pass.dump().identity().stored_size().await.unwrap(), stored, "{codec}");
        assert_eq!(pass.dump().identity().modified().await.unwrap(), Some(modified), "{codec}");
    }
}

/// **A read waiting for the pass while another hands it over answers from the
/// indexed source without waiting on itself**: the pool the pass answers its
/// reads out of is the indexed source's too, so a read that took its buffer
/// before the hand-over gives it back before that source takes its own
/// (`docs/design/decisions.md`, "D5", "D332"). One slot, a loop that may wait,
/// and the read made on a thread of its own against a bounded receive, so a
/// read holding its buffer fails this rather than hanging the suite.
#[test]
fn a_read_overtaken_by_the_hand_over_gives_its_buffer_back_first() {
    let payload = lz4_test_payload();
    let file = gzip_compress(&payload);
    let stored = std::fs::metadata(file.path()).unwrap().len();
    let feed = Feed::file(file.path()).unwrap();
    let pass = GzipFirstPass::fresh("gzip".into(), feed, stored, &WindowStore::default()).unwrap();
    let Feed::Pulled { stream, owner } = &pass.feed else { unreachable!("a local file's") };
    let run = ReadingRun::new(Parallelism::Serial { memory_bytes: Some(1) });
    owner.hear(run, true);
    owner.set_policy(crate::WaitPolicy::MayWait);
    let pool = &pass.budget.pool;
    assert_eq!(pool.slots(), 1);

    let mut turn = pass.lock();
    let (sent, received) = std::sync::mpsc::channel();
    let read = pass.blocking_read().unwrap();
    std::thread::spawn(move || {
        let _ = sent.send(read.read_range(300_000, 100).map(|bytes| bytes.to_vec()));
    });
    let started = std::time::Instant::now();
    while pool.charged() == 0 {
        assert!(started.elapsed() < std::time::Duration::from_secs(20), "it takes its buffer");
        std::thread::yield_now();
    }

    let len = payload.len() + 1;
    let (job, out) = (Job::Read { offset: 0, len }, pool.obtain_now(len));
    let mut doing = Doing::of(job, Some(out));
    pass.pull(&mut turn, stream, &mut doing).unwrap();
    assert_eq!((doing.filled, doing.ended), (payload.len(), true));
    pass.hand_over(&turn).unwrap();
    drop(turn);
    let read =
        received.recv_timeout(std::time::Duration::from_secs(20)).expect("no wait on itself");
    assert!(read.unwrap() == payload[300_000..300_100]);
}
