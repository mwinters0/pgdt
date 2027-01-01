//! A reader's own thread and the read its source makes there: what a reader
//! reading a chunk and scanning it on one thread holds for its life
//! (`docs/design/decisions.md`, "D281").

use std::sync::Arc;

use bytes::Bytes;
use pgdt_core::Result;

use super::Kept;
use crate::source::{BlockingRead, OwnedSource, ParcelHold};

/// **A reader's kept thread, and its source's read made there**, asked once
/// as the reader starts ([`ByteRangeSource::blocking_read`](crate::ByteRangeSource::blocking_read)): every job it is
/// handed runs in order on one blocking thread, a read among them where its
/// source gives one, so a chunk is written and scanned by the same thread.
///
/// **A source declining** — a fetched one, its bytes arriving on the
/// runtime — is read there, holding its parcel there too
/// ([`ReaderThread::holding`]), and what a job does with the bytes runs on the
/// kept thread: the crossing is the one a fetched source keeps
/// (`docs/design/decisions.md`, "D280").
///
/// **A reader dropped mid-job returns its draw when that job ends**, its
/// holder being on the kept thread: in the serial loop one chunk's scan later
/// at most where its run was cancelled, a cancel being read there before each
/// chunk's draw in a job, so an interrupted pass banks what it did; a piece of
/// the interior split or of a run scans on to its limit while each draw is met,
/// a cancel read only as the leader cuts more.
///
/// Deficiency register: `deficiency: KD278` — a serial loop dropped with no cancel
/// fired reads and scans on, its draw held, until the job comes to an event the
/// loop awaits on, a draw that would wait or the file's end: to the end of the
/// `COPY` block it was in, where no such draw comes first. A replay's reads no
/// cancel at all. By the code and no run. **(c) unowned**; promoted by an embedder
/// that drops a run's future and goes on, or a front end with a timeout.
pub struct ReaderThread<'a> {
    /// The source it reads, with the owner of what the readers of its dump
    /// hold, whom its reader's parks go to ([`ReaderThread::source`]).
    source: &'a OwnedSource,
    read: Option<Arc<dyn BlockingRead>>,
    /// Where its read keeps the parcel it is in ([`ReaderThread::holding`]).
    hold: Option<Arc<ParcelHold>>,
    kept: Kept,
}

impl<'a> ReaderThread<'a> {
    /// `source`'s reader's thread, `whose` naming it in a panicking job's
    /// error, as "a job on `whose` thread panicked"; none is started until
    /// its first job, on the runtime that job is sent from.
    pub fn new(source: &'a OwnedSource, whose: &'static str) -> Self {
        Self { source, read: source.blocking_read(), hold: None, kept: Kept::new(whose) }
    }

    /// [`ReaderThread::new`], **its read holding the parcel it is in from one read
    /// to the next** ([`BlockingRead::holding`]), until it is told to let go
    /// ([`ReaderThread::let_go`]) or it ends: what a piece reading by chunks
    /// asks for, a `COPY` block's where its source says so
    /// ([`PartitionRead::Holding`](crate::PartitionRead::Holding)) and an
    /// `INSERT` run's. A source declining the read on this thread holds it in the
    /// one made on the runtime, where it has one
    /// ([`ByteRangeSource::read_holding`](crate::ByteRangeSource::read_holding)).
    pub fn holding(source: &'a OwnedSource, whose: &'static str) -> Self {
        let hold = Arc::new(ParcelHold::default());
        let read = source.blocking_read().map(|read| read.holding(&hold));
        Self { source, read, hold: Some(hold), kept: Kept::new(whose) }
    }

    /// **Whether `source` has a read a reader may ask to hold its parcel**
    /// ([`ReaderThread::holding`]), one made on its thread or one made on the runtime:
    /// what a fold of such readers may tell its place by (`docs/design/decisions.md`,
    /// "D343"). A read made on the thread is not asked whether it holds one: a plain
    /// file's has none to hold, and an archive's compressed entry's holds none
    /// (`KD276`).
    pub fn holds_for(source: &OwnedSource) -> bool {
        // Made and never polled: it reads nothing.
        let on_runtime = |hold: &ParcelHold| source.read_holding(0, 0, true, hold).is_some();
        source.blocking_read().is_some() || on_runtime(&ParcelHold::default())
    }

    /// **Drop `chunk`, and the parcel its read holds if it holds one**: what a
    /// reader does wherever it drops the chunk it read, to wait or to park,
    /// holding then nothing it is billed (`docs/design/decisions.md`, "D162",
    /// "D343"). Its next read claims the parcel again.
    pub fn let_go(&self, chunk: &mut Bytes) {
        *chunk = Bytes::new();
        self.let_go_of_parcel();
    }

    /// Drop the parcel its read holds, where it holds one.
    pub fn let_go_of_parcel(&self) {
        if let Some(hold) = &self.hold {
            hold.let_go();
        }
    }

    /// Whether its read holds a parcel now.
    #[cfg(any(test, feature = "test-support"))]
    pub fn holds(&self) -> bool {
        self.hold.as_ref().is_some_and(|hold| hold.holds())
    }

    /// **Read `source` from now on, on the same thread**, whose read there is
    /// asked of it as its reader starts on it, and whether it is another than
    /// the one read until now, to which a read loop then announces itself —
    /// a reader of several blocks going on to one lying in another source.
    pub fn reads(&mut self, source: &'a OwnedSource) -> bool {
        let another = !Arc::ptr_eq(self.source.source(), source.source());
        if another {
            self.let_go_of_parcel();
            let read = source.blocking_read();
            self.read = match &self.hold {
                Some(hold) => read.map(|read| read.holding(hold)),
                None => read,
            };
            self.source = source;
        }
        another
    }

    /// The source it reads, with its dump's owner: what its reader parks
    /// with ([`Holder::park`](crate::Holder::park)).
    pub fn source(&self) -> &'a OwnedSource {
        self.source
    }

    /// `work`'s answer, run on the kept thread after every job before it,
    /// a panic in it an [`pgdt_core::Error::Join`] that leaves the thread
    /// kept.
    pub async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T> {
        self.kept.run(work).await
    }

    /// **`work`'s answer, run as [`run`](Self::run) runs it, handed the
    /// source's read on the kept thread** — `None` where the source declines
    /// it: so a job whose chunk's events run out reads the next chunk before
    /// it answers, the two one synchronous stretch and one job
    /// (`docs/design/decisions.md`, "D281").
    pub async fn run_reading<T: Send + 'static>(
        &self,
        work: impl FnOnce(Option<&dyn BlockingRead>) -> T + Send + 'static,
    ) -> Result<T> {
        let read = self.read.clone();
        self.kept.run(move || work(read.as_deref())).await
    }

    /// **`then` of the `len` bytes at `offset`, both run on the kept thread**
    /// where the source gives a read there, and `then` alone where it
    /// declines, its bytes read on the runtime first: a reader's read and
    /// whatever it does with the chunk before it awaits again, one job.
    pub async fn read_then<T: Send + 'static>(
        &self,
        offset: u64,
        len: usize,
        then: impl FnOnce(Bytes) -> T + Send + 'static,
    ) -> Result<T> {
        self.read_with(offset, len, false, then).await
    }

    /// [`read_then`](Self::read_then) of up to `len` bytes at `offset`, short
    /// only where the source ends first
    /// ([`ByteRangeSource::read_at_most`](crate::ByteRangeSource::read_at_most)): a read to an open end.
    pub async fn read_at_most_then<T: Send + 'static>(
        &self,
        offset: u64,
        len: usize,
        then: impl FnOnce(Bytes) -> T + Send + 'static,
    ) -> Result<T> {
        self.read_with(offset, len, true, then).await
    }

    /// The `len` bytes at `offset`, read on the kept thread where the source
    /// gives a read there and on the runtime where it declines.
    pub async fn read_range(&self, offset: u64, len: usize) -> Result<Bytes> {
        self.read(offset, len, false).await
    }

    /// Up to `len` bytes at `offset`, short only where the source ends
    /// first, read where [`read_range`](Self::read_range) reads.
    pub async fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes> {
        self.read(offset, len, true).await
    }

    /// `then` of the read [`read_then`](Self::read_then) makes, or the open
    /// one where `at_most`.
    async fn read_with<T: Send + 'static>(
        &self,
        offset: u64,
        len: usize,
        at_most: bool,
        then: impl FnOnce(Bytes) -> T + Send + 'static,
    ) -> Result<T> {
        match &self.read {
            Some(read) => {
                let read = Arc::clone(read);
                self.kept.run(move || blocking(&*read, offset, len, at_most).map(then)).await?
            }
            None => {
                let bytes = self.read(offset, len, at_most).await?;
                self.kept.run(move || then(bytes)).await
            }
        }
    }

    /// The read [`read_range`](Self::read_range) makes, or the open one
    /// where `at_most`.
    async fn read(&self, offset: u64, len: usize, at_most: bool) -> Result<Bytes> {
        match &self.read {
            Some(read) => {
                let read = Arc::clone(read);
                self.kept.run(move || blocking(&*read, offset, len, at_most)).await?
            }
            None => {
                let hold = self.hold.as_deref();
                match hold.and_then(|hold| self.source.read_holding(offset, len, !at_most, hold)) {
                    Some(read) => read.await,
                    None if at_most => self.source.read_at_most(offset, len).await,
                    None => self.source.read_range(offset, len).await,
                }
            }
        }
    }
}

/// `read`'s exact read of `len` bytes at `offset`, or its open one where
/// `at_most`, on the calling thread.
fn blocking(read: &dyn BlockingRead, offset: u64, len: usize, at_most: bool) -> Result<Bytes> {
    match at_most {
        true => read.read_at_most(offset, len),
        false => read.read_range(offset, len),
    }
}
