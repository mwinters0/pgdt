//! **A compressed entry of an archive**, whether its stream is a file of its
//! own, a directory's, or lies in a custom archive's chunks: passed for the
//! first time as a compressed dump is, then read by the index that pass built,
//! as one is (`docs/design/decisions.md`, "D313", "D333", "D334").

use std::future::Future;
use std::io::{Error as IoError, ErrorKind};
use std::ops::Range;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

use bytes::Bytes;
use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;

use pgdt_core::{ArchiveRefusal, ChunkPlace, EntryName, Error, Result};

use crate::ledger::RunFloor;
use crate::parallelism::{RowWork, WorkerMemory};
use crate::partition::{HeldBack, PartitionRead, Partitioning, Placing, RetainedUnit};

use super::super::compressed::{CompressedFileSource, HeldIn, Named, ends_inside};
use super::super::holdings::{EntryCharge, Holdings, OwnedSource, Readers};
use super::super::local::DumpFile;
use super::super::positioned::Positioned;
use super::super::runs::Seats;
use super::super::{
    BlockingRead, ByteRangeSource, EntryCodec, Extent, ParcelHold, ReadingRun, Recommendation,
};
use super::chunks::ChunkedStream;
use super::walk::FRAMED_READ;

mod cuts;

use self::cuts::Cuts;

impl HeldIn {
    /// What a reader running a first pass over an entry is charged
    /// ([`EntryCodec::pass_charge`]), and what a read of its stream holds
    /// beside: a framed read of the archive, out of a file's own bytes nothing.
    fn charge(
        self,
        codec: EntryCodec,
        stream: Option<&dyn Positioned>,
        longest: u64,
    ) -> EntryCharge {
        let framed = match self {
            Self::Chunks => FRAMED_READ,
            Self::File => 0,
        };
        codec.pass_charge(self, stream, longest).framed(framed)
    }
}

/// How many of the entry's last bytes are kept as a pass meets its end.
const TAIL: usize = 64;

/// **The rows of one compressed entry of an archive, its offsets the
/// entry's**, holding no decode of its own: until a first pass over its stream
/// has met the entry's end they are read by that pass, begun at the first of
/// them, and from then on by the index it filed with the dump, or a
/// cache's, through the compressed source a compressed dump is read by. So a
/// read of one indexed enters at its rows, and either is split among readers.
///
/// **Every read of its stream is a positioned one, whatever it is stored in**,
/// the bytes in a custom archive's chunks found by the places a pass kept
/// (`ChunkedStream`).
///
/// **A pass's index is the dump's only once it is whole**: one left short of
/// the entry's end is dropped with the index it was building, and the next read
/// begins another. It is dropped as the last run reading the entry ends, or as a
/// reader parks whose ledger lends its memory: a replay's, billed a pass of its
/// own, and none that records its rows. **One that failed is kept
/// while a run reads the entry**, refusing each read come to where it stopped
/// with what stopped it.
///
/// **What the archive's readers are is the archive's**: what one is
/// recommended and charged, and what a run tells it, but how far a fold has
/// come, which the entry's own stream hears, its pass hearing the floor too. A
/// test holds it to answering every method of the trait itself.
pub struct CompressedEntry {
    archive: Arc<dyn ByteRangeSource>,
    entry: Arc<Reading>,
}

/// The entry and how far the reading of it has got, shared with the reads
/// handed out and the guards of the readers reading it.
struct Reading {
    stream: Arc<dyn Positioned>,
    /// That stream, where a custom archive's chunks hold it.
    chunks: Option<Arc<ChunkedStream>>,
    /// What a status line names the stream by.
    origin: String,
    name: Arc<EntryName>,
    codec: EntryCodec,
    /// What the dump's readers hold, the table of its indexes with it.
    holdings: Holdings,
    /// The source over its index, once the dump holds one.
    indexed: OnceLock<CompressedFileSource>,
    passing: Mutex<Passing>,
    /// The runs reading it, whose last's end drops a pass short of the
    /// entry's.
    seats: Seats,
}

/// A first pass over the entry, and what one begun next is told.
#[derive(Default)]
struct Passing {
    pass: Option<Arc<dyn ByteRangeSource>>,
    /// The run's floor, where it has a limit.
    floor: Option<RunFloor>,
    /// How far a fold over the entry has come, while there is one.
    folded: Option<u64>,
    /// The cuts leaders asked for before one began, which it is to place.
    asked: Vec<Weak<Cuts>>,
    /// The entry's last bytes and where they begin, a pass over whose last read
    /// held them: what a reader of every row reads next, to where the entry's
    /// checks are (`pgdt_dump`'s `read_out`), without decoding their parcel
    /// again for them.
    tail: Option<(u64, Bytes)>,
}

impl CompressedEntry {
    /// The entry `name` of the directory archive `archive` reads, whose stream
    /// is the whole of its file `found`, compressed by `codec`: opened, read
    /// into what the archive's owner owns, none of it read.
    ///
    /// # Panics
    ///
    /// Where `archive` is no directory's.
    pub fn open(
        archive: &OwnedSource,
        found: &str,
        name: Arc<EntryName>,
        codec: EntryCodec,
    ) -> Result<Self> {
        let files = archive.dump().directory().expect("an entry's file is a directory's");
        let path = files.path().join(found);
        let stream = Arc::new(DumpFile::open(&path)?);
        Ok(Self::over(archive, stream, None, path.display().to_string(), name, codec))
    }

    /// The entry `name` of the custom archive `archive` reads, its data block
    /// starting `start` bytes into it and its chunks compressed by `codec`,
    /// read into what the archive's owner owns, none of it read: that the block
    /// is there, and is that entry's, is checked as a read begins at its start.
    pub fn in_chunks(
        archive: &OwnedSource,
        start: u64,
        name: Arc<EntryName>,
        codec: EntryCodec,
    ) -> Self {
        let chunks = Arc::new(ChunkedStream::new(archive, start, Arc::clone(&name)));
        let (stream, origin) = (Arc::clone(&chunks), name.to_string());
        Self::over(archive, stream, Some(chunks), origin, name, codec)
    }

    fn over(
        archive: &OwnedSource,
        stream: Arc<dyn Positioned>,
        chunks: Option<Arc<ChunkedStream>>,
        origin: String,
        name: Arc<EntryName>,
        codec: EntryCodec,
    ) -> Self {
        let entry = Reading {
            stream,
            chunks,
            origin,
            name,
            codec,
            holdings: archive.holdings().clone(),
            indexed: OnceLock::new(),
            passing: Mutex::default(),
            seats: Seats::default(),
        };
        Self { archive: Arc::clone(archive.source()), entry: Arc::new(entry) }
    }

    /// **The byte of a custom archive's file just past its data block**, where
    /// the next entry's starts, once a read has met its end: what a reader of
    /// every row of it finds of an archive that states no entry's place
    /// (`docs/design/decisions.md`, "D307"). `None` of a directory's.
    pub fn data_end(&self) -> Option<u64> {
        self.entry.chunks.as_ref()?.data_end()
    }

    /// **Where a read enters its chunks**, a custom archive's, once its index is
    /// the dump's: what its archive's map keeps for the next open
    /// (`docs/design/decisions.md`, "D334"). None, before, or of a directory's.
    pub fn places(&self) -> Option<Arc<[ChunkPlace]>> {
        self.entry.chunks.as_ref()?.places().cloned()
    }

    /// **What a reader of an archive's entries under its codec is charged**,
    /// it the first of them and the longest stored in `longest` bytes: what the
    /// dump is told ([`OpenedDump::set_entry_charge`](crate::OpenedDump::set_entry_charge))
    /// before a run is carved, its first bytes read where they size a decode
    /// (`docs/design/decisions.md`, "D306", "D308").
    pub async fn charge(&self, longest: u64) -> Result<EntryCharge> {
        let entry = Arc::clone(&self.entry);
        let charge = move || entry.held().charge(entry.codec, Some(&*entry.stream), longest);
        tokio::task::spawn_blocking(charge).await.map_err(Error::join)
    }

    /// The least [`Self::charge`] of any entry of a custom archive under
    /// `codec`: what an archive whose first is nowhere yet, or does not open, is
    /// charged, a directory's a framed read past what its readers hold.
    pub fn least_charge(codec: EntryCodec) -> EntryCharge {
        HeldIn::Chunks.charge(codec, None, 0)
    }

    /// What a read of `chunk` bytes of it reads into, its stream's bytes in the
    /// archive among them.
    fn read_into(&self, chunk: usize) -> usize {
        self.entry.holdings.dump().entry_charge().beside(chunk)
    }

    /// The read both faces of the trait make, its pass's tasks run on
    /// `runtime`.
    fn read(&self, runtime: Option<Handle>) -> RowsRead {
        RowsRead { entry: Arc::clone(&self.entry), runtime }
    }
}

impl Reading {
    /// What holds its stream.
    fn held(&self) -> HeldIn {
        if self.chunks.is_some() { HeldIn::Chunks } else { HeldIn::File }
    }

    /// The source over the entry's index, where the dump holds it.
    fn indexed(&self) -> Option<&CompressedFileSource> {
        if let Some(indexed) = self.indexed.get() {
            return Some(indexed);
        }
        let codec = self.holdings.dump().entry_index(&self.name)?;
        // The places the index is read with, filed ahead of it.
        let _ = self.chunks.as_ref().map(|chunks| chunks.places());
        Some(self.indexed.get_or_init(|| {
            CompressedFileSource::decoding_by(Arc::clone(&self.stream), codec, &self.holdings)
        }))
    }

    /// Whether a pass over it is billed the tasks an archive's run ahead of their
    /// frontiers: a gzip file's, however short.
    fn runs_tasks(&self) -> bool {
        self.codec == EntryCodec::Gzip && self.held() == HeldIn::File
    }

    /// The pass over it, begun where none runs, `None` where the dump holds its
    /// index: one handing over between a read's finding none and its asking here
    /// leaves it.
    fn pass(&self) -> Result<Option<Arc<dyn ByteRangeSource>>> {
        let mut passing = self.passing();
        if let Some(pass) = &passing.pass {
            return Ok(Some(Arc::clone(pass)));
        }
        if self.indexed().is_some() {
            return Ok(None);
        }
        let spacing = self.holdings.dump().windows().spacing().get();
        let named = Named::entry(self.origin.clone(), Arc::clone(&self.name), spacing);
        let decoder = self.holdings.dump().entry_charge().decoder();
        let stream = Arc::clone(&self.stream);
        if let Some(chunks) = &self.chunks {
            chunks.pass_begins();
        }
        let pass = self.codec.first_pass(self.held(), named, stream, &self.holdings, decoder)?;
        pass.hint_floor(passing.floor.clone());
        if passing.folded.is_some() {
            pass.hint_folded(passing.folded);
        }
        for cuts in passing.asked.drain(..).filter_map(|cuts| cuts.upgrade()) {
            cuts.placed_by(&*pass);
        }
        Ok(Some(Arc::clone(passing.pass.insert(pass))))
    }

    /// A leader's cuts of `range`, placed by the pass over it, or by the one a read
    /// begins.
    fn cuts(&self, range: Range<u64>, chunk: usize, budget: u64) -> Arc<Cuts> {
        let cuts = Arc::new(Cuts::of(range, chunk, budget));
        let mut passing = self.passing();
        match &passing.pass {
            Some(pass) => cuts.placed_by(&**pass),
            None => {
                passing.asked.retain(|asked| asked.strong_count() > 0);
                passing.asked.push(Arc::downgrade(&cuts));
            }
        }
        cuts
    }

    /// **Whether a pass over it goes ahead of its readers**, holding `bill` with
    /// them ([`Holdings::decodes_ahead`]): one running, or one a
    /// first read begins. One handing over as this is asked is counted no longer.
    fn decodes_ahead(&self, bill: WorkerMemory) -> bool {
        self.holdings.decodes_ahead(bill, self.passes())
    }

    /// What alone keeps one from it ([`Holdings::held_back`]).
    fn held_back(&self, bill: WorkerMemory) -> Option<HeldBack> {
        self.holdings.held_back(bill, self.passes())
    }

    /// How many first passes run over the archive with one over it among them.
    fn passes(&self) -> usize {
        let running = self.passing().pass.is_some();
        (self.holdings.passes() + usize::from(!running)).max(1)
    }

    /// Up to `len` bytes at `offset`, on the calling thread, a pass's tasks
    /// run on `runtime`.
    fn read_at_most(&self, offset: u64, len: usize, runtime: Option<&Handle>) -> Result<Bytes> {
        // Where a pass finds the runtime its tasks run on, and a stream one its
        // archive's reads are awaited on.
        let _entered = runtime.map(Handle::enter);
        let pass = if self.indexed().is_some() { None } else { self.pass()? };
        let Some(pass) = pass else {
            if let Some(held) = self.passing().tail_from(offset, len) {
                return Ok(held);
            }
            let indexed = self.indexed().expect("an entry no pass is begun over is indexed");
            return blocking(indexed).read_at_most(offset, len);
        };
        let read = blocking(&*pass).read_at_most(offset, len);
        match &read {
            Ok(read) => {
                // The pass met the end, and what it knew is the dump's: in this
                // read, or decoding ahead of it.
                if let Some(indexed) = self.indexed() {
                    self.passing().over(offset, read, indexed.plaintext_size());
                }
            }
            // With no run reading it, nobody comes to where it stopped: the next
            // read begins again.
            Err(_) if self.seats.reading() == 0 => self.drop_pass(),
            Err(_) => {}
        }
        read
    }

    /// Drop a pass short of the entry's end.
    fn drop_pass(&self) {
        let pass = self.passing().pass.take();
        drop(pass);
    }

    fn passing(&self) -> MutexGuard<'_, Passing> {
        self.passing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `error` as the entry's where it is its codec's: cut short where the file
    /// its stream is ends inside it, as one `pg_dump` was stopped writing does
    /// (`docs/design/decisions.md`, "D313"), and damaged otherwise, a stream
    /// ending inside chunks that end whole among them.
    fn refused(&self, error: Error) -> Error {
        let cut = self.held() == HeldIn::File && ends_inside(&error);
        match error {
            Error::Codec { .. } if cut => {
                Error::ArchiveRefused(ArchiveRefusal::EntryCut(Arc::clone(&self.name)))
            }
            Error::Codec { codec, cause } => {
                Error::ArchiveRefused(ArchiveRefusal::EntryUndecodable {
                    dump_id: self.name.dump_id,
                    codec,
                    found: cause.to_string(),
                })
            }
            error => error,
        }
    }
}

impl Passing {
    /// A pass has met the end of an entry `size` bytes long, `read` the bytes at
    /// `offset` it answered last: the entry's last, unless it decoded ahead of
    /// its reader, whose next reads are the index's.
    fn over(&mut self, offset: u64, read: &Bytes, size: u64) {
        self.pass = None;
        if offset + (read.len() as u64) < size {
            return;
        }
        let from = read.len().saturating_sub(TAIL);
        self.tail = Some((offset + from as u64, Bytes::copy_from_slice(&read[from..])));
    }

    /// Up to `len` bytes at `offset`, where all from there to the entry's end
    /// is kept.
    fn tail_from(&self, offset: u64, len: usize) -> Option<Bytes> {
        let (at, tail) = self.tail.as_ref()?;
        let from = usize::try_from(offset.checked_sub(*at)?).ok()?;
        (from < tail.len()).then(|| tail.slice(from..tail.len().min(from.saturating_add(len))))
    }
}

/// `source`'s read on the calling thread.
fn blocking(source: &dyn ByteRangeSource) -> Arc<dyn BlockingRead> {
    source.blocking_read().expect("a pulled stream is read on the caller's thread")
}

impl Readers for Reading {
    fn hear(&self, run: ReadingRun, reading: bool) {
        self.seats.hear(run, reading, || {
            if self.seats.reading() == 0 {
                self.drop_pass();
            }
        });
    }

    fn park(&self, pass: bool) {
        if pass {
            self.drop_pass();
        }
    }
}

/// [`CompressedEntry`]'s read on the thread that calls it.
struct RowsRead {
    entry: Arc<Reading>,
    runtime: Option<Handle>,
}

impl BlockingRead for RowsRead {
    fn read_range(&self, offset: u64, len: usize) -> Result<Bytes> {
        let read = self.read_at_most(offset, len)?;
        match read.len() == len {
            true => Ok(read),
            false => Err(Error::Io(IoError::new(
                ErrorKind::UnexpectedEof,
                format!(
                    "an archive's entry ends {} bytes into the {len} read at offset {offset}",
                    read.len()
                ),
            ))),
        }
    }

    fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes> {
        if len == 0 {
            return Ok(Bytes::new());
        }
        let read = self.entry.read_at_most(offset, len, self.runtime.as_ref());
        read.map_err(|error| self.entry.refused(error))
    }

    /// Itself, holding nothing between two reads: a `COPY` piece's reader reads
    /// a parcel at a time and holds each by the view it reads
    /// (`docs/design/decisions.md`, "D325").
    ///
    /// Deficiency register: `deficiency: KD276` — an `INSERT` run's piece reads by
    /// chunks, and over an entry indexed already holds nothing from one to the next,
    /// while its fold tells its place ([`ReaderThread::holds_for`](crate::ReaderThread::holds_for)):
    /// the parcel it is in is one gone by, dropped first and decoded again ("D342",
    /// "D343"). Such a run is one a stopped parse left unmapped past its entry's first
    /// pass; while the pass runs its parcels are kept. By the code and no run.
    /// **(c) unowned**; promoted by a run read again in pieces (`KD268`).
    fn holding(self: Arc<Self>, _: &Arc<ParcelHold>) -> Arc<dyn BlockingRead> {
        self
    }
}

impl super::super::BuiltOver for CompressedEntry {
    fn owner(&self) -> &Holdings {
        &self.entry.holdings
    }
}

impl super::super::Sealed for CompressedEntry {
    /// The pass over it.
    fn readers(&self) -> Option<Arc<dyn Readers>> {
        Some(Arc::clone(&self.entry) as Arc<dyn Readers>)
    }
}

impl ByteRangeSource for CompressedEntry {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(async move {
            let read = self.read(Some(Handle::current()));
            tokio::task::spawn_blocking(move || read.read_range(offset, len))
                .await
                .map_err(Error::join)?
        })
    }

    fn read_at_most(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(async move {
            let read = self.read(Some(Handle::current()));
            tokio::task::spawn_blocking(move || read.read_at_most(offset, len))
                .await
                .map_err(Error::join)?
        })
    }

    /// None, its read keeping no parcel between two ([`BlockingRead::holding`]).
    fn read_holding<'a>(
        &'a self,
        _offset: u64,
        _len: usize,
        _strict: bool,
        _hold: &'a ParcelHold,
    ) -> Option<Pin<Box<dyn Future<Output = Result<Bytes>> + Send + 'a>>> {
        None
    }

    /// None where its bytes are an archive's that gives none.
    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        if self.entry.chunks.is_some() {
            self.archive.blocking_read()?;
        }
        Some(Arc::new(self.read(Handle::try_current().ok())))
    }

    /// The indexed source's, and until there is one its pass's, open until that
    /// meets the end; at nothing where none runs.
    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async move {
            let pass = self.entry.passing().pass.clone();
            match (self.entry.indexed(), pass) {
                (Some(indexed), _) => indexed.extent().await,
                (None, Some(pass)) => pass.extent().await,
                (None, None) => Ok(Extent::Open { at_least: 0 }),
            }
        })
    }

    /// The indexed source's. **Until there is one, where its pass places a
    /// leader's pieces**, a run reading it and the pass going ahead of its readers
    /// (`Cuts`; `docs/design/decisions.md`, "D345"): asking begins no pass, the
    /// first piece's read does, a plan asking as much of an entry it may never read
    /// ("D7"). Elsewhere a single partition, all of it one reader's,
    /// each more passing over it from its start, priced as the archive's reader is,
    /// and saying what alone keeps the pass from going ahead, its rows only passed or
    /// the budget ([`Partitioning::held_back`]).
    fn partitions(&self, range: Range<u64>, chunk: usize, budget: u64) -> Partitioning {
        if let Some(indexed) = self.entry.indexed() {
            return indexed.partitions(range, self.read_into(chunk), budget);
        }
        let dump = self.entry.holdings.dump();
        let bill = dump.entry_filing(chunk, self.entry.runs_tasks());
        let read = self.entry.seats.reading() > 0;
        if read && self.entry.decodes_ahead(bill) {
            return Partitioning::at(Vec::new(), 0)
                .costing(bill)
                .retaining(RetainedUnit::Partition)
                .reading(PartitionRead::Whole { starts: Arc::default() })
                .placed_by(Placing::of(self.entry.cuts(range, chunk, budget)));
        }
        let memory = self.archive.default_worker_memory(chunk, RowWork::Replayed);
        let one = Partitioning::single(0).costing(memory.unwrap_or_default()).by_one_reader();
        one.held_back_by(self.entry.held_back(bill).filter(|_| read))
    }

    fn parcel_decode_bytes(&self, chunk: usize) -> Option<u64> {
        self.entry.indexed()?.parcel_decode_bytes(self.read_into(chunk))
    }

    fn default_workers(&self, work: RowWork) -> Recommendation {
        self.archive.default_workers(work)
    }

    fn default_worker_memory(&self, chunk: usize, work: RowWork) -> Option<WorkerMemory> {
        self.archive.default_worker_memory(chunk, work)
    }

    /// A pass over it hears it too, one begun later among them, a frame of its
    /// stream sizing its decode as it is read.
    fn hint_floor(&self, floor: Option<RunFloor>) {
        let mut passing = self.entry.passing();
        if let Some(pass) = &passing.pass {
            pass.hint_floor(floor.clone());
        }
        passing.floor.clone_from(&floor);
        drop(passing);
        self.archive.hint_floor(floor);
    }

    fn hint_cancellation(&self, cancel: CancellationToken) {
        self.archive.hint_cancellation(cancel);
    }

    /// The indexed source's, and until there is one its pass's, one begun after the
    /// fold among them.
    fn hint_folded(&self, through: Option<u64>) {
        let pass = {
            let mut passing = self.entry.passing();
            passing.folded = through;
            passing.pass.clone()
        };
        match (self.entry.indexed(), pass) {
            (Some(indexed), _) => indexed.hint_folded(through),
            (None, Some(pass)) => pass.hint_folded(through),
            (None, None) => {}
        }
    }

    /// Its own, and its archive's: the check of the pallet a read left its
    /// decode inside, a pass's or the indexed source's.
    fn complete_reads(&self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        Box::pin(async move {
            let pass = self.entry.passing().pass.clone();
            let completed = match (self.entry.indexed(), pass) {
                (Some(indexed), _) => indexed.complete_reads().await,
                (None, Some(pass)) => pass.complete_reads().await,
                (None, None) => Ok(()),
            };
            completed.map_err(|error| self.entry.refused(error))?;
            self.archive.complete_reads().await
        })
    }
}

#[cfg(test)]
mod tests;
