//! **A directory archive as a source**: `toc.dat` read, decoded whole where it
//! is compressed ([`decoded`]), and its files ([`DirectoryFiles`]) laid end to
//! end spanned as one file's bytes are, each entry's read through a source of
//! its own ([`EntryFileSource`]) (`docs/design/decisions.md`, "D309", "D313").

use std::future::Future;
use std::io::{Error as IoError, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::SystemTime;

use bytes::Bytes;

use pgdt_core::{ArchiveRefusal, Error, Result};

use crate::ledger::RunFloor;
use crate::parallelism::WorkerMemory;

use super::compressed::EntryCodec;
use super::holdings::Holdings;
use super::local::LocalFileSource;
use super::{
    BlockingRead, ByteRangeSource, CompressionIndex, Extent, ReadingRun, Recommendation, WaitPolicy,
};

mod decoded;
mod entry;
mod files;
mod listing;

pub use self::entry::EntryFileSource;
pub use self::files::{CONTENTS_FILE, DirectoryFiles, FoundFile};

/// **A directory archive's files, spanned as one file is**: `toc.dat`, then
/// each other in the order its map lays them, which is told
/// ([`DirectoryFiles::lay`]) once the table of contents is read above this
/// crate.
///
/// **Only `toc.dat` is read through it**, at its own offsets, which open the
/// span; a read past it answers that the source ends there. A compressed one
/// is decoded whole as it is opened, the schema's size bounding it, and read
/// from memory. An entry's file is read through a source of its own. What it
/// recommends a reader is a plain file's.
pub struct DirectorySource {
    files: DirectoryFiles,
    /// The file `toc.dat` was found in, which every hint is the file's to hear.
    contents: LocalFileSource,
    /// What it holds, where it is compressed.
    decoded: Option<Arc<Plaintext>>,
}

impl DirectorySource {
    /// The archive in the directory at `path`, refused where it holds no
    /// `toc.dat`, or one that does not decode: the root of a dump of its own,
    /// an owner made for it alone.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        Self::open_in(path, &Holdings::new())
    }

    /// The archive in the directory at `path`, `toc.dat` read into what
    /// `holdings` owns, as each of its entries' files is
    /// ([`EntryFileSource::open`]).
    pub fn open_in(path: impl Into<PathBuf>, holdings: &Holdings) -> Result<Self> {
        let mut files = DirectoryFiles::in_directory(path);
        let found = files.contents()?;
        let path = files.path().join(&found.name);
        let contents = LocalFileSource::open_in(&path, holdings)?;
        let decoded = match found.codec {
            None => None,
            Some(codec) => Some(Arc::new(Plaintext(decode_contents(&path, codec, found.name)?))),
        };
        let length = decoded.as_ref().map_or(found.stored_size, |held| held.0.len() as u64);
        files.hold_contents(length);
        Ok(Self { files, contents, decoded })
    }
}

/// What [`Error::File`] says was being done to a `toc.dat` that did not decode.
const DECODE_CONTENTS: &str = "decode the table of contents at";

/// The whole of `toc.dat`, at `path` under the name `name`, compressed by
/// `codec`.
fn decode_contents(path: &Path, codec: EntryCodec, name: String) -> Result<Bytes> {
    let file = std::fs::File::open(path).map_err(|e| Error::file(DECODE_CONTENTS, path, e))?;
    let mut plain = Vec::new();
    match decoded::Decoded::new(file, codec)?.read_to_end(&mut plain) {
        Ok(_) => Ok(plain.into()),
        Err(e) => Err(match Error::from(e) {
            Error::Codec { cause, .. } => {
                let found = cause.to_string();
                Error::ArchiveRefused(ArchiveRefusal::ContentsUndecodable { name, found })
            }
            Error::Io(e) => Error::file(DECODE_CONTENTS, path, e),
            other => other,
        }),
    }
}

/// `toc.dat` decoded, read from memory.
struct Plaintext(Bytes);

impl BlockingRead for Plaintext {
    fn read_range(&self, offset: u64, len: usize) -> Result<Bytes> {
        let read = self.read_at_most(offset, len)?;
        match read.len() == len {
            true => Ok(read),
            false => {
                let said = format!("the table of contents ends before {len} bytes at {offset}");
                Err(Error::Io(IoError::new(ErrorKind::UnexpectedEof, said)))
            }
        }
    }

    fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes> {
        let start = usize::try_from(offset).unwrap_or(usize::MAX).min(self.0.len());
        Ok(self.0.slice(start..start.saturating_add(len).min(self.0.len())))
    }
}

/// `toc.dat`'s answers but for the extent, and the stored size it defaults to,
/// the files laid out's, and the identity, each file's own.
impl ByteRangeSource for DirectorySource {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        match &self.decoded {
            Some(held) => Box::pin(std::future::ready(held.read_range(offset, len))),
            None => self.contents.read_range(offset, len),
        }
    }

    fn read_at_most(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        match &self.decoded {
            Some(held) => Box::pin(std::future::ready(held.read_at_most(offset, len))),
            None => self.contents.read_at_most(offset, len),
        }
    }

    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        match &self.decoded {
            Some(held) => Some(Arc::clone(held) as _),
            None => self.contents.blocking_read(),
        }
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        let extent = self.files.extent().unwrap_or(self.files.contents_length());
        Box::pin(std::future::ready(Ok(Extent::Exact(extent))))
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

    fn default_worker_memory(&self, chunk: usize) -> Option<WorkerMemory> {
        self.contents.default_worker_memory(chunk)
    }

    fn hint_entry_decode(&self, decoder: u64) {
        self.contents.hint_entry_decode(decoder);
    }

    fn hint_run(&self, run: ReadingRun, reading: bool) {
        self.contents.hint_run(run, reading);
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
