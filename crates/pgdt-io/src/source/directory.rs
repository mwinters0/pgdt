//! **A directory archive as a source**: `toc.dat` read, and its files
//! ([`DirectoryFiles`]) laid end to end spanned as one file's bytes are, each
//! entry's read through a source of its own ([`EntryFileSource`])
//! (`docs/design/decisions.md`, "D309").

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::SystemTime;

use bytes::Bytes;

use pgdt_core::Result;

use crate::ledger::RunFloor;
use crate::parallelism::{Parallelism, WorkerMemory};

use super::local::LocalFileSource;
use super::{BlockingRead, ByteRangeSource, CompressionIndex, Extent, Recommendation, WaitPolicy};

mod entry;
mod files;

pub use self::entry::EntryFileSource;
pub use self::files::{CONTENTS_FILE, DirectoryFiles, FoundFile};

/// **A directory archive's files, spanned as one file is**: `toc.dat`, then
/// each other in the order its map lays them, which is told
/// ([`DirectoryFiles::lay`]) once the table of contents is read above this
/// crate.
///
/// **Only `toc.dat` is read through it**, at its own offsets, which open the
/// span; a read past it answers that the source ends there. An entry's file is
/// read through a source of its own. What it recommends a reader is a plain
/// file's.
pub struct DirectorySource {
    files: DirectoryFiles,
    contents: LocalFileSource,
}

impl DirectorySource {
    /// The archive in the directory at `path`, refused where it holds no
    /// `toc.dat`, or a compressed one.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let files = DirectoryFiles::in_directory(path);
        let contents = LocalFileSource::open(files.contents()?)?;
        Ok(Self { files, contents })
    }
}

/// `toc.dat`'s answers but for the extent, the files laid out's, and the
/// identity, each file's own.
impl ByteRangeSource for DirectorySource {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        self.contents.read_range(offset, len)
    }

    fn read_at_most(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        self.contents.read_at_most(offset, len)
    }

    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        self.contents.blocking_read()
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async move {
            match self.files.extent() {
                Some(extent) => Ok(Extent::Exact(extent)),
                None => self.contents.extent().await,
            }
        })
    }

    /// `toc.dat`'s, the archive's being each file's
    /// ([`DirectoryFiles::identified`]).
    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        self.contents.modified()
    }

    fn compression_index(&self) -> Option<CompressionIndex> {
        None
    }

    fn directory(&self) -> Option<&DirectoryFiles> {
        Some(&self.files)
    }

    fn hint_read_size(&self, len: usize) {
        self.contents.hint_read_size(len);
    }

    fn default_workers(&self) -> Recommendation {
        self.contents.default_workers()
    }

    fn default_worker_memory(&self) -> Option<WorkerMemory> {
        self.contents.default_worker_memory()
    }

    fn hint_entry_decode(&self, decoder: u64) {
        self.contents.hint_entry_decode(decoder);
    }

    fn hint_parallelism(&self, parallelism: Parallelism) {
        self.contents.hint_parallelism(parallelism);
    }

    fn hint_floor(&self, floor: Option<RunFloor>) {
        self.contents.hint_floor(floor);
    }

    fn hint_wait_policy(&self, policy: WaitPolicy) {
        self.contents.hint_wait_policy(policy);
    }

    fn hint_parked(&self, parked: bool) {
        self.contents.hint_parked(parked);
    }
}

#[cfg(test)]
mod tests;
