//! **One entry's file in a directory archive, read as its entry**: a plain
//! run of bytes, so read and advised as a plain file is, what the archive is
//! asked of its own (`docs/design/decisions.md`, "D311").

use std::future::Future;
use std::ops::Range;
use std::pin::Pin;
use std::sync::Arc;
use std::time::SystemTime;

use bytes::Bytes;
use tokio_util::sync::CancellationToken;

use pgdt_core::Result;

use crate::ledger::RunFloor;
use crate::parallelism::WorkerMemory;
use crate::partition::Partitioning;

use super::super::holdings::{Holdings, OwnedSource};
use super::super::local::LocalFileSource;
use super::super::{
    BlockingRead, ByteRangeSource, CompressionIndex, Extent, ReadingRun, Recommendation,
    RemoteIdentity, WaitPolicy,
};
use super::DirectoryFiles;

/// **The file of one entry of a directory archive, its offsets the entry's**:
/// read from its first byte, never through the place the archive's map lays it
/// at.
///
/// **How it is read is the file's**: its reads, its extent and how it would be
/// cut among readers, as many as a plain dump's block where the archive is
/// read by as many. **What the archive is, the archive's**: its identity, what
/// a reader of it is recommended and charged — one reader, and a decode, where
/// any of its files of rows is compressed — and what a run's watch asks of it.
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
        let files: &DirectoryFiles = archive.directory().expect("an entry's file is a directory's");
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

    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        self.file.blocking_read()
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        self.file.extent()
    }

    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        self.archive.modified()
    }

    fn stored_size(&self) -> Pin<Box<dyn Future<Output = Result<u64>> + Send + '_>> {
        self.archive.stored_size()
    }

    /// Nothing, nor a run, a park or a wait: its pool is its owner's, which
    /// the read loop and the guard registering a reader tell
    /// (`docs/design/decisions.md`, "D327").
    fn hint_read_size(&self, _len: usize) {}

    fn compression_index(&self) -> Option<CompressionIndex> {
        None
    }

    fn partitions(&self, range: Range<u64>, chunk: usize, budget: u64) -> Partitioning {
        self.file.partitions(range, chunk, budget)
    }

    fn parcel_decode_bytes(&self, _chunk: usize) -> Option<u64> {
        None
    }

    fn default_workers(&self) -> Recommendation {
        self.archive.default_workers()
    }

    fn default_worker_memory(&self, chunk: usize) -> Option<WorkerMemory> {
        self.archive.default_worker_memory(chunk)
    }

    fn hint_entry_decode(&self, decoder: u64) {
        self.archive.hint_entry_decode(decoder);
    }

    fn hint_floor(&self, floor: Option<RunFloor>) {
        self.archive.hint_floor(floor);
    }

    fn hint_run(&self, _run: ReadingRun, _reading: bool) {}

    fn hint_wait_policy(&self, _policy: WaitPolicy) {}

    fn hint_parked(&self, _parked: bool) {}

    fn hint_cancellation(&self, cancel: CancellationToken) {
        self.archive.hint_cancellation(cancel);
    }

    fn remote_identity(&self) -> Option<RemoteIdentity> {
        self.archive.remote_identity()
    }

    fn directory(&self) -> Option<&DirectoryFiles> {
        self.archive.directory()
    }

    fn hint_in_flight_identity(&self, binds: bool) {
        self.archive.hint_in_flight_identity(binds);
    }

    fn in_flight_unchecked(&self) -> Option<String> {
        self.archive.in_flight_unchecked()
    }

    /// Nothing of a plain file's is left to compare.
    fn complete_reads(&self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        self.archive.complete_reads()
    }
}
