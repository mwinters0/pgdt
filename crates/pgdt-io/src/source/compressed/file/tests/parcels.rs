//! The local arm reading by parcel: a pallet of several parcels gives the rows
//! the same file gives with every checkpoint kept, whatever the reads and
//! however many readers, and a file's charge is the same at any share
//! (`docs/design/decisions.md`, "D322").

use std::num::NonZeroU64;

use super::super::super::charge::StreamCharge;
use super::super::super::codec::Parcels;
use super::super::super::{Feed, GzipFirstPass, Lz4FirstPass, ZstdFirstPass};
use crate::{CheckpointBudget, OwnedSource, WindowStore};

use super::*;

/// The spacing these files' places are owed at: a dozen parcels or so over
/// the payload.
pub(in crate::source::compressed) const SPACING: NonZeroU64 = NonZeroU64::new(200 * 1024).unwrap();

/// One codec's file of one member or frame.
pub(in crate::source::compressed) struct Coded {
    pub(in crate::source::compressed) codec: &'static str,
    pub(in crate::source::compressed) file: tempfile::NamedTempFile,
}

impl Coded {
    pub(in crate::source::compressed) fn all(payload: &[u8]) -> Vec<Coded> {
        vec![
            Coded { codec: "gzip", file: gzip_compress(payload) },
            Coded { codec: "lz4", file: lz4_indexed(payload, SPACING.get()).0 },
            Coded { codec: "zstd", file: zstd_indexed(payload, SPACING.get()).0 },
        ]
    }

    pub(in crate::source::compressed) fn stored(&self) -> u64 {
        std::fs::metadata(self.file.path()).unwrap().len()
    }

    /// The index a first pass at [`SPACING`] builds within `budget`, or with
    /// every checkpoint kept.
    pub(in crate::source::compressed) async fn index(
        &self,
        budget: Option<CheckpointBudget>,
    ) -> CompressionIndex {
        self.index_spaced(budget, SPACING).await
    }

    /// [`Coded::index`], a first pass at `spacing` building it.
    async fn index_spaced(
        &self,
        budget: Option<CheckpointBudget>,
        spacing: NonZeroU64,
    ) -> CompressionIndex {
        let store = match budget {
            Some(budget) => WindowStore::default().budgeted(budget),
            None => WindowStore::default().unbudgeted(),
        };
        let (named, stored) = (self.codec.into(), self.stored());
        let feed = Feed::file(self.file.path()).unwrap();
        let pass: OwnedSource = match self.codec {
            "gzip" => GzipFirstPass::spaced(named, feed, stored, spacing, &store).unwrap().into(),
            "lz4" => Lz4FirstPass::spaced(named, feed, Some(stored), spacing, &store).into(),
            _ => {
                let spacing = pgdt_zstd_seek::Spacing::uniform(spacing);
                ZstdFirstPass::spaced(named, feed, Some(stored), spacing, 2 << 20, None, &store)
                    .into()
            }
        };
        let mut at = 0;
        loop {
            let got = pass.read_at_most(at, 1 << 20).await.unwrap().len();
            if got == 0 {
                break;
            }
            at += got as u64;
        }
        pass.dump().compression_index().unwrap()
    }

    /// The source over this file and `index`.
    fn source(&self, index: CompressionIndex) -> CompressedFileSource {
        CompressedFileSource::with_index(self.file.path(), index).unwrap()
    }

    /// The three indexes of this file: every checkpoint kept, half the
    /// windows' share, and none but those needing no window.
    pub(in crate::source::compressed) async fn shares(
        &self,
    ) -> [(&'static str, CompressionIndex); 3] {
        let every = self.index(None).await;
        let stored = every.window_spend().unwrap().stored;
        let half = CheckpointBudget::basis_points(
            u32::try_from(stored * 10_000 / self.stored() / 2).unwrap(),
        );
        let half = self.index(Some(half)).await;
        let none = self.index(Some(CheckpointBudget::NONE)).await;
        [("every", every), ("half", half), ("none", none)]
    }
}

/// The three shares' indexes of `coded` at [`SPACING`], which no codec's
/// blocks divide, so their parcels are of several lengths, and for lz4 and
/// zstd one more of a single pallet at a spacing their blocks do: parcels of
/// one length, but the file's last.
pub(in crate::source::compressed) async fn of_either_length(
    coded: &Coded,
) -> Vec<(&'static str, CompressionIndex)> {
    let mut indexes = Vec::from(coded.shares().await);
    if coded.codec != "gzip" {
        let even = NonZeroU64::new(256 * 1024).unwrap();
        indexes.push(("even", coded.index_spaced(Some(CheckpointBudget::NONE), even).await));
    }
    indexes
}

/// Offsets every parcel boundary of `source` is near: each parcel's start
/// and a byte either side.
fn near_boundaries(source: &CompressedFileSource) -> Vec<u64> {
    let parcels = source.codec.parcels();
    (0..parcels.count())
        .filter_map(|parcel| parcels.plaintext(parcel))
        .flat_map(|parcel| [parcel.start.saturating_sub(1), parcel.start, parcel.start + 1])
        .collect()
}

/// **A pallet of several parcels gives the bytes every checkpoint kept
/// gives**, read forward a chunk at a time, backward from the end, and at
/// each parcel's boundary, by one reader and by several at once; each share's
/// index holds the same parcels, fewer pallets as its share narrows, and every
/// read takes the parcel path.
#[tokio::test]
async fn a_pallet_of_several_parcels_reads_as_every_checkpoint_kept_reads() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        let shares = coded.shares().await;
        let parcels = shares[0].1.parcel_count();
        assert_eq!(shares[0].1.pallet_count(), parcels, "{}: every place kept", coded.codec);
        assert_eq!(shares[2].1.pallet_count(), 1, "{}: one frame, one pallet", coded.codec);
        for (share, index) in shares {
            let what = format!("{} at {share}", coded.codec);
            assert_eq!(index.parcel_count(), parcels, "{what}");
            let source = coded.source(index);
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

            read_under(&source, Parallelism::workers(4, 1 << 30));
            let source = Arc::new(source);
            let readers: Vec<_> = (0..4usize)
                .map(|reader| {
                    let (source, payload) = (Arc::clone(&source), payload.clone());
                    let read = source.blocking_read().unwrap();
                    std::thread::spawn(move || {
                        let step = 37_003 + reader * 1_001;
                        let mut at = reader * 11_000;
                        while at + 5_000 < payload.len() {
                            let got = read.read_range(at as u64, 5_000).unwrap();
                            assert!(got[..] == payload[at..at + 5_000], "reader {reader} at {at}");
                            at += step;
                        }
                        drop(source);
                    })
                })
                .collect();
            readers.into_iter().for_each(|reader| reader.join().unwrap());
            assert!(
                source.charge.budget.standing.len() <= 4,
                "{what}: one decoder a reader at most"
            );
        }
    }
}

/// **Every read of a piece's own rows over `source`, of `parcels` and a file of
/// `payload`, ends where the parcel it begins in does or where the piece does**,
/// reads back, and so is a slice of one parcel, never put together — over the
/// windows a leader cuts at several counts, from frontiers at each parcel's
/// start and inside it. Answers how many of those pieces covered several
/// parcels, the parcels of `what` being of one length where it is `even`
/// ([`of_either_length`]).
pub(in crate::source::compressed) async fn own_reads_stay_in_their_parcels(
    source: &dyn ByteRangeSource,
    parcels: &Parcels,
    payload: &[u8],
    what: &str,
) -> usize {
    let whole = (0..parcels.count() - 1).filter_map(|n| parcels.plaintext(n));
    let one_length = whole.map(|p| p.end - p.start).all(|len| Some(len as usize) == parcels.slot());
    assert_eq!(one_length, what.ends_with("even"), "{what}: parcels of one length");
    let size = payload.len() as u64;
    let advice = source.partitions(0..size, 8, crate::DEFAULT_MEMORY_BUDGET);
    let mut several = 0;
    for parcel in (0..parcels.count()).filter_map(|n| parcels.plaintext(n)) {
        let inside = parcel.start + (parcel.end - parcel.start) / 3;
        for (from, want) in [(parcel.start, 1), (inside, 1), (inside, 3), (parcel.end - 1, 2)] {
            let window = from..advice.window_end(from, want, size);
            for piece in crate::partition::cut(window, &advice, want) {
                let (mut at, mut reads) = (piece.start, 0);
                while at < piece.end {
                    let len = advice.partition_read().next_len(&(at..piece.end), 8);
                    let end = at + len;
                    let within = parcels.within(at..end);
                    assert_eq!(within.len(), 1, "{what}: {piece:?} read from {at} to {end}");
                    let own = parcels.plaintext(within.start).unwrap();
                    assert_eq!(end, own.end.min(piece.end), "{what}: {piece:?}, a parcel read out");
                    let got = source.read_range(at, len as usize).await.unwrap();
                    assert!(got[..] == payload[at as usize..end as usize], "{what}: {piece:?}");
                    (at, reads) = (end, reads + 1);
                }
                several += usize::from(reads > 1);
            }
        }
    }
    several
}

/// **No read of a piece's own rows crosses a parcel's end**, at any share, over
/// parcels of one length and of several, in pieces of one parcel and of
/// several ([`own_reads_stay_in_their_parcels`];
/// `docs/design/decisions.md`, "D325").
#[tokio::test]
async fn a_local_pieces_own_reads_end_where_their_parcels_do() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        for (share, index) in of_either_length(&coded).await {
            let what = format!("{} at {share}", coded.codec);
            let source = coded.source(index);
            assert!(source.charge.parcel_path().is_some(), "{what}");
            let parcels = source.codec.parcels();
            let several = own_reads_stay_in_their_parcels(&source, parcels, &payload, &what);
            assert_eq!(several.await > 0, share != "every", "{what}: a pallet of several parcels");
        }
    }
}

/// **A read landing inside a pallet decodes from the pallet's start, and the
/// decoder it leaves goes on to the next parcel**: one reader of a file of one
/// pallet reads each parcel by one decode, its decoder standing between them,
/// and a read behind, its parcel no longer retained, begins again and answers;
/// the decoder is dropped as the pallet ends and as the run does.
#[tokio::test]
async fn a_read_inside_a_pallet_and_a_read_behind_each_answer() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        let codec = coded.codec;
        let source = coded.source(coded.index(Some(CheckpointBudget::NONE)).await);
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
async fn a_damaged_parcel_is_refused_before_a_row_of_it_is_served() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        let codec = coded.codec;
        let index = coded.index(Some(CheckpointBudget::NONE)).await;
        let starts: Vec<(u64, u64)> = match &index {
            CompressionIndex::Gzip(i) => {
                i.index.parcel_starts().iter().map(|s| (s.plaintext, s.bit / 8)).collect()
            }
            CompressionIndex::Lz4(i) => {
                i.index.parcel_starts().iter().map(|s| (s.plaintext, s.offset)).collect()
            }
            CompressionIndex::Zstd(i) => {
                i.index.parcel_starts().iter().map(|s| (s.plaintext, s.offset)).collect()
            }
            CompressionIndex::Xz(_) => unreachable!("a first pass's index"),
        };
        let damaged = 5;
        let (start, from) = starts[damaged];
        let (end, to) = starts[damaged + 1];
        let mut bytes = std::fs::read(coded.file.path()).unwrap();
        let at = (from + (to - from) / 2) as usize;
        bytes[at] ^= 0x5a;
        let file = written(&bytes);
        let source = CompressedFileSource::with_index(file.path(), index).unwrap();

        let before = starts[damaged - 1].0;
        let got = source.read_range(before, (start - before) as usize).await.unwrap();
        assert!(got[..] == payload[before as usize..start as usize], "{codec}");
        let refused = source.read_range(start + (end - start) / 2, 10).await;
        assert!(refused.is_err(), "{codec}: a changed byte served");
        let refused = source.read_range(start, 1).await;
        assert!(refused.is_err(), "{codec}: its first byte served");
    }
}

/// **The local piecewise arm leaves a pallet at the parcel it is in**, as the
/// fetched arm does: in a file of one pallet whose sixth parcel is changed,
/// reads inside the fifth and up to its end leave cleanly, the sixth never
/// decoded to be checked, a read inside the sixth is refused by the read or
/// by the run's end, and a read across it is refused
/// (`docs/design/decisions.md`, "D323").
#[tokio::test]
async fn a_local_piecewise_read_checks_the_parcels_it_reads() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        let codec = coded.codec;
        let index = coded.index(Some(CheckpointBudget::NONE)).await;
        let in_pieces = |file: &tempfile::NamedTempFile| {
            let source = CompressedFileSource::with_index(file.path(), index.clone()).unwrap();
            read_under(&source, Parallelism::Serial { memory_bytes: Some(1) });
            assert!(source.charge.parcel_path().is_none(), "{codec}: the piecewise arm");
            source
        };
        let probe = in_pieces(&coded.file);
        assert_eq!(probe.codec.pallet_count(), 1, "{codec}: one pallet");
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

        let source = in_pieces(&file);
        let inside = parcels.plaintext(damaged - 1).unwrap().start + 17;
        let got = source.read_range(inside, 100).await.unwrap();
        assert!(got[..] == payload[inside as usize..inside as usize + 100], "{codec}");
        source.complete_reads().await.unwrap();
        let got = source.read_range(inside, (start - inside) as usize).await.unwrap();
        assert!(got[..] == payload[inside as usize..start as usize], "{codec}: to its end");
        source.complete_reads().await.unwrap();

        let middle = start + (end - start) / 2;
        let read = source.read_range(middle, 10).await;
        let left = source.complete_reads().await;
        assert!(read.is_err() || left.is_err(), "{codec}: a changed parcel left unchecked");

        let source = in_pieces(&file);
        let across = source.read_range(start - 10, (end - start) as usize + 20).await;
        assert!(across.is_err(), "{codec}: a changed parcel read across");
    }
}

/// **A file's charge is the same at any share**: a reader is charged its
/// largest parcel, which a share leaving checkpoints out does not widen, and
/// a decode its input capped by the file, so what readers of a file hold, and
/// where the parcel path is declined, is one answer whatever its pallets.
#[tokio::test]
async fn a_files_charge_is_the_same_at_any_share() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        let shares = coded.shares().await;
        let charges: Vec<_> = shares
            .into_iter()
            .map(|(share, index)| {
                let largest = (index.largest_pallet(), index.largest_parcel());
                let source = coded.source(index);
                let chunk = crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES;
                let whole = 0..payload.len() as u64;
                let charge = (
                    source.default_worker_memory(chunk),
                    source.parcel_decode_bytes(chunk),
                    source.partitions(whole, chunk, crate::DEFAULT_MEMORY_BUDGET).partition_bytes(),
                );
                (share, largest, charge)
            })
            .collect();
        let codec = coded.codec;
        assert!(charges[2].1.0 > charges[0].1.0, "{codec}: the pallet widens");
        for (share, (_, parcel), charge) in &charges {
            assert_eq!(*parcel, charges[0].1.1, "{codec} at {share}: the largest parcel");
            assert_eq!(*charge, charges[0].2, "{codec} at {share}");
        }
    }
}

/// **A zstd dump of large windows is charged parcels of the shipped
/// spacing**: its checkpoints twelve windows apart, its parcels at the
/// spacing between them, the slot a reader decodes into is a parcel, and the
/// file reads back.
#[tokio::test]
async fn a_zstd_file_of_wide_checkpoints_is_charged_its_parcels() {
    let payload = zstd_test_payload();
    let frame = zstd_frame(&payload);
    let spacing = pgdt_zstd_seek::spacing(SPACING, SPACING.get() / 2);
    assert!(spacing.checkpoint > spacing.parcel);
    let index = super::super::super::zstd::held::indexed_spaced(&frame, spacing);
    let file = written(&frame);
    let source =
        CompressedFileSource::with_index(file.path(), CompressionIndex::Zstd(index)).unwrap();
    let (largest_parcel, largest_pallet) =
        (source.codec.parcels().slot().unwrap() as u64, source.codec.index().largest_pallet());
    assert!(largest_pallet > 4 * largest_parcel, "{largest_pallet} against {largest_parcel}");
    let slot = source.charge.cost.parcel.unwrap() as u64;
    assert_eq!(slot, largest_parcel);
    let (decode, decoder) = (source.charge.cost.decode_bytes, source.codec.lending_footprint());
    let chunk = crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES;
    let pallet = usize::try_from(largest_pallet).ok();
    let by_pallet =
        StreamCharge::over(bare_holdings().decoding(), StreamCost::of(pallet, decode, decoder))
            .parcel_decode_bytes(chunk);
    let saved = by_pallet.unwrap() - source.parcel_decode_bytes(chunk).unwrap();
    assert_eq!(saved, POOL_DEPTH as u64 * (largest_pallet - largest_parcel), "slots of a parcel");
    let got = source.read_at_most(0, payload.len() + 1).await.unwrap();
    assert!(got[..] == payload[..]);
}

/// **Every compressed source of a dump draws from its owner's one budget**
/// (`docs/design/decisions.md`, "D332"): a source over each codec's file, of
/// another plaintext each, all built over one owner, hold its one chunk pool,
/// parcel cache and set of standing decoders; read in turns, so each asks for
/// the parcel numbers the others retain and stand at, each answers its own
/// bytes; one reader keeps one decoder standing whichever stream it is in; and
/// two sources over one stream's index decode a parcel once.
#[tokio::test]
async fn every_compressed_source_of_a_dump_draws_from_one_budget() {
    let owner = bare_holdings();
    let payloads: Vec<Vec<u8>> =
        (0..3u8).map(|n| lz4_test_payload().iter().map(|byte| byte ^ n).collect()).collect();
    let mut sources = Vec::new();
    for (n, payload) in payloads.iter().enumerate() {
        let coded = Coded::all(payload).swap_remove(n);
        let index = coded.index(Some(CheckpointBudget::NONE)).await;
        let file = Arc::new(DumpFile::open(coded.file.path()).unwrap());
        let over = CompressedFileSource::with_index_in(file, coded.stored(), index, None, &owner);
        sources.push(over.unwrap());
    }
    let budget = owner.decoding();
    for source in &sources {
        assert!(Arc::ptr_eq(&source.charge.budget, &budget), "one budget");
        assert!(source.charge.parcel_path().is_some());
    }

    let run = ReadingRun::new(Parallelism::workers(1, 64 << 20));
    owner.hear(run, true);
    let count = sources.iter().map(|source| source.codec.parcels().count()).min().unwrap();
    assert!(count > 2 * POOL_DEPTH, "{count} parcels each");
    for parcel in 0..count {
        for (source, payload) in sources.iter().zip(&payloads) {
            let at = source.codec.parcels().plaintext(parcel).unwrap().start as usize + 17;
            let got = source.read_range(at as u64, 1_000).await.unwrap();
            assert!(got[..] == payload[at..at + 1_000], "{}: {parcel}", source.codec.name());
            assert!(budget.standing.len() <= 1, "one reader, one decoder");
            let retained = budget.parcels.retention.lock().unwrap().parcels.len();
            assert!(retained <= POOL_DEPTH, "{retained} parcels retained between them");
        }
    }

    // A second source over the first's stream and its index.
    let first = &sources[0];
    let twin = CompressedFileSource::decoding_by(
        Arc::clone(&first.stream),
        Arc::clone(&first.codec),
        &owner,
    );
    first.read_range(17, 100).await.unwrap();
    let begun = budget.standing.begun();
    assert_eq!(&twin.read_range(17, 100).await.unwrap()[..], &payloads[0][17..117]);
    assert_eq!(budget.standing.begun(), begun, "the parcel the other retained");
    owner.hear(run, false);
    assert_eq!(budget.standing.len(), 0, "none past the run");
}

/// **A read holding the parcel it is in is answered out of that parcel however
/// many others go by**, decoding it once, and lets it go before it takes the
/// next up: with no view of it kept, a read that holds none has it decoded again
/// once others have been read past what is retained
/// (`docs/design/decisions.md`, "D343"); and holds none once the budget affords
/// none.
#[tokio::test]
async fn a_held_parcel_is_not_decoded_again_and_is_let_go_before_the_next() {
    let payload = lz4_test_payload();
    for coded in Coded::all(&payload) {
        let what = coded.codec;
        let source = coded.source(coded.index(Some(CheckpointBudget::NONE)).await);
        let parcels = source.codec.parcels();
        let key = |parcel| ParcelKey { index: Arc::clone(&source.codec), parcel };
        let start = |parcel| parcels.plaintext(parcel).unwrap().start;
        let last = parcels.count() - 1;
        assert!(last > 6, "{what}: {last} parcels past the first");
        let go_by = || {
            let other = source.blocking_read().unwrap();
            (0..=last).filter(|parcel| *parcel != 3).for_each(|parcel| {
                other.read_range(start(parcel), 10).unwrap();
            });
        };
        let hold = Arc::new(ParcelHold::default());
        let read = source.blocking_read().unwrap().holding(&hold);
        let held_of = |parcel| {
            let held = hold.take_up(|held: &HeldParcel| held.key.is(&key(parcel)))?;
            Some(Arc::clone(&held.parcel))
        };
        let chunk = |at: u64| {
            let bytes = read.read_range(at, 100).unwrap();
            assert!(bytes == payload[at as usize..at as usize + 100], "{what} at {at}");
        };
        chunk(start(3));
        let held = Arc::downgrade(&held_of(3).expect("the parcel it read"));
        go_by();
        chunk(start(3) + 100);
        let again = held_of(3).expect("the parcel it is in");
        assert!(std::ptr::eq(held.as_ptr(), Arc::as_ptr(&again)), "{what}: decoded again");
        drop(again);
        chunk(start(5));
        assert!(held.upgrade().is_none(), "{what}: held past its last read");
        assert!(held_of(5).is_some(), "{what}");
        hold.let_go();
        assert!(!hold.holds(), "{what}");
        chunk(start(5) + 100);
        assert!(hold.holds(), "{what}: held again from the next read");
        read_under(&source, Parallelism::Serial { memory_bytes: Some(1) });
        assert!(source.charge.parcel_path().is_none(), "{what}");
        chunk(start(5) + 200);
        assert!(!hold.holds(), "{what}: held where the budget affords no parcel");
    }
}
