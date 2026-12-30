//! What one compressed stream's reader is charged, and what follows from it:
//! which of the two arms a read of it takes, what its readers cost, and how a
//! range of it may be cut, all read off the stream's own parcels under the
//! budget its dump's owner holds (`docs/design/decisions.md`, "D332").

use std::ops::Range;
use std::sync::Arc;

use crate::parallelism::{RowWork, WorkerMemory};
use crate::partition::{AtHand, Decoded, Decodes, PartitionRead, Partitioning, RetainedUnit};
use crate::source::SCAN_CHUNK_DEFAULT_SIZE_BYTES;
use crate::source::pool::POOL_DEPTH;

use super::codec::Codec;
use super::parcels::{DecodeBudget, ParcelCache};

/// **What a reader of one compressed stream holds, priced against the dump's
/// one budget**: the budget its source draws from, and the stream's own terms,
/// its largest parcel and its decode's footprint.
///
/// **Every answer is the stream's own**: its parcel and its decoder, whatever
/// else is open over the owner, so building another source moves neither the
/// arm a read of this one takes nor a plan already made for it
/// (`docs/design/decisions.md`, "D332"). *Rejected:* the widest parcel of any
/// stream open, under which a wide stream sends a narrow one's planned readers
/// down the piecewise arm.
///
/// **One value both sources hold, never a branch on the provider.** Nothing
/// it *answers* differs by transport, which reaches it as the `decode_bytes`
/// its constructor is handed; two copies of one charge policy stay right
/// exactly until one of them is edited (`docs/design/decisions.md`, "D15").
#[derive(Clone)]
pub(super) struct StreamCharge {
    /// The decode budget of the dump, its owner's.
    pub(super) budget: Arc<DecodeBudget>,
    /// What its reader holds.
    pub(super) cost: StreamCost,
}

/// **What a reader of one compressed stream holds**, but for the chunk it
/// reads into: its largest parcel and its decode's footprint, whatever the
/// budget it is priced against.
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::source) struct StreamCost {
    /// The slot a reader decodes into, the stream's largest parcel
    /// ([`Parcels::slot`](super::Parcels::slot)), or `None` where it has none.
    /// Present does not mean *taken*: [`StreamCharge::parcel_path`] decides per
    /// read, a parcel the caller's budget cannot hold being streamed.
    pub(super) parcel: Option<usize>,
    /// What one decode retains beyond the slot it writes into:
    /// the backend's own state, and whatever the *provider* holds while it
    /// decodes.
    ///
    /// **It is the one term the transport moves**, so it is stated by whoever
    /// builds this policy rather than derived here —
    /// `StreamCost::pulled` pays
    /// for a compressed input chunk its source does not lend,
    /// [`FetchedCompressedSource::assembled`](crate::FetchedCompressedSource::assembled)
    /// for the window its source lends out of.
    ///
    /// **Read once, at construction**: it is a property of the file and of the
    /// backend, not of a range.
    pub(super) decode_bytes: u64,
    /// **The part of `decode_bytes` one decode holds whatever the budget**: the
    /// codec's [`lending_footprint`](super::Codec::lending_footprint), which no
    /// floor shrinks (`docs/design/decisions.md`, "D288").
    decoder_bytes: u64,
}

impl StreamCost {
    /// What a reader of a stream whose largest parcel is `parcel` bytes holds,
    /// over the `decode_bytes` its provider states, `decoder_bytes` of them one
    /// decode's alone.
    pub(super) fn of(parcel: Option<usize>, decode_bytes: u64, decoder_bytes: u64) -> Self {
        Self { parcel, decode_bytes, decoder_bytes }
    }

    /// What a reader of the stream `codec` decodes holds, its bytes pulled
    /// from a stream that lends nothing.
    pub(in crate::source) fn pulled(codec: &dyn Codec) -> Self {
        Self::of(codec.parcels().slot(), codec.pulling_footprint(), codec.lending_footprint())
    }

    /// What holds a reader of either stream: each term the larger.
    pub(in crate::source) fn most(self, other: Self) -> Self {
        Self {
            parcel: self.parcel.max(other.parcel),
            decode_bytes: self.decode_bytes.max(other.decode_bytes),
            decoder_bytes: self.decoder_bytes.max(other.decoder_bytes),
        }
    }

    /// [`StreamCharge::worker_memory`]'s answer, the decode no floor shrinks
    /// stated (`docs/design/decisions.md`, "D288"), and the line a mapping pass's
    /// piece past its width carries, where its readers do such `work`: `None`
    /// where the stream has no parcel.
    pub(in crate::source) fn worker_memory(
        self,
        chunk_bytes: u64,
        work: RowWork,
    ) -> Option<WorkerMemory> {
        let parcel = self.parcel?;
        let reader = StreamCharge::reader_bytes(parcel, chunk_bytes, self.decode_bytes);
        let memory = WorkerMemory::per_worker(reader).pooling(parcel as u64, POOL_DEPTH);
        let memory = if work.maps() { memory.carrying(chunk_bytes) } else { memory };
        Some(memory.decoding(self.decoder_bytes))
    }
}

impl StreamCharge {
    /// What a reader holding `cost` is charged against `budget`.
    pub(super) fn over(budget: Arc<DecodeBudget>, cost: StreamCost) -> Self {
        Self { budget, cost }
    }

    /// What **one concurrent reader** of this file holds while it decodes
    /// parcels, in bytes: one parcel slot, the chunk buffer a straddling read
    /// is assembled into, and the decoder's own retention — the one decode a
    /// reader keeps standing between a pallet's parcels
    /// ([`Standing`](super::parcels::Standing)), so no term grows for keeping
    /// it (`docs/design/decisions.md`, "D15").
    ///
    /// **One parcel, because the parcel a reader decodes *becomes* the parcel
    /// it retains**: [`ParcelCache::slot`] drains the retention list to
    /// `slots() - 1` before taking a slot, and
    /// [`Decoding::land`](super::parcels::Decoding::land) pushes that same
    /// buffer's parcel onto the list it just drained. The rest of the list is
    /// `slots() - 1` parcels shared by every reader, and is [`WorkerMemory`]'s
    /// second term.
    ///
    /// It is one number whoever asks it — [`StreamCharge::worker_memory`], and so
    /// [`StreamCharge::affordable`], [`partition_advice`] and
    /// [`StreamCharge::partitions`]. *Rejected:*
    /// two statements of the one cost, which is how a divisor comes to charge
    /// nothing for the decoder.
    pub(super) fn reader_bytes(parcel: usize, chunk_bytes: u64, decode_bytes: u64) -> u64 {
        (parcel as u64).saturating_add(chunk_bytes).saturating_add(decode_bytes)
    }

    /// What **the parcel path costs at `workers` concurrent readers**: the
    /// per-reader charge above, plus the retention list those readers share
    /// ([`WorkerMemory`]).
    ///
    /// **The shared term is `(POOL_DEPTH.max(workers) − 1) × parcel`, and it is
    /// arithmetic from this pool rather than a measured term**: the free list
    /// and the retention list share the pool's slots
    /// ([`BufferPool::reserve`](crate::source::pool::BufferPool::reserve)), and
    /// [`ParcelCache::slot`] drains to `slots - 1` before obtaining the buffer
    /// [`Decoding::land`](super::parcels::Decoding::land) then pushes onto that
    /// same list, so the pool holds `slots - 1 + workers` parcels while each
    /// worker holds one parcel at a time — a reader waiting on another's decode
    /// holding none ([`ParcelCache::claim`]). `pgdt-mapping`'s
    /// `parcels_alive` test holds a split block and a split run to it.
    /// *Rejected:* charging `2 × workers` plus a decaying floor
    /// (`docs/design/decisions.md`, "D4"; `parallel-peak-rss`).
    fn worker_memory(&self, chunk_bytes: u64) -> Option<WorkerMemory> {
        self.cost.worker_memory(chunk_bytes, RowWork::Replayed)
    }

    /// Whether `budget` admits one such reader — the line that decides between
    /// parcel decode and the piecewise arm
    /// (`docs/design/decisions.md`, "D15").
    ///
    /// **It is asked of *one* reader and charges that reader's share of the
    /// retention list with it**: a pool serving a single reader still holds
    /// [`POOL_DEPTH`] slots, so admitting the path on the per-reader charge
    /// alone would allow `(POOL_DEPTH − 1)` parcels the caller never granted.
    /// The chunk and the decoder come off the top, both being paid on the
    /// streaming path too, so what a decline saves is the parcel slots.
    ///
    /// **It does not hold on the query path, and `KD23` is that defect.** A
    /// query partition is cut over a whole `Block` rather than by
    /// [`Partitioning::piece_end`], so a held batch can pin several
    /// parcels where this charges one. The decline it draws on a large-parcel
    /// file is accepted rather than worked around: it is reported
    /// (`pgdt_query`'s `compressed_parcel_path_declined`), and a caller who
    /// wants the path back states a budget.
    ///
    /// *Rejected: a fixed refusal line beside a fixed budget*
    /// (`docs/design/decisions.md`, "D15"). Reading the line off the budget
    /// makes the stated number true: a parcel the caller did not allow room for
    /// is never decoded whole.
    ///
    /// **What it declines is memory, not seekability**: a file written with
    /// `xz -T0`'s ordinary blocks or larger is declined under the default
    /// budget and does have parallelism to lose, which
    /// `--memory` or `Parallelism::Workers` reverses.
    pub(super) fn affordable(&self, chunk_bytes: u64, budget: u64) -> bool {
        self.worker_memory(chunk_bytes).is_some_and(|memory| memory.at(1) <= budget)
    }

    /// The chunk the arm a read takes is decided at
    /// ([`StreamCharge::parcel_path`]): the length a read loop announced
    /// ([`Holdings::set_read_size`](crate::Holdings::set_read_size)), or
    /// [`crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES`] where none has yet. What a
    /// plan prices it at is the chunk its question states
    /// (`docs/design/decisions.md`, "D7").
    ///
    /// **The fallback is the chunk a scan settles at, not
    /// [`POOL_MAX_BYTES`](crate::source::pool::POOL_MAX_BYTES)**, which would
    /// decline the parcel path on files that fit (`docs/design/decisions.md`,
    /// "D4").
    ///
    /// **It is charged once a reader, and the chunk pool's free list beside it
    /// is charged nowhere** (`docs/design/decisions.md`, "D4").
    // Deficiency register: `deficiency: KD24` — that free list is a different
    // population from the per-reader buffer this bills, so a stated budget is
    // short by up to `⌊budget/chunk⌋.clamp(1, POOL_DEPTH)` chunks, as many as were
    // out at once: flat in the count,
    // since the depth is a constant, and linear in whatever chunk the caller
    // announced. It is never *above* the stated budget unless one chunk is.
    // **(c) unowned**; closing it means a term held once whatever the count,
    // which [`WorkerMemory`] has for a first pass, and for a line past one reader.
    fn charged_chunk_bytes(&self) -> u64 {
        match self.budget.pool.announced_bytes() {
            Some(len) => len as u64,
            None => SCAN_CHUNK_DEFAULT_SIZE_BYTES as u64,
        }
    }

    /// What concurrent parcel-path readers of this file, each reading `chunk`
    /// bytes at a time, would cost, whether or not the budget admits one:
    /// [`StreamCharge::worker_memory`] over that chunk and this source's decoder
    /// charge — the per-reader charge and the retention list shared beside
    /// it, as one shape, the decoder's own footprint stated as the decode no
    /// floor shrinks (`docs/design/decisions.md`, "D288") — and, of a mapping
    /// pass, the line a piece out past its width carries ("D340").
    ///
    /// It composes the recommendation's shape
    /// ([`ByteRangeSource::default_worker_memory`](crate::ByteRangeSource::default_worker_memory));
    /// the gate ([`StreamCharge::affordable`]) reads
    /// [`StreamCharge::worker_memory`] itself and the advice
    /// ([`partition_advice`]) builds the same shape from
    /// [`StreamCharge::reader_bytes`], which
    /// `the_recommendation_an_allowance_is_solved_against_is_the_scans_own_charge`
    /// holds alike, a leader adding that line to its advice
    /// ([`Partitioning::mapping_memory`]).
    pub(super) fn parcel_worker_memory(&self, chunk: usize, work: RowWork) -> Option<WorkerMemory> {
        self.cost.worker_memory(chunk as u64, work)
    }

    /// The parcel path, or `None` where a read goes through the
    /// piecewise arm: no parcels at all, or a reader the largest budget of the
    /// runs reading cannot afford ([`StreamCharge::affordable`]) — that of one
    /// run and never their sum, under which two runs each planned for the
    /// piecewise arm would both leave it (`docs/design/decisions.md`, "D324").
    ///
    /// **The piecewise arm is not free of the budget either** — it holds the
    /// decoder, whatever its provider decodes out of, and the caller's chunk,
    /// which is [`StreamCharge::reader_bytes`] less the parcel slot. So what
    /// declining saves is the plaintext, and a budget below even that
    /// remainder is exceeded rather than honoured.
    pub(super) fn parcel_path(&self) -> Option<&Arc<ParcelCache>> {
        let largest = self.budget.seats.largest() as u64;
        self.affordable(self.charged_chunk_bytes(), largest).then_some(&self.budget.parcels)
    }

    /// [`StreamCharge::worker_memory`] evaluated at one reader: one
    /// statement of what the parcel path costs
    /// ([`ByteRangeSource::parcel_decode_bytes`](crate::ByteRangeSource::parcel_decode_bytes)).
    pub(super) fn parcel_decode_bytes(&self, chunk: usize) -> Option<u64> {
        Some(self.worker_memory(chunk as u64)?.at(1))
    }

    /// How a range over `codec`'s file may be cut, read off the arm a read
    /// would actually take in a run reading `chunk` bytes at a time under
    /// `budget` ([`partition_advice`]), moving neither pool.
    ///
    /// The codec is passed in rather than held: the cut points are a property
    /// of the file, which each source already holds, and what this policy
    /// decides is which arm they are priced for.
    pub(super) fn partitions(
        &self,
        codec: &Arc<dyn Codec>,
        range: Range<u64>,
        chunk: usize,
        budget: u64,
    ) -> Partitioning {
        let chunk_bytes = chunk as u64;
        let parcel = self.cost.parcel.filter(|_| self.affordable(chunk_bytes, budget));
        let advice = partition_advice(
            || Starts {
                parcels: codec.parcels().starts_inside(&range).to_vec(),
                pallets: pallet_starts_inside(&**codec, range),
            },
            parcel,
            chunk_bytes,
            self.cost.decode_bytes,
        );
        let Some(parcel) = parcel else { return advice };
        let (codec, parcels) = (Arc::clone(codec), Arc::clone(&self.budget.parcels));
        // A reader's charge but for the chunk it reads into.
        let bytes = Self::reader_bytes(parcel, 0, self.cost.decode_bytes);
        advice.decoding(Decoded::of(Arc::new(InMemory { codec, parcels }), bytes))
    }
}

/// Which of one file's parcels the dump's cache holds ([`Decoded`]).
struct InMemory {
    codec: Arc<dyn Codec>,
    parcels: Arc<ParcelCache>,
}

impl Decodes for InMemory {
    fn at_hand(&self, range: Range<u64>) -> Option<AtHand> {
        self.parcels.at_hand(&self.codec, self.codec.parcels().within(range))
    }
}

/// The plaintext offsets at which a pallet of `codec`'s file starts strictly
/// inside `range`: where a parcel-path partition may be cut.
fn pallet_starts_inside(codec: &dyn Codec, range: Range<u64>) -> Vec<u64> {
    codec
        .pallets_in(range.clone())
        .filter_map(|pallet| codec.plaintext(pallet))
        .map(|pallet| pallet.start)
        .filter(|start| *start > range.start && *start < range.end)
        .collect()
}

/// The plaintext offsets strictly inside a range asked of at which a file's
/// pallets start, where it may be cut, and at which its parcels do, where each
/// read of a piece's own rows ends.
struct Starts {
    pallets: Vec<u64>,
    parcels: Vec<u64>,
}

/// A compressed source's partitioning advice, read off the **read path a run
/// would take** rather than off its index alone.
///
/// Two answers, and which one applies is `parcel`, the slot a reader decodes
/// into:
///
/// **Parcel-path** — the boundaries are the pallet starts `starts` answers,
/// so every cut is a pallet's start, readers cut apart where a
/// decode may begin and a pallet's parcels read by one. A partition costs
/// what one concurrent reader holds — [`StreamCharge::reader_bytes`], the
/// per-reader term of the [`StreamCharge::worker_memory`] whose `at(1)`
/// [`StreamCharge::affordable`] compares a budget against.
///
/// **Piecewise** — one partition, whatever the index says: one live
/// [`PalletRead`](super::PalletRead) goes forward only, so two workers on
/// different partitions would each force the other's pallet to be left and
/// begun again. That is true of both providers: the local one holds one
/// handle behind one mutex ([`LivePallet`](super::LivePallet)), and the fetched
/// one takes its held pallet for a read's duration, so a concurrent read begins
/// a pallet of its own (`docs/design/decisions.md`, "D15").
///
/// Taken as a free function over the pieces of state it reads, the starts
/// asked for only on the arm that cuts, so the piecewise arm is
/// assertable against a file that *does* have pallets.
fn partition_advice(
    starts: impl FnOnce() -> Starts,
    parcel: Option<usize>,
    chunk_bytes: u64,
    decode_bytes: u64,
) -> Partitioning {
    let Some(parcel) = parcel else {
        // **The piecewise arm charges the chunk buffer and the decode**: the
        // decoder and whatever its provider decodes out of — a local file's
        // input chunk, a fetched parcel's window — which is `decode_bytes`
        // on either arm, the parcel path's own term less its slot
        // (`docs/design/decisions.md`, "D15", "D323").
        //
        // Deficiency register: `deficiency: KD35` — one partition is not what
        // the budget affords: a decoder retains far less than a decoded parcel,
        // so several would fit where the parcels they decode do not, and the
        // budget that sends a file down this arm is exactly the one that would
        // benefit. **What pins the count at one is not the budget**: one live
        // pallet goes forward only on both providers — the local one's
        // [`LivePallet`] behind one mutex, the fetched one's held pallet taken
        // by a read — so two readers would force each other's restarts. The
        // fetched arm's statelessness would have let it serve N partitions for
        // want of cut points alone, and was spent to stop it re-decoding a
        // pallet a scan sits inside ([`HeldPallet`]) — this is where that
        // option went. **(c) unowned**; closing it means a handle per reader —
        // the decoder a parcel-path reader keeps standing
        // ([`Standing`](super::parcels::Standing)) is one — and a figure over
        // the count, and the figure is the half this cannot skip.
        return Partitioning::single(chunk_bytes.saturating_add(decode_bytes));
    };
    let Starts { pallets, parcels } = starts();
    // Three statements the piecewise arm above does not make, each
    // because a read inside a decoded parcel is a zero-copy slice of it:
    //
    // - **the retained parcel is the partition, not the chunk**, so a caller
    //   adding its span allowance on top would count the partition's
    //   already-charged bytes twice ([`RetainedUnit`]) — true where a
    //   partition is one parcel, and `KD23` where it is several;
    // - **a worker reads its piece a parcel at a time, each in one call**,
    //   which at the shipped cut width is the whole piece of a pallet of one
    //   ([`PartitionRead::Whole`]);
    // - **the parcel pool's retention list is stated beside the per-reader
    //   charge**, which is what lets `worker_count` solve
    //   for a count rather than divide by one
    //   ([`StreamCharge::worker_memory`]).
    Partitioning::at(pallets, StreamCharge::reader_bytes(parcel, chunk_bytes, decode_bytes))
        .pooling(parcel as u64, POOL_DEPTH)
        .retaining(RetainedUnit::Partition)
        .reading(PartitionRead::Whole { starts: parcels.into() })
}

#[cfg(test)]
mod tests;
