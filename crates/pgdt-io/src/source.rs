//! The byte-range read every source implements, the vocabulary a reader and
//! a source exchange through it — wait policy and the run reading — what identifies a
//! dump, the read size a caller scales from, beside it the positioned read of a
//! stream's stored bytes a decode pulls, and beneath it the sources themselves: the plain file,
//! the compressed file pulled or fetched, the remote object, a directory
//! archive, an archive's entry, the origin a `--source` argument resolves to, the buffer pool
//! a read of a local file goes into, and the owner of an opened dump's and what the dump is.
//!
//! # How they stack
//!
//! **A dump is opened as one root source and each of its entries is a source
//! over that one**, sharing its owner ([`Holdings`]). Two reads run through the
//! stack: the contract every source answers ([`ByteRangeSource`]), its offsets
//! a plaintext's, and beneath a decode the positioned read of the bytes a
//! stream is stored in ([`positioned`]).
//!
//! | what is read | its source | over |
//! |---|---|---|
//! | a plain dump, or an archive's one file | [`LocalFileSource`], `RemoteSource` | the file, the object |
//! | a compressed file | [`CompressedFileSource`], [`FetchedCompressedSource`], a first pass until its index is whole | the file's positioned read, or the object |
//! | a directory archive | [`DirectorySource`], which reads its `toc.dat` | that file |
//! | a custom archive's uncompressed entry | [`EntrySource`], its chunks' framing taken out, entered at places kept among them | the root |
//! | a directory's uncompressed file | [`EntryFileSource`] | the file |
//! | a tar's member | [`MemberSource`] | the root |
//! | a compressed entry | [`CompressedEntry`]: a first pass, then a [`CompressedFileSource`] | a positioned read of its stream: a directory's file, or a custom entry's chunks put back together over the root |
//!
//! So a compressed stream of rows is decoded in one place, [`compressed`],
//! whatever holds it, and what an entry's source adds is where its bytes are.

use std::future::Future;
use std::ops::Range;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use bytes::Bytes;
use tokio_util::sync::CancellationToken;

use pgdt_core::Result;

use crate::cores;
use crate::ledger::RunFloor;
use crate::parallelism::{Parallelism, RowWork, WorkerMemory};
use crate::partition::Partitioning;

pub(crate) mod compressed;
mod directory;
mod entry;
mod hold;
mod holdings;
mod identity;
pub(crate) mod local;
mod origin;
pub(crate) mod pool;
mod positioned;
#[cfg(feature = "http")]
mod remote;
mod runs;
mod tar;
#[cfg(test)]
mod tests;

#[cfg(feature = "serde")]
pub use self::compressed::IndexTail;
#[cfg(test)]
pub(crate) use self::compressed::zlib_indexed_in_memory;
pub use self::compressed::{
    CheckpointBudget, CompressedFileSource, CompressionIndex, EntryCodec, FetchedCompressedSource,
    FewPlaces, GzipIndex, KeptWindow, Lz4Index, PlacedWindow, SeekTable, WindowFile, WindowKeeper,
    WindowPlace, WindowProvider, WindowSpend, WindowStore, ZstdIndex,
};
#[cfg(feature = "test-support")]
pub use self::compressed::{gzip_first_pass_cut, index_withdrawing, zstd_first_pass_spaced};
#[cfg(any(test, feature = "test-support"))]
pub use self::compressed::{gzip_indexed_in_memory, lz4_indexed_in_memory, zstd_indexed_in_memory};
pub use self::directory::{
    CONTENTS_FILE, DirectoryFiles, DirectorySource, EntryFileSource, FoundFile,
};
pub use self::entry::{CompressedEntry, EntrySource, entry_end, large_objects_end};
pub use self::hold::ParcelHold;
#[cfg(test)]
pub(crate) use self::holdings::Readers;
pub(crate) use self::holdings::Sealed;
pub use self::holdings::{
    BuiltOver, EntryCharge, EntryStored, FirstRead, FoldThreads, Holdings, OpenedDump, OwnedSource,
    Ownerless, ParkedReader, RegisteredRun, Scanning, UnseatedReaders,
};
#[cfg(feature = "test-support")]
pub use self::holdings::{ThreadsTaken, Told};
pub use self::identity::{Identity, RemoteIdentity, is_weak_tag};
pub use self::local::LocalFileSource;
pub use self::origin::{KnownCompression, Origin, OriginProbe, Recognized, open};
#[cfg(feature = "http")]
pub use self::remote::{REMOTE_READ_TIMEOUT, RemoteSource};
pub use self::tar::{MemberSource, TAR_BLOCK, TarBlock, member_end, tar_ends_whole};

/// **What a source recommends to a caller stating no count**
/// ([`ByteRangeSource::default_workers`]), in one of two shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recommendation {
    /// This many workers, lowered to what the allowance affords.
    Workers(usize),
    /// **A ceiling**, lowered to what the allowance affords as a count is: the
    /// readers are carved at it, and how many read at a time is the mapping
    /// pass's interior split's. A plain file's it probes up to from one; a stream
    /// still being indexed seats one for each parcel its pass has ready. A reader
    /// planning its cut before it reads, a query's replay, takes its floor,
    /// one ([`ArrangementRequest::planned`](crate::ArrangementRequest::planned);
    /// `docs/design/decisions.md`, "D2", "D201").
    Ceiling(usize),
}

impl Recommendation {
    /// **What a run gathering or checking rows is recommended over streams no read
    /// has indexed**, the longest stored in `stored` bytes, where a run passing its
    /// rows by takes `count` workers: a ceiling at the workers that stream can feed
    /// (`cores::sharing`), never under `count`, and `count` itself where it feeds one
    /// (`docs/design/decisions.md`, "D2").
    pub(crate) fn sharing(stored: u64, count: usize) -> Self {
        match cores::sharing(stored) {
            Some(most) => Self::Ceiling(most.max(count)),
            None => Self::Workers(count),
        }
    }
}

/// Minimal async byte-range read abstraction.
///
/// **What a reader and a planner ask, and nothing else**
/// (`docs/design/decisions.md`, "D330"): its bytes and how many there are, how
/// it would be split and what a reader of it holds, what a run tells a
/// source's own decode or transport, and how far into its bytes a fold has
/// come, a place only the source can put in its file though it is the owner's
/// parcels that are kept by it ("D342"). What identifies the dump, and what it is,
/// are the opened dump's to answer ([`OpenedDump`]), so a source over another
/// forwards neither; what sizes the pools of its readers — a run's readers,
/// their parks, a loop's read size and its wait — is told to its owner
/// ([`Holdings`], "D327"). *Rejected:* every hint leaving, the owner then
/// holding a decode's floor and a transport's token.
///
/// The two required methods mirror `object_store`'s `get_range` and `head`,
/// `extent` answering `head`'s size where the end is known; the rest are
/// defaulted, so an implementation need not know they exist.
///
/// **Dyn-compatible on purpose**: each async method returns a boxed future rather
/// than `impl Future` (RPITIT), so callers can hold `&dyn ByteRangeSource` /
/// `Arc<dyn ByteRangeSource>` instead of being generic over the source. See
/// `docs/design/decisions.md`, "D6".
pub trait ByteRangeSource: Send + Sync {
    /// Exactly `len` bytes at `offset`, or an error — **never a short
    /// answer.** A range running past the end of the source is
    /// `std::io::ErrorKind::UnexpectedEof`, not the prefix that does exist,
    /// on every implementation here: `read_exact_at` on a file, a length
    /// check on a fetched body, and a fill-or-fault decode on the compressed
    /// ones — but a fetched range *starting* at or past the end, which the
    /// server refuses, an `Error::Remote`.
    ///
    /// **A driver that is told what to fetch relies on that.**
    /// `pgdt_xz_seek::Walk` derives each request from the bytes of the one before
    /// it and reads a short supply as the file being shorter than the size it
    /// was constructed with, so a source answering a prefix would make a
    /// truncated file and a truncated *read* the same event (the footer walk
    /// over a fetched `.xz`, `source/compressed/xz.rs`'s `walk_seek_table`).
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>>;
    /// Up to `len` bytes at `offset`, **short only where the source ends
    /// first** — empty at or past its end. The read a loop reading to the
    /// source's end makes where [`ByteRangeSource::extent`] is
    /// [`Extent::Open`], so that loop learns the end from the read that
    /// meets it rather than from a size it cannot be told
    /// (`pgdt_dump`'s `ChunkedScanner`).
    ///
    /// **The default reads within the exact extent**, right for every source
    /// whose extent is always `Exact`; a source that can answer `Open` must
    /// answer this itself, and the default refuses to read one.
    fn read_at_most(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(async move {
            let end = self.extent().await?.require_exact("read_at_most")?;
            let len = (len as u64).min(end.saturating_sub(offset)) as usize;
            if len == 0 { Ok(Bytes::new()) } else { self.read_range(offset, len).await }
        })
    }
    /// **The read [`read_range`](Self::read_range) makes where `strict`, and
    /// [`read_at_most`](Self::read_at_most) elsewhere, holding in `hold` the decoded
    /// parcel it is in from one read to the next**, as [`BlockingRead::holding`]'s
    /// does: a source's that keeps parcels and declines
    /// [`blocking_read`](Self::blocking_read), a fetched compressed one.
    ///
    /// **The default holds nothing and says so**, `None`, so what asks is told of
    /// a source reading through another that forgets this one: its reader reads as
    /// any other, and its fold tells no place to drop parcels by
    /// (`docs/design/decisions.md`, "D343").
    fn read_holding<'a>(
        &'a self,
        _offset: u64,
        _len: usize,
        _strict: bool,
        _hold: &'a ParcelHold,
    ) -> Option<Pin<Box<dyn Future<Output = Result<Bytes>> + Send + 'a>>> {
        None
    }

    /// **This source's read made on the thread that calls it**, or `None`
    /// where it declines one — for a reader whose jobs run on one blocking
    /// thread of its own, which reads a chunk there and scans it there rather
    /// than crossing to the runtime and back (`docs/design/decisions.md`,
    /// "D280").
    ///
    /// **One body with [`ByteRangeSource::read_range`]**: a file's source
    /// answers its async read by running this read on a blocking thread, so
    /// the two answer alike, pooled buffers, wait policy and errors included.
    /// The plain file and the local compressed file are such, the compressed
    /// file decoding on the caller's thread, and an archive's entry where
    /// its file gives one. A tar's member has a body for each, both reading
    /// through its file's; an entry over a file that declines declines.
    ///
    /// **The default declines**, right for a source whose bytes arrive on the
    /// runtime, a fetched one: its reader keeps reading there and handing the
    /// bytes over. A local file's first pass, whatever its codec, gives one
    /// from its first read, its frontier's job run on the calling thread or on the
    /// pass's kept one where it decodes ahead, so a loop reading to
    /// an open end reads by [`BlockingRead::read_at_most`].
    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        None
    }
    /// How many addressable (decompressed, for a compressed source) bytes
    /// this source holds, as far as it knows: [`Extent::Exact`], or
    /// [`Extent::Open`] where its end has not been reached yet. A source
    /// answers `Exact` once a read has reached its end or a complete index
    /// was handed to it, and never `Open` again after that.
    ///
    /// **A type, not a number beside a flag**, so every site needing the end
    /// says what it does where there is none yet: a read loop reads to the
    /// end with [`ByteRangeSource::read_at_most`], anything cutting
    /// partitions requires `Exact`, and a cache records the extent as
    /// it was (`docs/design/decisions.md`, "D6").
    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>>;
    /// How this source would like `range` split across concurrent readers,
    /// each reading `chunk` bytes at a time and the run of them holding
    /// `budget` bytes at most, and what one of those readers costs it
    /// resident.
    ///
    /// **Both are the question's, never what its owner was told**
    /// ([`Holdings::set_read_size`], [`ReadingRun::register`]): a plan asks
    /// under the terms it will read in and leaves the source, which another
    /// run may be reading, as it was. The answer holds for a run
    /// reading under those terms, but that a compressed source's read takes
    /// its parcel path where the largest budget of the runs then reading
    /// affords it (`docs/design/decisions.md`, "D7", "D324").
    ///
    /// **Advisory, and the caller never learns what is underneath**: a local
    /// file answers "anywhere, a few chunks a piece, one a reader" and a compressed one
    /// "at these pallet boundaries, a pallet each" where its budget
    /// decodes pallets, and one partition where it does not.
    ///
    /// **The default declines to advise**: one partition, at no stated cost.
    /// It answers where and at what cost, never whether — the caller decides
    /// on its own whether to make a cut (`docs/design/decisions.md`, "D7").
    fn partitions(&self, _range: Range<u64>, _chunk: usize, _budget: u64) -> Partitioning {
        Partitioning::single(0)
    }

    /// What reading this source's container through its parcel path, `chunk`
    /// bytes at a time, would cost at **one** reader, in bytes — the number a
    /// memory budget has to clear for that path to be taken at all, whether or
    /// not it was.
    ///
    /// One reader's charge *plus the retention list it leaves behind*, which
    /// is the line `StreamCharge::affordable` draws: a pool serving one reader
    /// still holds `POOL_DEPTH` slots. `None` for a source with no such path
    /// to take: one whose file is not compressed, and a compressed one with
    /// no parcel slot, a first pass's before its hand-over included.
    ///
    /// Whether the path was declined is read off
    /// [`ByteRangeSource::partitions`]; this is only the number the message
    /// needs. See `docs/design/decisions.md`, "D15".
    fn parcel_decode_bytes(&self, _chunk: usize) -> Option<u64> {
        None
    }

    /// How many concurrent readers this source recommends to a caller that has
    /// stated no count of its own — a **recommendation**, never a bound: a
    /// count, or a ceiling ([`Recommendation`]).
    ///
    /// **It is asked for `work`, what the run does with the rows it reads**, as
    /// [`ByteRangeSource::default_worker_memory`] is: a stream still being indexed
    /// is shared among readers where they are gathered or checked and nowhere
    /// else, so there alone it recommends a ceiling, and so does an archive with an
    /// entry not indexed yet. Every other source answers all three alike.
    ///
    /// **The default is one worker, which is the serial path**, the same
    /// convention [`ByteRangeSource::partitions`] follows. The library uses
    /// its answer only where a caller states no count
    /// ([`ArrangementRequest::of`](crate::ArrangementRequest::of)) — a caller
    /// that states one gets that count — for the layer above, which has a
    /// person's flags to fill in (`pgdt`'s `Discovered::resolve`).
    ///
    /// **It is a raw count, not a budgeted one**: what the byte budget affords
    /// is `worker_count`'s question, asked of every count alike. The remote
    /// source inherits the default; [`LocalFileSource`](crate::LocalFileSource)
    /// answers a ceiling, and where it holds an archive with a compressed
    /// entry what the widest of those allows, a count as the indexed
    /// compressed sources do, or a first pass's. See `docs/design/decisions.md`, "D1" and "D2".
    fn default_workers(&self, _work: RowWork) -> Recommendation {
        Recommendation::Workers(1)
    }

    /// What the workers of this source hold, each reading `chunk` bytes at a
    /// time, where the caller has stated no budget of its own — a
    /// **recommendation**, never a bound, and the budget sibling of
    /// [`ByteRangeSource::default_workers`].
    ///
    /// **It is per worker rather than a total**: the only count a source knows
    /// is its own, so multiplying is the caller's
    /// ([`Arrangement::resolve`](crate::Arrangement::resolve), where the two meet).
    ///
    /// **The default is `None`: no recommendation at all**, which leaves a
    /// caller on [`DEFAULT_MEMORY_BUDGET`](crate::DEFAULT_MEMORY_BUDGET), capped at the discovered allowance
    /// less [`MEMORY_RESERVE`](crate::internal::MEMORY_RESERVE) where one was found. It is what keeps "no
    /// limit found" from meaning "serial", that constant declining an
    /// ordinary `.xz`'s parcel-path reader (`docs/design/decisions.md`, "D3").
    ///
    /// **The arrangement carves by it** ([`ArrangementRequest::of`](crate::ArrangementRequest::of)),
    /// solving the worker count and the budget against it, and a plan's notes
    /// read it to say whether a larger allowance would raise a budget.
    /// It is a [`WorkerMemory`] rather than a scalar because one source's cost
    /// is not linear in the count (`docs/design/decisions.md`, "D4").
    ///
    /// **It is asked for `work`, what the run does with the rows it reads**,
    /// which decides whether a source still building its index, or an archive of
    /// compressed entries each building one, decodes ahead of the run's readers, and
    /// so what it holds for them (`docs/design/decisions.md`, "D344"), and whether an
    /// indexed compressed one holds the line a mapping pass's piece carries past the
    /// width ("D340"); every other source answers all three alike.
    ///
    /// **A parked reader's share of it is lent on**, a park's `Terms` crediting
    /// it ("D162"): every source of this crate holds it at its owner, or for
    /// its own readers, where the guard parking a reader reaches it
    /// ([`ParkedReader`]). A source of a caller's, which nothing parking
    /// reaches, credits bytes it never frees.
    fn default_worker_memory(&self, _chunk: usize, _work: RowWork) -> Option<WorkerMemory> {
        None
    }
    /// **The floor of the run about to read**, announced once before its
    /// first read, beside its registration ([`ReadingRun::register`]): what the
    /// run's ledger leaves one reader past the decode it was carved with, and
    /// how a refusal past it names the allowance, `None` without limit
    /// ([`Ledger::run_floor`](crate::Ledger::run_floor)).
    ///
    /// **Advisory, and it defaults to doing nothing**, which is right for
    /// every source whose decode is sized before the run is planned
    /// ([`WorkerMemory::decoder`]). A zstd first pass, charged the window its
    /// first frame declares, checks a later frame's wider window against the
    /// floor where it reaches that frame's header, and refuses the read past
    /// it (`docs/design/decisions.md`, "D289"). The latest run's floor
    /// replaces an earlier's.
    fn hint_floor(&self, _floor: Option<RunFloor>) {}
    /// The caller's ask that reading stop, announced beside the other hints
    /// for a source whose own wait needs it.
    ///
    /// **Advisory, and it defaults to doing nothing**, which is right for
    /// every source whose wait is a `pread`: the mapping pass's own poll of
    /// the token bounds a stop by tens of milliseconds and nothing in the
    /// source has to know. A source whose wait is a network request has no
    /// such bound and keeps the token so it can drop the request in flight
    /// (`docs/design/decisions.md`, "D26").
    fn hint_cancellation(&self, _cancel: CancellationToken) {}
    /// **How far a fold over this source has come**: every byte before
    /// `through` is folded, and the pieces out, and then what follows them,
    /// are read on from it, in order. Told as a block's or a run's fold begins and as
    /// each of its pieces is folded, and `None` as it ends.
    ///
    /// **Advisory, and it defaults to doing nothing**, which is right for every
    /// source that keeps nothing it has decoded. A compressed one keeps
    /// fewer parcels than a fold may have out, and by this drops first the ones
    /// it has passed, then those ahead that nobody wants, and last the ones
    /// still wanted (`docs/design/decisions.md`, "D342"). It is told the source and not its
    /// owner, a place being in the source's own bytes: an entry says where that
    /// is in its file.
    fn hint_folded(&self, _through: Option<u64>) {}
    /// Compare the integrity check of every byte this source has already
    /// handed out and not yet compared — called once as a run's reading ends,
    /// before the run reports success (`pgdt_dump::cache::SourceWatch::finish`).
    ///
    /// **It exists because a check can trail its bytes.** A compressed pallet
    /// read in pieces carries one check over each of its parcels, so the bytes a
    /// read returned out of a parcel it stopped inside are compared only when
    /// the parcel is finished; a run whose last read stopped inside one would
    /// otherwise succeed on bytes that fail their own check. Finishing it
    /// decodes the rest of that parcel, or of the pallet behind a first pass's
    /// frontier, and reads no more of the file than that.
    ///
    /// **The default does nothing**, right for a source whose bytes carry no
    /// check of their own or whose every read compares before it returns. An
    /// archive's compressed entry's last check lies past its rows, whose reader
    /// reads on to it (`docs/design/decisions.md`, "D306"). This
    /// is not a mid-run call: finishing a pallet a forward scan sits inside
    /// makes the scan's next read start that pallet again. It gives back no
    /// decoder standing for another reader, which is the end of a run's to do
    /// ([`RegisteredRun`]).
    fn complete_reads(&self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        Box::pin(async { Ok(()) })
    }
}

/// A source's synchronous read ([`ByteRangeSource::blocking_read`]): owned
/// and `'static`, so a job sent to a reader's own thread carries it, as it
/// carries everything else it needs.
pub trait BlockingRead: Send + Sync {
    /// Exactly `len` bytes at `offset`, or an error, as
    /// [`ByteRangeSource::read_range`] answers them — the same body, run on
    /// the calling thread.
    ///
    /// **It blocks**: on the file, on a decode, on a gzip first pass's lock
    /// and the tasks ahead of its frontier, and on a pooled slot where the
    /// read loop granted [`WaitPolicy::MayWait`]. So it is called from a
    /// blocking thread and never from a runtime thread, where a wait for a
    /// slot would stall the very reads that free one.
    fn read_range(&self, offset: u64, len: usize) -> Result<Bytes>;
    /// Up to `len` bytes at `offset`, short only where the source ends first,
    /// as [`ByteRangeSource::read_at_most`] answers them — the same body, run
    /// on the calling thread, and blocking as
    /// [`BlockingRead::read_range`] does.
    fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes>;
    /// **This read, one reader's, holding in `hold` the decoded parcel it is in
    /// from one read to the next**: a read lying in that parcel is answered out of
    /// it, and one that does not lets it go before it asks for another. For a
    /// reader billed that parcel whose reads each copy a little out of it, which
    /// between two views none ([`PartitionRead::Holding`](crate::PartitionRead::Holding)).
    ///
    /// A source keeping nothing decoded answers with itself, and one reading
    /// through another's with that one's holding, but for an archive's compressed
    /// entry (`KD276`). **It has no default**: a source
    /// reading through another and saying nothing here would hold nothing, in
    /// silence (`docs/design/decisions.md`, "D343").
    fn holding(self: Arc<Self>, hold: &Arc<ParcelHold>) -> Arc<dyn BlockingRead>;
}

/// [`BlockingRead::read_at_most`] over a source `end` bytes long: the exact
/// read of what lies before the end, empty at or past it, as
/// [`ByteRangeSource::read_at_most`]'s default answers.
pub(crate) fn read_within(
    read: &dyn BlockingRead,
    end: u64,
    offset: u64,
    len: usize,
) -> Result<Bytes> {
    let len = (len as u64).min(end.saturating_sub(offset)) as usize;
    if len == 0 { Ok(Bytes::new()) } else { read.read_range(offset, len) }
}

/// How many addressable bytes a source holds, as far as it knows
/// ([`ByteRangeSource::extent`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Extent {
    /// Exactly this many bytes.
    Exact(u64),
    /// At least this many, the end not reached yet: a stream whose length
    /// only a decode to its end tells, or an archive's entry whose length only a
    /// walk of its chunks does, before one has.
    Open { at_least: u64 },
}

impl Extent {
    /// The exact length, `None` while the end is not known.
    pub fn exact(self) -> Option<u64> {
        match self {
            Self::Exact(len) => Some(len),
            Self::Open { .. } => None,
        }
    }

    /// Whether a scan that has read through `through` has read everything:
    /// never while the end is not known.
    pub fn reached_by(self, through: u64) -> bool {
        self.exact().is_some_and(|len| through >= len)
    }

    /// The exact length, or an error naming `what` needed it — for a caller
    /// whose source answering `Open` breaks a contract, never one a user
    /// reaches.
    pub fn require_exact(self, what: &str) -> Result<u64> {
        self.exact().ok_or_else(|| {
            pgdt_core::Error::Io(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                format!("`{what}` needs the source's exact extent, and its end is not known yet"),
            ))
        })
    }
}

/// The length as a status line states it: the number, or `at least` it.
impl std::fmt::Display for Extent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Exact(len) => write!(f, "{len}"),
            Self::Open { at_least } => write!(f, "at least {at_least}"),
        }
    }
}

/// Whether a read loop's acquisitions may be made to **wait** for a pooled
/// slot. See `docs/design/decisions.md`, "D5".
///
/// **It is a permission, not a description of the holder**: the pool needs to
/// know whether it may block this loop, and a loop grants that or withholds
/// it.
///
/// **The distinction is a deadlock, not a preference.** A loop that retains
/// into a batch holds every buffer it has taken a view into until that batch
/// flushes, so if it waited the only task that could free the slot would be
/// the one waiting for it. No pair of option values stands in for this: how
/// many slots are outstanding is a property of consumer code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WaitPolicy {
    /// This loop is never to be blocked: a read allocates past the pool's
    /// budget rather than waiting for a slot.
    ///
    /// **The default**, and safe in the direction that matters: a policy that
    /// fails to bind costs memory (`peak-rss`), where a wait that should not
    /// have been permitted is a hang with nothing to measure.
    #[default]
    NeverWait,
    /// This loop may be blocked until a slot frees, which is what turns the
    /// pool's slot count into a bound on what is *outstanding* rather than
    /// only on what is idle.
    ///
    /// **Granting it is a promise about the loop**: that it consumes and drops
    /// each read before taking the next, so it holds **one** buffer at a time.
    /// A loop that grants this and then keeps two reads alive at once against
    /// a one-slot pool blocks forever. The promise binds the loop and nothing
    /// else ([`Holdings::set_policy`]).
    MayWait,
}

/// **One run reading a dump**: one scan of a table by a query, or one mapping
/// pass, and the readers and the byte budget it was carved.
///
/// Made once, where the run is planned, which tells no source of it, and
/// registered by each of its readers with the dump's owner
/// ([`Self::register`]). **A copy is the same run**: the owner counts it once
/// however many readers have it registered, and an archive's compressed entry
/// its decode is sized for likewise, so what a pool or a decode is sized by is
/// the run's readers and bytes and never a multiple of them
/// (`docs/design/decisions.md`, "D324").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadingRun {
    /// What tells it from another run of the same arrangement.
    id: u64,
    parallelism: Parallelism,
}

impl ReadingRun {
    /// A run of its own, of `parallelism`'s readers inside its budget.
    pub fn new(parallelism: Parallelism) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self { id: NEXT.fetch_add(1, Ordering::Relaxed), parallelism }
    }

    /// The readers it was carved, and what its sources may hold for them.
    pub fn parallelism(&self) -> Parallelism {
        self.parallelism
    }
}

/// Bytes requested per read from the source, unless a caller says otherwise.
///
/// Shipped, not probed (`docs/design/decisions.md`, "D10"): the default that
/// is worst-case-best across the device classes measured
/// (`docs/design/measurements.md`, "What the read chunk size is worth").
/// Public and named because it is what `pgdt_dump::ReadOptions::chunk_size_bytes`
/// defaults to and what callers scale from.
///
/// **Raising it costs memory, not pooling.** A scan's and a replay's read
/// loop announces the size it is about to repeat ([`crate::Holdings::set_read_size`]), so
/// a chunk of any size is kept and reused by the local source's buffer pool.
/// What a larger chunk costs is the pool holding four buffers of it, or one a
/// reader on a plain file read by more ([`crate::LocalFileSource`]), or the
/// memory budgets' worth its runs state ([`crate::Parallelism`], defaulting
/// to [`crate::DEFAULT_MEMORY_BUDGET`]), whichever is fewer, and never fewer
/// than one — the slot count
/// falls out of that budget, so the cost levels off
/// (`docs/design/decisions.md`, "D10").
pub const SCAN_CHUNK_DEFAULT_SIZE_BYTES: usize = 1 << 20;
