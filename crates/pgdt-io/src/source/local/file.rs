//! A dump on this machine as an open file and its path, which every failure of
//! it names, and what identifies it.

use std::fs::{File, Metadata};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::time::SystemTime;

use pgdt_core::{Error, Result};

use crate::source::identity::Identity;
use crate::source::positioned::Positioned;

/// What [`Error::File`] says was being done to a local dump that failed to
/// open — every opener's, compressed or not.
pub(crate) const OPEN_DUMP: &str = "open the dump at";
/// What [`Error::File`] says was being done to a local dump a read or a
/// `stat` of failed.
pub(crate) const READ_DUMP: &str = "read the dump at";

/// `cause`, met doing `doing` to the dump at `path`.
pub(crate) fn dump_failure(
    doing: &'static str,
    path: &Path,
) -> impl FnOnce(std::io::Error) -> Error {
    let path = path.to_path_buf();
    move |cause| Error::file(doing, path, cause)
}

/// A dump on this machine: the file, read positionally and never seeked, and
/// the path it was opened at, which every failure of it names. A clone is the
/// same open file.
///
/// **A decode's read failing names the path inside its `io::Error`**, an
/// [`Error::File`] as the payload ([`Error::into_io`]), so
/// [`Positioned`] stays `io::Result` and
/// no decode path changes: through `pgdt_xz_seek`'s error, which wraps the read's, the payload's message names the file, and where no
/// codec wrapped it — gzip's, the adapter reading and feeding the bytes —
/// `From<io::Error>` hands back the [`Error::File`] itself.
/// *Rejected:* a path-carrying error type in the trait — `pgdt_xz_seek`'s source
/// trait answers `io::Result`, so its reads would carry ours as a payload all
/// the same.
#[derive(Clone)]
pub(crate) struct DumpFile {
    file: Arc<File>,
    path: Arc<Path>,
}

impl DumpFile {
    /// The dump at `path`, opened for reading.
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).map_err(dump_failure(OPEN_DUMP, path))?;
        Ok(Self { file: Arc::new(file), path: path.into() })
    }

    /// The file at `path` opened for writing alone, so every read of it fails
    /// and a `stat` answers its length: a failing read on any filesystem.
    #[cfg(test)]
    pub(crate) fn unreadable(path: &Path) -> Self {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        Self { file: Arc::new(file), path: path.into() }
    }

    pub(crate) fn file(&self) -> &File {
        &self.file
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// A `stat` of the file.
    pub(crate) fn metadata(&self) -> Result<Metadata> {
        self.file.metadata().map_err(dump_failure(READ_DUMP, &self.path))
    }

    /// `cause`, met reading the file, as the `io::Error` naming it.
    pub(crate) fn failed(&self, cause: std::io::Error) -> std::io::Error {
        Error::file(READ_DUMP, &*self.path, cause).into_io()
    }

    /// A `stat` of the file, on a blocking thread.
    pub(super) async fn stat(&self) -> Result<Metadata> {
        let file = self.clone();
        tokio::task::spawn_blocking(move || file.metadata()).await.map_err(Error::join)?
    }
}

/// Positioned reads on the file, looping past a short `pread` that is not the
/// file's end — what makes the fill-or-end contract true of a file. It holds
/// nothing, so it lends nothing, and its size is a `stat`.
#[cfg(unix)]
impl Positioned for DumpFile {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        use std::os::unix::fs::FileExt;
        let mut done = 0;
        while done < buf.len() {
            match FileExt::read_at(self.file(), &mut buf[done..], offset + done as u64) {
                Ok(0) => break,
                Ok(n) => done += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(self.failed(e)),
            }
        }
        Ok(done)
    }

    fn size(&self) -> std::io::Result<Option<u64>> {
        self.file().metadata().map(|m| Some(m.len())).map_err(|e| self.failed(e))
    }
}

/// Both live, each a `stat` of the file as it was opened, so a file replaced by
/// rename is the one its reads are of.
impl Identity for DumpFile {
    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        Box::pin(async move {
            let modified = self.stat().await?.modified();
            Ok(Some(modified.map_err(dump_failure(READ_DUMP, &self.path))?))
        })
    }

    fn stored_size(&self) -> Pin<Box<dyn Future<Output = Result<u64>> + Send + '_>> {
        Box::pin(async move { Ok(self.stat().await?.len()) })
    }
}
