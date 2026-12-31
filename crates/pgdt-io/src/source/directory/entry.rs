//! **One entry's file in a directory archive, read as its entry**: a plain
//! run of bytes, so read and advised as a plain file is, its readers
//! recommended and charged as the archive's (`docs/design/decisions.md`,
//! "D311").

use std::future::Future;
use std::ops::Range;
use std::pin::Pin;
use std::sync::Arc;

use bytes::Bytes;
use tokio_util::sync::CancellationToken;

use pgdt_core::Result;

use crate::ledger::RunFloor;
use crate::parallelism::{RowWork, WorkerMemory};
use crate::partition::Partitioning;

use super::super::holdings::{Holdings, OwnedSource};
use super::super::local::LocalFileSource;
use super::super::{BlockingRead, ByteRangeSource, Extent, ParcelHold, Recommendation};

/// **The file of one entry of a directory archive, its offsets the entry's**:
/// read from its first byte, never through the place the archive's map lays it
/// at.
///
/// **How it is read is the file's**: its reads, its extent and how it would be
/// cut among readers, as many as a plain dump's block where the archive is
/// read by as many. **What the archive's readers are, the archive's**: what
/// one is recommended and charged — a decode, and as many readers as its
/// compressed files allow, where any of its files of rows is compressed
/// (`docs/design/decisions.md`, "D336") — and what a run tells it, but how far
/// a fold has come, which the file hears.
/// A test holds it to answering every method of the trait itself.
pub struct EntryFileSource {
    file: LocalFileSource,
    archive: Arc<dyn ByteRangeSource>,
}

impl EntryFileSource {
    /// The file `name` of the directory archive `archive` reads, opened, read
    /// into what the archive's owner owns.
    ///
    /// # Panics
    ///
    /// Where `archive` is no directory's.
    pub fn open(archive: &OwnedSource, name: &str) -> Result<Self> {
        let files = archive.dump().directory().expect("an entry's file is a directory's");
        let file = LocalFileSource::open_in(files.path().join(name), archive.holdings())?;
        Ok(Self { file, archive: Arc::clone(archive.source()) })
    }
}

impl super::super::BuiltOver for EntryFileSource {
    fn owner(&self) -> &Holdings {
        self.file.holdings()
    }
}

impl super::super::Sealed for EntryFileSource {}

impl ByteRangeSource for EntryFileSource {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        self.file.read_range(offset, len)
    }

    fn read_at_most(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        self.file.read_at_most(offset, len)
    }

    /// None: no archive is fetched, so its reader reads on its own thread.
    fn read_holding<'a>(
        &'a self,
        _offset: u64,
        _len: usize,
        _strict: bool,
        _hold: &'a ParcelHold,
    ) -> Option<Pin<Box<dyn Future<Output = Result<Bytes>> + Send + 'a>>> {
        None
    }

    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        self.file.blocking_read()
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        self.file.extent()
    }

    fn partitions(&self, range: Range<u64>, chunk: usize, budget: u64) -> Partitioning {
        self.file.partitions(range, chunk, budget)
    }

    fn parcel_decode_bytes(&self, _chunk: usize) -> Option<u64> {
        None
    }

    fn default_workers(&self, work: RowWork) -> Recommendation {
        self.archive.default_workers(work)
    }

    fn default_worker_memory(&self, chunk: usize, work: RowWork) -> Option<WorkerMemory> {
        self.archive.default_worker_memory(chunk, work)
    }

    fn hint_floor(&self, floor: Option<RunFloor>) {
        self.archive.hint_floor(floor);
    }

    fn hint_cancellation(&self, cancel: CancellationToken) {
        self.archive.hint_cancellation(cancel);
    }

    fn hint_folded(&self, through: Option<u64>) {
        self.file.hint_folded(through);
    }

    /// Nothing of a plain file's is left to compare.
    fn complete_reads(&self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        self.archive.complete_reads()
    }
}
