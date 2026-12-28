//! The fetched arm reading by parcel: a pallet of several parcels gives the
//! rows the same file gives with every checkpoint kept, whatever the reads and
//! however many readers, each fetch a parcel's compressed extent, and a file's
//! charge is the same at any share (`docs/design/decisions.md`, "D323").

use std::sync::atomic::AtomicU64;

use super::super::super::charge::StreamCharge;
use super::super::super::file::tests::parcels::{
    Coded, SPACING, of_either_length, own_reads_stay_in_their_parcels,
};
use crate::CheckpointBudget;
use crate::source::pool::POOL_DEPTH;

use super::*;

/// A transport over a local file that records the longest fetch made through
/// it, so a test can say what one window holds.
struct Widest {
    inner: Arc<dyn ByteRangeSource>,
    widest: Arc<AtomicU64>,
}

impl ByteRangeSource for Widest {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        self.widest.fetch_max(len as u64, Ordering::Relaxed);
        self.inner.read_range(offset, len)
    }
    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<crate::Extent>> + Send + '_>> {
        self.inner.extent()
    }
}

/// The fetched source over the file at `path` and `index`, and the longest
/// fetch it has made.
fn fetched(path: &Path, index: CompressionIndex) -> (FetchedCompressedSource, Arc<AtomicU64>) {
    let widest = Arc::new(AtomicU64::new(0));
    let file = OwnedSource::from(LocalFileSource::open(path).unwrap());
    let stored = std::fs::metadata(path).unwrap().len();
    let transport = file.wrap(|inner| Arc::new(Widest { inner, widest: Arc::clone(&widest) }));
    (FetchedCompressedSource::with_index(&transport, stored, index).unwrap(), widest)
}

/// Offsets every parcel boundary of `source` is near: each parcel's start
/// and a byte either side.
fn near_boundaries(source: &FetchedCompressedSource) -> Vec<u64> {
    let parcels = source.codec.parcels();
    (0..parcels.count())
        .filter_map(|parcel| parcels.plaintext(parcel))
        .flat_map(|parcel| [parcel.start.saturating_sub(1), parcel.start, parcel.start + 1])
        .collect()
}

/// **A pallet of several parcels gives the bytes every checkpoint kept
/// gives**, fetched a parcel's compressed extent at a time: read forward a
/// chunk at a time, backward from the end, and at each parcel's boundary, by
/// one reader and by several at once; every read takes the parcel path, and
/// no fetch is wider than the widest parcel's extent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_fetched_pallet_of_several_parcels_reads_as_every_checkpoint_kept_reads() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        let shares = coded.shares().await;
        assert_eq!(shares[2].1.pallet_count(), 1, "{}: one frame, one pallet", coded.codec);
        for (share, index) in shares {
            let what = format!("{} at {share}", coded.codec);
            let (source, widest) = fetched(coded.file.path(), index);
            assert!(source.charge.parcel_path().is_some(), "{what}");
            let mut at = 0;
            while at < payload.len() {
                let got = source.read_at_most(at as u64, 70_001).await.unwrap();
                assert!(got[..] == payload[at..(at + 70_001).min(payload.len())], "{what}: {at}");
                at += got.len();
            }
            for at in (0..payload.len() - 3_000).step_by(90_001).rev() {
                let got = source.read_range(at as u64, 3_000).await.unwrap();
                assert!(got[..] == payload[at..at + 3_000], "{what}: back at {at}");
            }
            for at in near_boundaries(&source) {
                let at = at.min(payload.len() as u64 - 10);
                let got = source.read_range(at, 10).await.unwrap();
                assert!(got[..] == payload[at as usize..at as usize + 10], "{what}: near {at}");
            }
            let window = source.codec.parcels().widest_compressed();
            assert!(widest.load(Ordering::Relaxed) <= window, "{what}: a parcel's extent");

            read_under(&source, Parallelism::workers(4, 1 << 30));
            let source = Arc::new(source);
            let readers: Vec<_> = (0..4usize)
                .map(|reader| {
                    let (source, payload) = (Arc::clone(&source), payload.clone());
                    tokio::spawn(async move {
                        let step = 37_003 + reader * 1_001;
                        let mut at = reader * 11_000;
                        while at + 5_000 < payload.len() {
                            let got = source.read_range(at as u64, 5_000).await.unwrap();
                            assert!(got[..] == payload[at..at + 5_000], "reader {reader} at {at}");
                            at += step;
                        }
                    })
                })
                .collect();
            for reader in readers {
                reader.await.unwrap();
            }
            assert!(
                source.charge.budget.standing.len() <= 4,
                "{what}: one decoder a reader at most"
            );
            assert!(widest.load(Ordering::Relaxed) <= window, "{what}: a parcel's extent");
        }
    }
}

/// **No fetched read of a piece's own rows crosses a parcel's end**, as no local one's
/// does, at any share ([`own_reads_stay_in_their_parcels`];
/// `docs/design/decisions.md`, "D325").
#[tokio::test]
async fn a_fetched_pieces_own_reads_end_where_their_parcels_do() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        for (share, index) in of_either_length(&coded).await {
            let what = format!("{} at {share}", coded.codec);
            let (source, _) = fetched(coded.file.path(), index);
            assert!(source.charge.parcel_path().is_some(), "{what}");
            let parcels = source.codec.parcels();
            let several = own_reads_stay_in_their_parcels(&source, parcels, &payload, &what);
            assert_eq!(several.await > 0, share != "every", "{what}: a pallet of several parcels");
        }
    }
}

/// **A read landing inside a pallet decodes from the pallet's start, and the
/// decoder it leaves goes on to the next parcel**, handed that parcel's window:
/// one reader of a file of one pallet reads each parcel by one decode, and a
/// read behind, its parcel no longer retained, begins again and answers; the
/// decoder is dropped as the pallet ends and as the run does.
#[tokio::test]
async fn a_fetched_read_inside_a_pallet_and_a_read_behind_each_answer() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        let codec = coded.codec;
        let (source, _) =
            fetched(coded.file.path(), coded.index(Some(CheckpointBudget::NONE)).await);
        let parcels = source.codec.parcels().clone();
        assert!(parcels.count() > POOL_DEPTH + 2, "{codec}: {}", parcels.count());
        let inside = |parcel: usize| parcels.plaintext(parcel).unwrap().start + 17;

        let run = crate::test_support::heard(ReadingRun::new(Parallelism::default()), &source);
        let third = inside(3);
        let got = source.read_range(third, 100).await.unwrap();
        assert!(got[..] == payload[third as usize..third as usize + 100], "{codec}");
        assert_eq!(
            source.charge.budget.standing.len(),
            1,
            "{codec}: the decoder stands past the fourth"
        );
        for parcel in 4..parcels.count() {
            let at = inside(parcel);
            let got = source.read_range(at, 10).await.unwrap();
            assert!(got[..] == payload[at as usize..at as usize + 10], "{codec}: {parcel}");
        }
        assert_eq!(source.charge.budget.standing.len(), 0, "{codec}: the pallet is finished");
        assert_eq!(source.charge.budget.standing.begun(), 1, "{codec}: one decode read them all");

        let behind = inside(1);
        let got = source.read_range(behind, 100).await.unwrap();
        assert!(got[..] == payload[behind as usize..behind as usize + 100], "{codec}: behind");
        assert_eq!(
            source.charge.budget.standing.len(),
            1,
            "{codec}: begun again, standing past the second"
        );
        assert_eq!(source.charge.budget.standing.begun(), 2, "{codec}");
        source.complete_reads().await.unwrap();
        assert_eq!(source.charge.budget.standing.len(), 1, "{codec}: the run reads on");
        drop(run);
        assert_eq!(source.charge.budget.standing.len(), 0, "{codec}: dropped as the run ends");
    }
}

/// **A parcel changed since its pass is refused before a byte of it is
/// served**, the parcels of its pallet before it served, each checked.
#[tokio::test]
async fn a_fetched_damaged_parcel_is_refused_before_a_row_of_it_is_served() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        let codec = coded.codec;
        let index = coded.index(Some(CheckpointBudget::NONE)).await;
        let (probe, _) = fetched(coded.file.path(), index.clone());
        let parcels = probe.codec.parcels().clone();
        let damaged = 5;
        let (start, end) = {
            let parcel = parcels.plaintext(damaged).unwrap();
            (parcel.start, parcel.end)
        };
        let extent = parcels.compressed(damaged).unwrap();
        let mut bytes = std::fs::read(coded.file.path()).unwrap();
        bytes[(extent.start + (extent.end - extent.start) / 2) as usize] ^= 0x5a;
        let file = written(&bytes);
        let (source, _) = fetched(file.path(), index);

        let before = parcels.plaintext(damaged - 1).unwrap().start;
        let got = source.read_range(before, (start - before) as usize).await.unwrap();
        assert!(got[..] == payload[before as usize..start as usize], "{codec}");
        let refused = source.read_range(start + (end - start) / 2, 10).await;
        assert!(refused.is_err(), "{codec}: a changed byte served");
        let refused = source.read_range(start, 1).await;
        assert!(refused.is_err(), "{codec}: its first byte served");
    }
}

/// **A fetched file's charge is the same at any share**: a reader is charged
/// its largest parcel and the widest parcel's window, which a share leaving
/// checkpoints out widens neither of, so what readers of a file hold, and
/// where the parcel path is declined, is one answer whatever its pallets.
#[tokio::test]
async fn a_fetched_files_charge_is_the_same_at_any_share() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        let shares = coded.shares().await;
        let charges: Vec<_> = shares
            .into_iter()
            .map(|(share, index)| {
                let pallet = index.largest_pallet();
                let (source, _) = fetched(coded.file.path(), index);
                let chunk = crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES;
                let whole = 0..payload.len() as u64;
                let charge = (
                    source.default_worker_memory(chunk, crate::RowWork::Replayed),
                    source.parcel_decode_bytes(chunk),
                    source.partitions(whole, chunk, crate::DEFAULT_MEMORY_BUDGET).partition_bytes(),
                );
                (share, pallet, charge)
            })
            .collect();
        let codec = coded.codec;
        assert!(charges[2].1 > charges[0].1, "{codec}: the pallet widens");
        for (share, _, charge) in &charges {
            assert_eq!(*charge, charges[0].2, "{codec} at {share}");
        }
    }
}

/// **A fetched zstd dump of large windows is charged parcels of the shipped
/// spacing**: its slot a parcel, its window a parcel's compressed extent, each
/// narrower than its pallets', and the file reads back.
#[tokio::test]
async fn a_fetched_zstd_file_of_wide_checkpoints_is_charged_its_parcels() {
    let payload = zstd_test_payload();
    let frame = zstd_frame(&payload);
    let spacing = pgdt_zstd_seek::spacing(SPACING, SPACING.get() / 2);
    assert!(spacing.checkpoint > spacing.parcel);
    let index = super::super::super::zstd::held::indexed_spaced(&frame, spacing);
    let file = written(&frame);
    let (source, widest) = fetched(file.path(), CompressionIndex::Zstd(index));
    let codec = &source.codec;
    let largest_parcel = codec.parcels().slot().unwrap() as u64;
    let largest_pallet = codec.index().largest_pallet();
    assert!(largest_pallet > 4 * largest_parcel, "{largest_pallet} against {largest_parcel}");
    assert_eq!(source.charge.cost.parcel.unwrap() as u64, largest_parcel);
    let pallet_window = (0..codec.pallet_count())
        .map(|pallet| codec.compressed(pallet).map(|c| c.end - c.start).unwrap())
        .max()
        .unwrap();
    let window = codec.parcels().widest_compressed();
    assert!(pallet_window > 2 * window, "{pallet_window} against {window}");
    let decoder = codec.lending_footprint();
    assert_eq!(source.charge.cost.decode_bytes, decoder + window, "the window a parcel's");
    let by_pallet = StreamCharge::over(
        bare_holdings().decoding(),
        StreamCost::of(usize::try_from(largest_pallet).ok(), decoder + pallet_window, decoder),
    );
    let chunk = crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES;
    assert!(by_pallet.parcel_decode_bytes(chunk) > source.parcel_decode_bytes(chunk));
    let got = source.read_at_most(0, payload.len() + 1).await.unwrap();
    assert!(got[..] == payload[..]);
    assert!(widest.load(Ordering::Relaxed) <= window, "a parcel's extent fetched");
}

/// The fetched source over `coded` at `index`, under a budget no decoded
/// parcel fits, so every read takes the piecewise arm.
fn fetched_in_pieces(
    coded: &Coded,
    index: CompressionIndex,
) -> (FetchedCompressedSource, Arc<AtomicU64>) {
    let (source, widest) = fetched(coded.file.path(), index);
    read_under(&source, Parallelism::Serial { memory_bytes: Some(1) });
    assert!(source.charge.parcel_path().is_none(), "{}: the piecewise arm", coded.codec);
    (source, widest)
}

/// **The piecewise arm fetches a parcel's compressed extent at a time**, at
/// any share: read forward a chunk at a time, backward from the end, and at
/// each parcel's boundary, it gives the bytes every checkpoint kept gives,
/// and no fetch is wider than the widest parcel's extent its charge names,
/// though the pallet is the whole file where the share keeps no window.
#[tokio::test]
async fn a_fetched_piecewise_read_fetches_a_parcel_at_a_time() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        for (share, index) in coded.shares().await {
            let what = format!("{} at {share}", coded.codec);
            let (source, widest) = fetched_in_pieces(&coded, index);
            let mut at = 0;
            while at < payload.len() {
                let got = source.read_at_most(at as u64, 70_001).await.unwrap();
                assert!(got[..] == payload[at..(at + 70_001).min(payload.len())], "{what}: {at}");
                at += got.len();
            }
            source.complete_reads().await.unwrap();
            for at in (0..payload.len() - 3_000).step_by(90_001).rev() {
                let got = source.read_range(at as u64, 3_000).await.unwrap();
                assert!(got[..] == payload[at..at + 3_000], "{what}: back at {at}");
            }
            for at in near_boundaries(&source) {
                let at = at.min(payload.len() as u64 - 10);
                let got = source.read_range(at, 10).await.unwrap();
                assert!(got[..] == payload[at as usize..at as usize + 10], "{what}: near {at}");
            }
            source.complete_reads().await.unwrap();
            let window = source.codec.parcels().widest_compressed();
            let pallet = source.codec.compressed(0).map(|c| c.end - c.start).unwrap();
            assert!(widest.load(Ordering::Relaxed) <= window, "{what}: a parcel's extent");
            if share == "none" {
                assert!(pallet > 4 * window, "{what}: {pallet} against {window}");
            }
        }
    }
}

/// **A parcel the piecewise arm left part-read owes its check, and one it
/// never read owes nothing**: in a file of one pallet whose sixth parcel is
/// changed, the parcels before it read and leave cleanly, a read inside the
/// sixth is refused by the read or by the run's end, and a read across it is
/// refused.
#[tokio::test]
async fn a_fetched_piecewise_read_checks_the_parcels_it_reads() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        let codec = coded.codec;
        let index = coded.index(Some(CheckpointBudget::NONE)).await;
        let (probe, _) = fetched(coded.file.path(), index.clone());
        let parcels = probe.codec.parcels().clone();
        assert_eq!(probe.codec.pallet_count(), 1, "{codec}: one pallet");
        let damaged = 5;
        let (start, end) = {
            let parcel = parcels.plaintext(damaged).unwrap();
            (parcel.start, parcel.end)
        };
        let extent = parcels.compressed(damaged).unwrap();
        let mut bytes = std::fs::read(coded.file.path()).unwrap();
        bytes[(extent.start + (extent.end - extent.start) / 2) as usize] ^= 0x5a;
        let file = written(&bytes);
        let damaged_file = Coded { codec, file };

        let (source, _) = fetched_in_pieces(&damaged_file, index.clone());
        let inside = parcels.plaintext(damaged - 1).unwrap().start + 17;
        let got = source.read_range(inside, 100).await.unwrap();
        assert!(got[..] == payload[inside as usize..inside as usize + 100], "{codec}");
        source.complete_reads().await.unwrap();

        let middle = start + (end - start) / 2;
        let read = source.read_range(middle, 10).await;
        let left = source.complete_reads().await;
        assert!(read.is_err() || left.is_err(), "{codec}: a changed parcel left unchecked");

        let (source, _) = fetched_in_pieces(&damaged_file, index);
        let across = source.read_range(start - 10, (end - start) as usize + 20).await;
        assert!(across.is_err(), "{codec}: a changed parcel read across");
    }
}

/// **The piecewise arm is charged its chunk and its decode**, on either arm
/// and at any share: the decoder and what it decodes out of — a local file's
/// input chunk, a fetched parcel's window — beside the chunk it fills, the
/// parcel path's charge less its slot.
#[tokio::test]
async fn the_piecewise_arm_is_charged_its_chunk_and_its_decode() {
    let payload = lz4_test_payload();
    let chunk = SCAN_CHUNK_DEFAULT_SIZE_BYTES;
    for coded in Coded::all(&payload) {
        let codec = coded.codec;
        let mut charges = Vec::new();
        for (share, index) in coded.shares().await {
            let (fetched, _) = fetched_in_pieces(&coded, index.clone());
            let local = CompressedFileSource::with_index(coded.file.path(), index).unwrap();
            read_under(&local, Parallelism::Serial { memory_bytes: Some(1) });
            assert!(local.charge.parcel_path().is_none(), "{codec} at {share}");
            let whole = 0..payload.len() as u64;
            let charge = |of: &StreamCharge, advice: Partitioning| {
                assert_eq!(advice.max_partitions(), Some(1), "{codec} at {share}");
                assert_eq!(
                    advice.partition_bytes(),
                    chunk as u64 + of.cost.decode_bytes,
                    "{codec}"
                );
                advice.partition_bytes()
            };
            charges.push((
                charge(&fetched.charge, fetched.partitions(whole.clone(), chunk, 1)),
                charge(&local.charge, local.partitions(whole, chunk, 1)),
            ));
        }
        assert!(charges.iter().all(|c| *c == charges[0]), "{codec}: {charges:?}");
    }
}
