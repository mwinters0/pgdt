//! A source whose extent is open until a read reaches its end
//! ([`pgdt_io::Extent::Open`]), behind `mapping`: what a single gzip member,
//! an lz4 or a zstd file is before its first pass ends, built over a plain
//! file so every site reading an extent meets one with no decoder beneath it.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::SystemTime;

use bytes::Bytes;
use pgdt_core::Result;
use pgdt_io::{ByteRangeSource, Extent, LocalFileSource, OwnedSource};

/// A plain file that states no end until a read reaches it: `Open` at the
/// furthest byte read so far, `Exact` from the read that meets the end on.
pub struct OpenUntilEnd {
    inner: Arc<dyn ByteRangeSource>,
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
            Arc::new(Self { inner, len, seen, reached })
        })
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
            self.note(offset + len as u64);
            Ok(bytes)
        })
    }

    /// Short only at the end, which it then states, a read asking for no
    /// bytes meeting none.
    fn read_at_most(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(async move {
            let asked = len;
            let len = (len as u64).min(self.len.saturating_sub(offset)) as usize;
            if len == 0 {
                if asked > 0 {
                    self.note(self.len);
                }
                return Ok(Bytes::new());
            }
            let bytes = self.inner.read_range(offset, len).await?;
            self.note(offset + len as u64);
            Ok(bytes)
        })
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async move {
            Ok(if self.reached.load(Ordering::SeqCst) {
                Extent::Exact(self.len)
            } else {
                Extent::Open { at_least: self.seen.load(Ordering::SeqCst) }
            })
        })
    }

    fn stored_size(&self) -> Pin<Box<dyn Future<Output = Result<u64>> + Send + '_>> {
        self.inner.stored_size()
    }

    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        self.inner.modified()
    }
}
