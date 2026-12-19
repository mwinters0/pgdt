use std::num::NonZeroU64;

use super::super::{FrameHead, GzipFirstPass, Lz4FirstPass, ZstdFirstPass};
use crate::test_support::{
    ParkCounting, gzip_compress, lz4_indexed, lz4_test_payload, written, zstd_indexed,
};
use crate::{CheckpointBudget, LocalFileSource, Parallelism, WindowStore};

use super::*;

/// **A park announced during the pass reaches the indexed source**: the
/// pass keeps the count of readers parked and replays it at the hand-over,
/// as it does every read loop's hint but the run's floor, which the codec's
/// pass alone hears (`docs/design/decisions.md`, "D162").
#[test]
fn the_readers_parked_during_the_pass_are_replayed_on_the_indexed_source() {
    let hints = Hints { parked: 2, ..Hints::default() };
    let done = ParkCounting::default();
    hints.replay(&done);
    assert_eq!(done.parked(), 2, "each reader parked at the hand-over, once");
}

/// **The runs reading as the pass hands over are registered with the indexed
/// source**, each as many times as with the pass, one that ended before it not
/// (`docs/design/decisions.md`, "D324").
#[test]
fn the_runs_reading_at_the_hand_over_are_registered_with_the_indexed_source() {
    let runs = [2, 3, 4].map(|jobs| ReadingRun::new(Parallelism::workers(jobs, 1 << 20)));
    let mut hints = Hints::default();
    for (run, reading) in
        [(0, true), (1, true), (2, true), (1, true), (2, false)].map(|(n, r)| (runs[n], r))
    {
        hints.runs.hear(run, reading);
    }
    let done = LocalFileSource::open(written(b"1").path()).unwrap();
    hints.replay(&done);
    assert_eq!(done.seated(), 5, "the readers of the two reading");
    done.hint_run(runs[1], false);
    assert_eq!(done.seated(), 5, "registered twice");
    done.hint_run(runs[1], false);
    assert_eq!(done.seated(), 2);
}

/// A codec's file of one member or frame, and how a test opens a pass over it:
/// from its start at [`SPACING`], or resumed over an index.
struct Passes {
    codec: &'static str,
    file: tempfile::NamedTempFile,
}

/// The spacing the budget's tests place checkpoints at: a dozen pallets or so
/// over the payload, whose windows outweigh any share of it.
const SPACING: NonZeroU64 = NonZeroU64::new(200 * 1024).unwrap();

impl Passes {
    fn all(payload: &[u8]) -> Vec<Passes> {
        vec![
            Passes { codec: "gzip", file: gzip_compress(payload) },
            Passes { codec: "lz4", file: lz4_indexed(payload, SPACING.get()).0 },
            Passes { codec: "zstd", file: zstd_indexed(payload, SPACING.get()).0 },
        ]
    }

    fn stored(&self) -> u64 {
        std::fs::metadata(self.file.path()).unwrap().len()
    }

    fn fresh(&self, store: &WindowStore) -> Box<dyn ByteRangeSource> {
        let (named, stored) = (self.codec.to_string(), self.stored());
        let feed = Feed::file(self.file.path()).unwrap();
        match self.codec {
            "gzip" => Box::new(GzipFirstPass::spaced(named, feed, stored, SPACING, store).unwrap()),
            "lz4" => Box::new(Lz4FirstPass::spaced(named, feed, stored, SPACING, store)),
            _ => {
                let window = 2 << 20;
                let spacing = pgdt_zstd_seek::Spacing::uniform(SPACING);
                Box::new(ZstdFirstPass::spaced(named, feed, stored, spacing, window, None, store))
            }
        }
    }

    fn resumed(&self, index: CompressionIndex, store: &WindowStore) -> Box<dyn ByteRangeSource> {
        let (named, stored) = (self.codec.to_string(), self.stored());
        let feed = Feed::file(self.file.path()).unwrap();
        match index {
            CompressionIndex::Gzip(index) => {
                Box::new(GzipFirstPass::resumed(named, feed, stored, index, store).unwrap())
            }
            CompressionIndex::Lz4(index) => {
                Box::new(Lz4FirstPass::resumed(named, feed, stored, index, store).unwrap())
            }
            CompressionIndex::Zstd(index) => {
                let bytes = std::fs::read(self.file.path()).unwrap();
                let head = FrameHead { leading: &bytes[..32], behind: &[], behind_at: 0 };
                let pass = ZstdFirstPass::resumed(named, feed, stored, index, head, None, store);
                Box::new(pass.unwrap())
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
        let every = pass.compression_index().unwrap();
        let spend = every.window_spend().unwrap();
        assert_eq!(spend.stored, stored_windows(&every).iter().sum::<u64>(), "{codec}");
        assert_eq!(spend.passed_over, 0, "{codec}");

        // Half of what they all take.
        let points = spend.stored * 10_000 / passes.stored() / 2;
        let budget = CheckpointBudget::basis_points(u32::try_from(points).unwrap());
        let store = WindowStore::default().budgeted(budget);
        let pass = passes.fresh(&store);
        read_out(&*pass, 0, &payload, codec).await;
        let within = pass.compression_index().unwrap();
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

        for stop in (0..payload.len()).step_by(payload.len() / 7) {
            let what = format!("{codec}, stopped at {stop}");
            let stopped = passes.fresh(&store);
            stopped.read_range(0, stop).await.unwrap();
            let partial = stopped.compression_index().unwrap();
            let resumes = checkpoints(&partial).last().unwrap().0 as usize;
            let resumed = passes.resumed(partial, &WindowStore::default().unbudgeted());
            read_out(&*resumed, resumes, &payload, &what).await;
            let index = resumed.compression_index().unwrap();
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
        let index = pass.compression_index().unwrap();
        assert_eq!(index.pallet_count(), 1, "{codec}");
        let spend = index.window_spend().unwrap();
        assert_eq!((spend.budget, spend.stored), (CheckpointBudget::NONE, 0), "{codec}");
        assert!(spend.passed_over > 2, "{codec}: {spend:?}");
        assert!(pass.read_range(300_000, 100).await.unwrap()[..] == payload[300_000..300_100]);

        let once = std::fs::read(passes.file.path()).unwrap();
        let twice = Passes { codec, file: written(&[&once[..], &once].concat()) };
        let pass = twice.fresh(&store);
        read_out(&*pass, 0, &[&payload[..], &payload].concat(), codec).await;
        let index = pass.compression_index().unwrap();
        let at = checkpoints(&index);
        assert_eq!(at, [(0, 0), (payload.len() as u64, once.len() as u64)], "{codec}");
    }
}
