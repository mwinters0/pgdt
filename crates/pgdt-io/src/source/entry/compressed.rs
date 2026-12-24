//! **A compressed entry of an archive whose stream is a file of its own**, a
//! directory's: passed for the first time as a compressed dump is, then read
//! by the index that pass built, as one is (`docs/design/decisions.md`,
//! "D313", "D333").

use std::future::Future;
use std::io::{Error as IoError, ErrorKind};
use std::ops::Range;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use bytes::Bytes;
use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;

use pgdt_core::{ArchiveRefusal, EntryName, Error, Result};

use crate::ledger::RunFloor;
use crate::parallelism::WorkerMemory;
use crate::partition::Partitioning;

use super::super::compressed::{CompressedFileSource, HeldIn, Named, ends_inside};
use super::super::holdings::{EntryCharge, Holdings, OwnedSource, Readers};
use super::super::local::DumpFile;
use super::super::positioned::Positioned;
use super::super::runs::Seats;
use super::super::{BlockingRead, ByteRangeSource, EntryCodec, Extent, ReadingRun, Recommendation};

/// How many of the entry's last bytes are kept as a pass meets its end.
const TAIL: usize = 64;

/// **The rows of one compressed entry of an archive, its offsets the
/// entry's**, holding no decode of its own: until a read has met the entry's
/// end they are read by a first pass over its stream, begun at the first of
/// them, and from then on by the index that pass filed with the dump, or a
/// cache's, through the compressed source a compressed dump is read by. So a
/// read of one indexed enters at its rows and is split among readers.
///
/// **A pass's index is the dump's only once it is whole**: one left short of
/// the entry's end, its last reader's reading over or parked, is dropped with
/// all it learned, and the next read begins another.
///
/// **What the archive's readers are is the archive's**: what one is
/// recommended and charged, and what a run tells it. A test holds it to
/// answering every method of the trait itself.
pub struct CompressedEntry {
    archive: Arc<dyn ByteRangeSource>,
    entry: Arc<Reading>,
}

/// The entry and how far the reading of it has got, shared with the reads
/// handed out and the guards of the readers reading it.
struct Reading {
    stream: Arc<dyn Positioned>,
    /// What a status line names the stream by.
    origin: String,
    name: Arc<EntryName>,
    codec: EntryCodec,
    /// What the dump's readers hold, the table of its indexes with it.
    holdings: Holdings,
    /// The source over its index, once the dump holds one.
    indexed: OnceLock<CompressedFileSource>,
    passing: Mutex<Passing>,
    /// The readers reading it, whose last's end drops a pass short of the
    /// entry's.
    seats: Seats,
}

/// A first pass over the entry, and what one begun next is told.
#[derive(Default)]
struct Passing {
    pass: Option<Arc<dyn ByteRangeSource>>,
    /// The run's floor, where it has a limit.
    floor: Option<RunFloor>,
    /// The entry's last bytes and where they begin, a pass over: what a reader
    /// of every row reads next, to where the entry's checks are
    /// (`pgdt_dump`'s `read_out`), without decoding their parcel again for
    /// them.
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
        let entry = Reading {
            stream,
            origin: path.display().to_string(),
            name,
            codec,
            holdings: archive.holdings().clone(),
            indexed: OnceLock::new(),
            passing: Mutex::default(),
            seats: Seats::default(),
        };
        Ok(Self { archive: Arc::clone(archive.source()), entry: Arc::new(entry) })
    }

    /// **What a reader of an archive's entries under its codec is charged**,
    /// it the first of them and the longest stored in `longest` bytes: what the
    /// dump is told ([`OpenedDump::set_entry_charge`](crate::OpenedDump::set_entry_charge))
    /// before a run is carved, its first bytes read where they size a decode
    /// (`docs/design/decisions.md`, "D306", "D308").
    pub async fn charge(&self, longest: u64) -> Result<EntryCharge> {
        let entry = Arc::clone(&self.entry);
        let charge = move || entry.codec.pass_charge(HeldIn::File, &*entry.stream, longest);
        tokio::task::spawn_blocking(charge).await.map_err(Error::join)
    }

    /// The read both faces of the trait make, its pass's tasks run on
    /// `runtime`.
    fn read(&self, runtime: Option<Handle>) -> RowsRead {
        RowsRead { entry: Arc::clone(&self.entry), runtime }
    }
}

impl Reading {
    /// The source over the entry's index, where the dump holds it.
    fn indexed(&self) -> Option<&CompressedFileSource> {
        if let Some(indexed) = self.indexed.get() {
            return Some(indexed);
        }
        let codec = self.holdings.dump().entry_index(&self.name)?;
        Some(self.indexed.get_or_init(|| {
            CompressedFileSource::decoding_by(Arc::clone(&self.stream), codec, &self.holdings)
        }))
    }

    /// The pass over it, begun where none runs.
    fn pass(&self) -> Result<Arc<dyn ByteRangeSource>> {
        let mut passing = self.passing();
        if let Some(pass) = &passing.pass {
            return Ok(Arc::clone(pass));
        }
        let spacing = self.holdings.dump().windows().spacing().get();
        let named = Named::entry(self.origin.clone(), Arc::clone(&self.name), spacing);
        let decoder = self.holdings.dump().entry_charge().decoder();
        let stream = Arc::clone(&self.stream);
        let pass = self.codec.first_pass(HeldIn::File, named, stream, &self.holdings, decoder)?;
        pass.hint_floor(passing.floor.clone());
        Ok(Arc::clone(passing.pass.insert(pass)))
    }

    /// Up to `len` bytes at `offset`, on the calling thread, a pass's tasks
    /// run on `runtime`.
    fn read_at_most(&self, offset: u64, len: usize, runtime: Option<&Handle>) -> Result<Bytes> {
        if let Some(indexed) = self.indexed() {
            if let Some(held) = self.passing().tail_from(offset, len) {
                return Ok(held);
            }
            return blocking(indexed).read_at_most(offset, len);
        }
        let pass = self.pass()?;
        // Where a pass finds the runtime its tasks run on.
        let _entered = runtime.map(Handle::enter);
        let read = blocking(&*pass).read_at_most(offset, len);
        match &read {
            // It met the end, and what it knew is the dump's.
            Ok(read) if self.indexed().is_some() => self.passing().over(offset, read),
            Ok(_) => {}
            // One that failed does not go on: the next read begins again.
            Err(_) => self.drop_pass(),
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

    /// `error` as the entry's where it is its codec's: cut short where its
    /// stream ends inside itself, as a file `pg_dump` was stopped writing does
    /// (`docs/design/decisions.md`, "D313"), and damaged otherwise.
    fn refused(&self, error: Error) -> Error {
        let cut = ends_inside(&error);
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
    /// A pass has met the end, `read` the bytes at `offset` it answered last.
    fn over(&mut self, offset: u64, read: &Bytes) {
        self.pass = None;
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
    source.blocking_read().expect("a file is read on the caller's thread")
}

impl Readers for Reading {
    fn hear(&self, run: ReadingRun, reading: bool) {
        self.seats.hear(run, reading, || {
            if self.seats.reading() == 0 {
                self.drop_pass();
            }
        });
    }

    fn park(&self, parked: bool) {
        if parked {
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

    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        Some(Arc::new(self.read(Handle::try_current().ok())))
    }

    /// Open until the dump holds its index, which states it.
    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        match self.entry.indexed() {
            Some(indexed) => indexed.extent(),
            None => Box::pin(std::future::ready(Ok(Extent::Open { at_least: 0 }))),
        }
    }

    /// The indexed source's, and until there is one a single partition, all of
    /// it one reader's, each more passing over it from its start, priced as the
    /// archive's reader is.
    fn partitions(&self, range: Range<u64>, chunk: usize, budget: u64) -> Partitioning {
        if let Some(indexed) = self.entry.indexed() {
            return indexed.partitions(range, chunk, budget);
        }
        let memory = self.archive.default_worker_memory(chunk).unwrap_or_default();
        Partitioning::single(memory.bytes_per_worker()).by_one_reader()
    }

    fn parcel_decode_bytes(&self, chunk: usize) -> Option<u64> {
        self.entry.indexed()?.parcel_decode_bytes(chunk)
    }

    fn default_workers(&self) -> Recommendation {
        self.archive.default_workers()
    }

    fn default_worker_memory(&self, chunk: usize) -> Option<WorkerMemory> {
        self.archive.default_worker_memory(chunk)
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
