//! No more decoders alive than readers still reading, on either arm
//! (`docs/design/decisions.md`, "D322"): counted at the codec, where each is
//! made and freed, so what is held is not the list's own count.

use std::ops::Range;
use std::sync::Barrier;
use std::sync::atomic::{AtomicUsize, Ordering};

use pgdt_core::Error;

use super::super::super::file::tests::parcels::Coded;
use super::super::super::{CompressionIndex, Parcels};
use super::*;
use crate::test_support::*;
use crate::{
    ByteRangeSource, CheckpointBudget, CompressedFileSource, FetchedCompressedSource,
    LocalFileSource, Parallelism,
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
    source: Arc<dyn ByteRangeSource>,
    standing: Arc<Standing>,
    parcels: Parcels,
    alive: Arc<Alive>,
}

impl Arm {
    /// Both arms over `coded` at `index`, announced `jobs` readers.
    fn both(coded: &Coded, index: CompressionIndex, jobs: usize) -> [Arm; 2] {
        let path = coded.file.path();
        let counting = |codec: &Arc<dyn Codec>, alive: &Arc<Alive>| {
            Arc::new(Counting { codec: Arc::clone(codec), alive: Arc::clone(alive) })
        };
        let (local_alive, fetched_alive) = (Arc::default(), Arc::default());
        let mut local = CompressedFileSource::with_index(path, index.clone()).unwrap();
        local.codec = counting(&local.codec, &local_alive);
        let transport = Arc::new(LocalFileSource::open(path).unwrap());
        let mut fetched =
            FetchedCompressedSource::with_index(transport, coded.stored(), index).unwrap();
        fetched.codec = counting(&fetched.codec, &fetched_alive);
        let parcels = local.codec.parcels().clone();
        let standing = [Arc::clone(&local.standing), Arc::clone(&fetched.standing)];
        let [local_standing, fetched_standing] = standing;
        let arms = [
            Arm {
                what: format!("{}, local", coded.codec),
                source: Arc::new(local),
                standing: local_standing,
                parcels: parcels.clone(),
                alive: local_alive,
            },
            Arm {
                what: format!("{}, fetched", coded.codec),
                source: Arc::new(fetched),
                standing: fetched_standing,
                parcels,
                alive: fetched_alive,
            },
        ];
        arms.iter().for_each(|arm| {
            arm.source.hint_parallelism(Parallelism::workers(jobs, 1 << 30));
        });
        arms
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
        for arm in Arm::both(&coded, index, 1) {
            arm.read(several).await;
            assert_eq!(arm.counts(), (1, 1, 1), "{}: one stands", arm.what);
            arm.read(one).await;
            assert_eq!(arm.counts(), (0, 1, 0), "{}: never two", arm.what);
        }
    }
}

/// **The decoders standing are the readers still reading less the decodes in
/// hand**: with three readers announced and three decoders standing, two reads
/// that each begin one at once leave one standing, three alive and never more;
/// a reader parking then drops it, the two in hand being the readers left;
/// and those two stand as their reads end, until a second parks and the run
/// completes.
#[tokio::test]
async fn no_more_decoders_are_alive_than_readers_still_reading() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        let index = coded.index(Some(CheckpointBudget::NONE)).await;
        for arm in Arm::both(&coded, index, 3) {
            let arm = Arc::new(arm);
            let what = &arm.what;
            // Each lands before every decoder standing, so each begins one.
            for parcel in [8, 6, 4] {
                arm.read(parcel).await;
            }
            assert_eq!(arm.counts(), (3, 3, 3), "{what}: one a reader stands");

            let look = |arm: &Arm| {
                let at_once = arm.counts();
                arm.source.hint_parked(true);
                (at_once, arm.counts())
            };
            let (at_once, parked) = arm.at_once(&[2, 0], look).await;
            assert_eq!(at_once, (3, 3, 1), "{what}: two in hand, one standing");
            assert_eq!(parked, (2, 3, 0), "{what}: one parked, two in hand");
            assert_eq!(arm.counts(), (2, 3, 2), "{what}: both stand");
            arm.source.hint_parked(true);
            assert_eq!(arm.counts(), (1, 3, 1), "{what}: two parked");
            arm.source.complete_reads().await.unwrap();
            assert_eq!(arm.counts(), (0, 3, 0), "{what}: none past the run");
        }
    }
}

/// **More reads at once than readers announced each keep their decoder**, as
/// two scans of one dump make, the source knowing one's count: four reads at
/// once under two announced leave four standing, each to go on from where it
/// stands, until a run's reads complete and two are the count again.
#[tokio::test]
async fn reads_at_once_past_the_readers_announced_keep_their_decoders() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        let index = coded.index(Some(CheckpointBudget::NONE)).await;
        for arm in Arm::both(&coded, index, 2) {
            let arm = Arc::new(arm);
            let what = &arm.what;
            let at_once = arm.at_once(&[6, 4, 2, 0], Arm::counts).await;
            assert_eq!(at_once, (4, 4, 0), "{what}: four in hand");
            assert_eq!(arm.counts(), (4, 4, 4), "{what}: four stand");
            let begun = arm.standing.begun();
            for parcel in [7, 5, 3, 1] {
                arm.read(parcel).await;
            }
            assert_eq!(arm.standing.begun(), begun, "{what}: each went on");
            assert_eq!(arm.counts(), (4, 4, 4), "{what}: four stand");

            arm.source.complete_reads().await.unwrap();
            // Past what the parcel cache retains, so each is decoded.
            for parcel in [10, 9, 8] {
                arm.read(parcel).await;
            }
            assert_eq!(arm.counts(), (2, 4, 2), "{what}: two announced, two stand");
        }
    }
}
