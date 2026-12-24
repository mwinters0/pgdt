//! No more decoders alive than readers still reading, on either arm
//! (`docs/design/decisions.md`, "D322"): counted at the codec, where each is
//! made and freed, so what is held is not the list's own count.

use std::ops::Range;
use std::sync::Barrier;
use std::sync::atomic::{AtomicUsize, Ordering};

use pgdt_core::Error;

use super::super::super::file::tests::parcels::Coded;
use super::super::super::{CompressionIndex, Parcels};
use super::super::ParcelCache;
use super::*;
use crate::source::ByteRangeSource;
use crate::source::pool::POOL_DEPTH;
use crate::test_support::*;
use crate::{
    CheckpointBudget, CompressedFileSource, FetchedCompressedSource, LocalFileSource, OwnedSource,
    Parallelism, ReadingRun,
};

/// How many decoders are alive, and the most there have been.
#[derive(Default)]
struct Alive {
    now: AtomicUsize,
    most: AtomicUsize,
    /// Where set, each decoder begun waits here twice: until as many are begun
    /// at once as it counts, and until the test has looked, which judges once
    /// the gate has opened, a failure before it leaving the reads waiting.
    gate: Mutex<Option<Arc<Barrier>>>,
}

impl Alive {
    fn one_more(self: &Arc<Self>) -> Counted {
        let now = self.now.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(now, Ordering::SeqCst);
        Counted(Arc::clone(self))
    }
}

/// One decoder alive.
struct Counted(Arc<Alive>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.now.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A codec counting the decoders it makes, a pallet decoded whole holding one
/// as a pallet begun does.
struct Counting {
    codec: Arc<dyn Codec>,
    alive: Arc<Alive>,
}

impl Codec for Counting {
    fn name(&self) -> &'static str {
        self.codec.name()
    }
    fn index(&self) -> CompressionIndex {
        self.codec.index()
    }
    fn plaintext_size(&self) -> u64 {
        self.codec.plaintext_size()
    }
    fn compressed_size(&self) -> u64 {
        self.codec.compressed_size()
    }
    fn pallet_count(&self) -> usize {
        self.codec.pallet_count()
    }
    fn pallets_in(&self, range: Range<u64>) -> Range<usize> {
        self.codec.pallets_in(range)
    }
    fn plaintext(&self, pallet: usize) -> Option<Range<u64>> {
        self.codec.plaintext(pallet)
    }
    fn compressed(&self, pallet: usize) -> Option<Range<u64>> {
        self.codec.compressed(pallet)
    }
    fn parcels(&self) -> &Parcels {
        self.codec.parcels()
    }
    fn pulling_footprint(&self) -> u64 {
        self.codec.pulling_footprint()
    }
    fn lending_footprint(&self) -> u64 {
        self.codec.lending_footprint()
    }
    fn decode(&self, pallet: usize, source: &dyn Positioned, out: &mut [u8]) -> Result<()> {
        let _counted = self.alive.one_more();
        self.codec.decode(pallet, source, out)
    }
    fn begin(&self, pallet: usize, source: &dyn Positioned) -> Result<Box<dyn PalletRead>> {
        let counted = self.alive.one_more();
        let gate = self.alive.gate.lock().unwrap().clone();
        if let Some(gate) = gate {
            gate.wait();
            gate.wait();
        }
        Ok(Box::new(CountedRead { read: self.codec.begin(pallet, source)?, _counted: counted }))
    }
}

struct CountedRead {
    read: Box<dyn PalletRead>,
    _counted: Counted,
}

impl PalletRead for CountedRead {
    fn position(&self) -> u64 {
        self.read.position()
    }
    fn compressed_position(&self) -> Option<u64> {
        self.read.compressed_position()
    }
    fn is_finished(&self) -> bool {
        self.read.is_finished()
    }
    fn parcel(&self) -> usize {
        self.read.parcel()
    }
    fn read_parcel(&mut self, source: &dyn Positioned, nth: usize, out: &mut [u8]) -> Result<()> {
        self.read.read_parcel(source, nth, out)
    }
    fn skip_parcel(&mut self, source: &dyn Positioned) -> Result<()> {
        self.read.skip_parcel(source)
    }
    fn advance_to(&mut self, source: &dyn Positioned, to: u64) -> Result<()> {
        self.read.advance_to(source, to)
    }
    fn read(&mut self, source: &dyn Positioned, out: &mut [u8]) -> Result<usize> {
        self.read.read(source, out)
    }
    fn complete(self: Box<Self>, source: &dyn Positioned) -> Result<()> {
        self.read.complete(source)
    }
}

/// One arm over a file, its decoders counted.
struct Arm {
    what: String,
    source: crate::OwnedSource,
    standing: Arc<Standing>,
    parcels: Parcels,
    cache: Arc<ParcelCache>,
    alive: Arc<Alive>,
}

impl Arm {
    /// Both arms over `coded` at `index`, no run reading either.
    fn both(coded: &Coded, index: CompressionIndex) -> [Arm; 2] {
        let path = coded.file.path();
        let counting = |codec: &Arc<dyn Codec>, alive: &Arc<Alive>| {
            Arc::new(Counting { codec: Arc::clone(codec), alive: Arc::clone(alive) })
        };
        let (local_alive, fetched_alive) = (Arc::default(), Arc::default());
        let mut local = CompressedFileSource::with_index(path, index.clone()).unwrap();
        local.codec = counting(&local.codec, &local_alive);
        let transport = OwnedSource::from(LocalFileSource::open(path).unwrap());
        let mut fetched =
            FetchedCompressedSource::with_index(&transport, coded.stored(), index).unwrap();
        fetched.codec = counting(&fetched.codec, &fetched_alive);
        let parcels = local.codec.parcels().clone();
        let (of_local, of_fetched) = (&local.charge.budget, &fetched.charge.budget);
        let held = [of_local, of_fetched]
            .map(|budget| (Arc::clone(&budget.standing), Arc::clone(&budget.parcels)));
        let [(local_standing, local_cache), (fetched_standing, fetched_cache)] = held;
        [
            Arm {
                what: format!("{}, local", coded.codec),
                source: local.into(),
                standing: local_standing,
                parcels: parcels.clone(),
                cache: local_cache,
                alive: local_alive,
            },
            Arm {
                what: format!("{}, fetched", coded.codec),
                source: fetched.into(),
                standing: fetched_standing,
                parcels,
                cache: fetched_cache,
                alive: fetched_alive,
            },
        ]
    }

    /// Registered with a run of `jobs` readers of its own, until what this
    /// answers is dropped.
    fn run(&self, jobs: usize) -> crate::test_support::Heard<'_> {
        crate::test_support::heard(
            ReadingRun::new(Parallelism::workers(jobs, 1 << 30)),
            &self.source,
        )
    }

    /// Read a few bytes inside parcel `parcel` of the file.
    async fn read(&self, parcel: usize) {
        let at = self.parcels.plaintext(parcel).unwrap().start + 17;
        let read = self.source.read_range(at, 10).await;
        assert_eq!(read.map_err(|e: Error| e.to_string()).unwrap().len(), 10, "{}", self.what);
    }

    /// Read inside each of `parcels` at once, each read beginning a decoder,
    /// and answer what `look` does while all are in hand.
    async fn at_once<T>(self: &Arc<Self>, parcels: &[usize], look: impl FnOnce(&Self) -> T) -> T {
        let gate = Arc::new(Barrier::new(parcels.len() + 1));
        *self.alive.gate.lock().unwrap() = Some(Arc::clone(&gate));
        let read = |&parcel: &usize| {
            let arm = Arc::clone(self);
            tokio::spawn(async move { arm.read(parcel).await })
        };
        let reads: Vec<_> = parcels.iter().map(read).collect();
        let wait = || {
            let gate = Arc::clone(&gate);
            tokio::task::spawn_blocking(move || gate.wait())
        };
        wait().await.unwrap();
        let seen = look(self);
        wait().await.unwrap();
        for read in reads {
            read.await.unwrap();
        }
        *self.alive.gate.lock().unwrap() = None;
        seen
    }

    /// Decoders alive now, the most there have been, and those standing.
    fn counts(&self) -> (usize, usize, usize) {
        let most = self.alive.most.load(Ordering::SeqCst);
        (self.alive.now.load(Ordering::SeqCst), most, self.standing.len())
    }
}

/// An index of `coded` holding a pallet of several parcels and one of one, at
/// the first share that leaves such a pair, and the first parcel of each.
async fn of_both_kinds(coded: &Coded) -> (CompressionIndex, usize, usize) {
    let stored = coded.index(None).await.window_spend().unwrap().stored;
    for tenths in (1..10).rev() {
        let share = u32::try_from(stored * 1_000 * tenths / coded.stored()).unwrap();
        let index = coded.index(Some(CheckpointBudget::basis_points(share))).await;
        let source = CompressedFileSource::with_index(coded.file.path(), index.clone()).unwrap();
        let parcels = source.codec.parcels();
        let first = |one: bool| {
            let mut pallets = (0..index.pallet_count()).map(|pallet| parcels.of_pallet(pallet));
            pallets.find(|of| (of.len() == 1) == one).map(|of| of.start)
        };
        if let (Some(several), Some(one)) = (first(false), first(true)) {
            return (index, several, one);
        }
    }
    panic!("{}: no share leaves a pallet of one parcel beside one of several", coded.codec);
}

/// **A pallet of one parcel's decode is one of its reader's**: in a file
/// holding both kinds of pallet, one reader that left a decoder standing in a
/// pallet of several and then reads a pallet of one holds one decoder, the
/// standing one freed before the other is made.
#[tokio::test]
async fn a_pallet_of_one_parcel_is_decoded_in_place_of_a_standing_decoder() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        let (index, several, one) = of_both_kinds(&coded).await;
        for arm in Arm::both(&coded, index) {
            let _run = arm.run(1);
            arm.read(several).await;
            assert_eq!(arm.counts(), (1, 1, 1), "{}: one stands", arm.what);
            arm.read(one).await;
            assert_eq!(arm.counts(), (0, 1, 0), "{}: never two", arm.what);
        }
    }
}

/// **The decoders standing are the readers still reading less the decodes in
/// hand**: with a run of three readers and three decoders standing, two reads
/// that each begin one at once leave one standing, three alive and never more;
/// a reader parking then drops it, the two in hand being the readers left;
/// and those two stand as their reads end, until a second parks and the run
/// ends, its reads completing dropping neither.
#[tokio::test]
async fn no_more_decoders_are_alive_than_readers_still_reading() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        let index = coded.index(Some(CheckpointBudget::NONE)).await;
        for arm in Arm::both(&coded, index) {
            let arm = Arc::new(arm);
            let (what, run) = (&arm.what, arm.run(3));
            // Each lands before every decoder standing, so each begins one.
            for parcel in [8, 6, 4] {
                arm.read(parcel).await;
            }
            assert_eq!(arm.counts(), (3, 3, 3), "{what}: one a reader stands");

            let look = |arm: &Arm| {
                let at_once = arm.counts();
                arm.source.holdings().park(true);
                (at_once, arm.counts())
            };
            let (at_once, parked) = arm.at_once(&[2, 0], look).await;
            assert_eq!(at_once, (3, 3, 1), "{what}: two in hand, one standing");
            assert_eq!(parked, (2, 3, 0), "{what}: one parked, two in hand");
            assert_eq!(arm.counts(), (2, 3, 2), "{what}: both stand");
            arm.source.holdings().park(true);
            assert_eq!(arm.counts(), (1, 3, 1), "{what}: two parked");
            arm.source.complete_reads().await.unwrap();
            assert_eq!(arm.counts(), (1, 3, 1), "{what}: the reads complete, the run reading on");
            drop(run);
            assert_eq!(arm.counts(), (0, 3, 0), "{what}: none past the run");
        }
    }
}

/// **Two runs reading one source at once each keep a decoder a reader, and no
/// more**: four reads at once by two runs of two readers leave four standing,
/// each to go on from where it stands; one run's reads completing drops none
/// of them, and its end leaves the two the other's readers stand for
/// (`docs/design/decisions.md`, "D324").
#[tokio::test]
async fn two_runs_reading_at_once_each_keep_a_decoder_a_reader() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        let index = coded.index(Some(CheckpointBudget::NONE)).await;
        for arm in Arm::both(&coded, index) {
            let arm = Arc::new(arm);
            let (what, one, other) = (&arm.what, arm.run(2), arm.run(2));
            let at_once = arm.at_once(&[6, 4, 2, 0], Arm::counts).await;
            assert_eq!(at_once, (4, 4, 0), "{what}: four in hand");
            assert_eq!(arm.counts(), (4, 4, 4), "{what}: four stand");
            let begun = arm.standing.begun();
            for parcel in [7, 5, 3, 1] {
                arm.read(parcel).await;
            }
            assert_eq!(arm.standing.begun(), begun, "{what}: each went on");
            arm.source.complete_reads().await.unwrap();
            assert_eq!(arm.counts(), (4, 4, 4), "{what}: one run's reads complete");

            drop(one);
            assert_eq!(arm.counts(), (2, 4, 2), "{what}: the other's two stand");
            // Past what the parcel cache retains, so each is decoded.
            for parcel in [10, 9, 8] {
                arm.read(parcel).await;
            }
            assert_eq!(arm.counts(), (2, 4, 2), "{what}: and no more");
            drop(other);
            assert_eq!(arm.counts(), (0, 4, 0), "{what}: none past the last");
        }
    }
}

/// **A read outliving the last run leaves nothing standing behind it**: eight
/// decodes in hand as the run ends, as a cancelled run's readers leave them,
/// free their decoders as they end, and their parcels, landing past the drain
/// that end made, are drained again, the source keeping what its pool's
/// [`POOL_DEPTH`] slots hold.
#[tokio::test]
async fn a_decode_outliving_its_run_leaves_no_decoder_and_no_parcel_past_the_depth() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        let index = coded.index(Some(CheckpointBudget::NONE)).await;
        for arm in Arm::both(&coded, index) {
            let arm = Arc::new(arm);
            let what = &arm.what;
            let run = ReadingRun::new(Parallelism::workers(8, 1 << 30));
            arm.source.holdings().hear(run, true);
            let ends = |arm: &Arm| arm.source.holdings().hear(run, false);
            arm.at_once(&[7, 6, 5, 4, 3, 2, 1, 0], ends).await;
            assert_eq!(arm.counts(), (0, 8, 0), "{what}: none stands");
            let retained = arm.cache.retention.lock().unwrap().parcels.len();
            let kept = retained + arm.cache.pool.free_len();
            assert!(kept <= POOL_DEPTH, "{what}: {kept} parcels kept, {retained} retained");
        }
    }
}

/// **A reader's one decoder is one whichever stream it stands in**
/// (`docs/design/decisions.md`, "D332"): one reader going from one stream of a
/// dump to another and back, a parcel of each in turn, holds one decoder alive,
/// the one it left standing in the other freed before the next is made.
#[tokio::test]
async fn one_reader_of_two_streams_holds_one_decoder() {
    let payload = lz4_test_payload();
    let (owner, alive) = (bare_holdings(), Arc::<Alive>::default());
    let mut sources = Vec::new();
    for coded in Coded::all(&payload) {
        let index = coded.index(Some(CheckpointBudget::NONE)).await;
        let file = Arc::new(crate::source::local::DumpFile::open(coded.file.path()).unwrap());
        let over = CompressedFileSource::with_index_in(file, coded.stored(), index, None, &owner);
        let mut source = over.unwrap();
        source.codec =
            Arc::new(Counting { codec: Arc::clone(&source.codec), alive: Arc::clone(&alive) });
        sources.push(source);
    }
    owner.hear(ReadingRun::new(Parallelism::workers(1, 1 << 30)), true);
    for parcel in [0, 1, 2, 3] {
        for source in &sources {
            let at = source.codec.parcels().plaintext(parcel).unwrap().start + 17;
            let got = source.read_range(at, 10).await.unwrap();
            assert!(got[..] == payload[at as usize..at as usize + 10]);
            assert_eq!(alive.now.load(Ordering::SeqCst), 1, "the one it reads through");
        }
    }
    assert_eq!(alive.most.load(Ordering::SeqCst), 1, "never two");
}
