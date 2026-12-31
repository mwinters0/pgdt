//! **A directory archive as a source**: `toc.dat` read, decoded whole where it
//! is compressed ([`small_file`]), and its files ([`DirectoryFiles`]) laid end to
//! end spanned as one file's bytes are, each entry's read through a source of
//! its own ([`EntryFileSource`], or `CompressedEntry` where it is compressed) (`docs/design/decisions.md`, "D309", "D313").

use std::future::Future;
use std::io::{Error as IoError, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use bytes::Bytes;

use pgdt_core::{ArchiveRefusal, Error, Result};

use crate::ledger::RunFloor;
use crate::parallelism::{RowWork, WorkerMemory};

use super::compressed::EntryCodec;
use super::holdings::{Holdings, OpenedDump};
use super::local::{DumpFile, LocalFileSource};
use super::{BlockingRead, ByteRangeSource, Extent, ParcelHold, Recommendation};

mod entry;
mod files;
mod listing;
mod small_file;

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
/// recommends a reader is `toc.dat`'s source's.
pub struct DirectorySource {
    files: Arc<DirectoryFiles>,
    /// The file `toc.dat` was found in, which hears the floor's hint, the
    /// others falling to the trait's silence.
    contents: LocalFileSource,
    /// What it holds, where it is compressed.
    decoded: Option<Arc<Plaintext>>,
}

impl DirectorySource {
    /// The archive in the directory at `path`, refused where it holds no
    /// `toc.dat`, or one that does not decode: the root of a dump of its own,
    /// an owner made for it alone. `toc.dat` is read into what that owns, as
    /// each of its entries' files is
    /// ([`EntryFileSource::open`]), but for a compressed one, decoded whole
    /// as it is opened into memory no pool holds.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let mut files = DirectoryFiles::in_directory(path);
        let found = files.contents()?;
        let path = files.path().join(&found.name);
        let contents = DumpFile::open(&path)?;
        let decoded = match found.codec {
            None => None,
            Some(codec) => Some(Arc::new(Plaintext(decode_contents(&path, codec, found.name)?))),
        };
        let length = decoded.as_ref().map_or(found.stored_size, |held| held.0.len() as u64);
        files.hold_contents(length);
        let files = Arc::new(files);
        let dump = OpenedDump::of_directory(Arc::new(contents.clone()), Arc::clone(&files));
        let contents = LocalFileSource::over(contents, &Holdings::of(dump));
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
    match small_file::SmallFile::new(file, codec)?.read_to_end(&mut plain) {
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

    /// It holds the whole of it already.
    fn holding(self: Arc<Self>, _: &Arc<ParcelHold>) -> Arc<dyn BlockingRead> {
        self
    }
}

impl super::BuiltOver for DirectorySource {
    fn owner(&self) -> &Holdings {
        self.contents.holdings()
    }
}

impl super::Sealed for DirectorySource {}

/// `toc.dat`'s answers but for the extent, the files laid out's.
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
        match &self.decoded {
            Some(held) => Some(Arc::clone(held) as _),
            None => self.contents.blocking_read(),
        }
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        let extent = self.files.extent().unwrap_or(self.files.contents_length());
        Box::pin(std::future::ready(Ok(Extent::Exact(extent))))
    }

    fn default_workers(&self, work: RowWork) -> Recommendation {
        self.contents.default_workers(work)
    }

    fn default_worker_memory(&self, chunk: usize, work: RowWork) -> Option<WorkerMemory> {
        self.contents.default_worker_memory(chunk, work)
    }

    fn hint_floor(&self, floor: Option<RunFloor>) {
        self.contents.hint_floor(floor);
    }
}

#[cfg(test)]
mod tests;
