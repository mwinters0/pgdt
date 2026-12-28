//! A source whose extent is open until a read reaches its end
//! ([`pgdt_io::Extent::Open`]), behind `mapping`: what a single gzip member,
//! an lz4 or a zstd file is before its first pass ends, built over a plain
//! file so every site reading an extent meets one with no decoder beneath it.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use bytes::Bytes;
use pgdt_core::Result;
use pgdt_io::{BlockingRead, ByteRangeSource, Extent, LocalFileSource, OwnedSource, ParcelHold};

/// A plain file that states no end until a read reaches it: `Open` at the
/// furthest byte read so far, `Exact` from the read that meets the end on.
/// It gives the file's synchronous read, as a local compressed file's first
/// pass does.
pub struct OpenUntilEnd {
    inner: Arc<dyn ByteRangeSource>,
    met: Arc<Met>,
}

/// What a file's reads, on the runtime or a reader's own thread, have met of
/// it.
struct Met {
    len: u64,
    seen: AtomicU64,
    reached: AtomicBool,
}

impl OpenUntilEnd {
    /// The file at `path`, its end not yet read, paired with the file's
    /// owner.
    pub fn over(path: &Path) -> OwnedSource {
        let len = std::fs::metadata(path).unwrap().len();
        OwnedSource::from(LocalFileSource::open(path).unwrap()).wrap(|inner| {
            let (seen, reached) = (AtomicU64::new(0), AtomicBool::new(false));
            Arc::new(Self { inner, met: Arc::new(Met { len, seen, reached }) })
        })
    }
}

impl Met {
    /// How many of the `asked` bytes at `offset` the file holds: short only
    /// at the end, which it then states, a read asking for no bytes meeting
    /// none.
    fn within(&self, offset: u64, asked: usize) -> usize {
        let len = (asked as u64).min(self.len.saturating_sub(offset)) as usize;
        if len == 0 && asked > 0 {
            self.note(self.len);
        }
        len
    }

    fn note(&self, through: u64) {
        self.seen.fetch_max(through, Ordering::SeqCst);
        if through >= self.len {
            self.reached.store(true, Ordering::SeqCst);
        }
    }
}

impl ByteRangeSource for OpenUntilEnd {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(async move {
            let bytes = self.inner.read_range(offset, len).await?;
            self.met.note(offset + len as u64);
            Ok(bytes)
        })
    }

    fn read_at_most(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(async move {
            match self.met.within(offset, len) {
                0 => Ok(Bytes::new()),
                len => self.read_range(offset, len).await,
            }
        })
    }

    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        let inner = self.inner.blocking_read()?;
        Some(Arc::new(MetRead { inner, met: Arc::clone(&self.met) }))
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async move {
            Ok(if self.met.reached.load(Ordering::SeqCst) {
                Extent::Exact(self.met.len)
            } else {
                Extent::Open { at_least: self.met.seen.load(Ordering::SeqCst) }
            })
        })
    }
}

/// An [`OpenUntilEnd`]'s synchronous read: its file's, noted as its reads on
/// the runtime are.
struct MetRead {
    inner: Arc<dyn BlockingRead>,
    met: Arc<Met>,
}

impl BlockingRead for MetRead {
    fn read_range(&self, offset: u64, len: usize) -> Result<Bytes> {
        let bytes = self.inner.read_range(offset, len)?;
        self.met.note(offset + len as u64);
        Ok(bytes)
    }

    fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes> {
        match self.met.within(offset, len) {
            0 => Ok(Bytes::new()),
            len => self.read_range(offset, len),
        }
    }

    fn holding(self: Arc<Self>, hold: &Arc<ParcelHold>) -> Arc<dyn BlockingRead> {
        let inner = Arc::clone(&self.inner).holding(hold);
        Arc::new(Self { inner, met: Arc::clone(&self.met) })
    }
}
