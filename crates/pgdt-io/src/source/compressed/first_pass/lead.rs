//! A serial pass's frontier decoding ahead of its one reader, on one thread
//! of the pass's own, its lead one unit and charged as a task
//! (`docs/design/roadmap-P18-zstd.md`, "Which thread a serial pass decodes
//! on"): what the `first-pass-lead` build's zstd and lz4 passes do where the
//! shipped one decodes on the reader's own thread inside its read
//! (`docs/design/decisions.md`, "D280"). Which ships is the first-pass
//! figure's to say.
//!
//! **The thread decodes the frontier into chunks of the reader's read size**
//! and queues them, waiting while the queue holds a unit; a read the queue
//! covers is answered from it, a slice where one chunk holds it, so a reader
//! reading on from where its last read ended copies nothing. Every other
//! read is the shell's as it would be without a lead: one behind the queue
//! reads behind the frontier, and one past the file's end the indexed
//! source, the thread having handed over to it as a read meeting the end
//! does.
//!
//! **What stops the thread**: the frontier meeting the end or failing, the
//! run's cancellation, every holder of the pass dropping it, or the runtime
//! it was started on shutting down — a parked task holding a guard whose drop
//! stops it, as `Kept`'s channel closes (`docs/design/runtime-invariants.md`,
//! "RT28").

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use bytes::{Bytes, BytesMut};

use pgdt_core::{Error, Result};

use super::super::short_read;

/// Whether a serial codec's frontier leads its reader: the
/// `first-pass-lead` build's measured leg, never the shipped build's.
pub(crate) const LEADS: bool = cfg!(feature = "first-pass-lead");

/// The plaintext a serial pass's frontier has decoded ahead of its reader,
/// and what its thread was told.
pub(crate) struct Lead {
    state: Mutex<Queued>,
    /// Told each time the queue or the thread's state moves.
    moved: Condvar,
    /// The most plaintext the queue holds, the chunk being decoded counted:
    /// one unit, the lead's charge.
    bytes: u64,
    /// How long each chunk the thread decodes is.
    chunk: usize,
    /// The parked task whose drop stops the thread where the runtime shuts
    /// down.
    parked: Mutex<Option<tokio::task::AbortHandle>>,
    /// How many reads the queue has answered.
    #[cfg(test)]
    answered: std::sync::atomic::AtomicUsize,
}

/// The queue, and how the thread stands.
struct Queued {
    /// Each chunk decoded and not yet passed by a read, at its plaintext
    /// offset, in file order and contiguous.
    chunks: VecDeque<(u64, Bytes)>,
    /// The bytes `chunks` holds.
    held: u64,
    /// Where the thread's next chunk begins: the queue's end.
    next: u64,
    /// The frontier has met the file's end, and the pass has handed over.
    ended: bool,
    /// The frontier failed past the queue's end, until a read takes it.
    failed: Option<Error>,
    /// The thread has stopped short of the end, or been told to.
    stopped: bool,
}

/// Stops the thread when the parked task holding it is dropped: by the
/// runtime shutting down, or the lead ending it.
struct StopOnDrop(Arc<Lead>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.stop();
    }
}

impl Lead {
    /// A lead from `next`, holding up to `bytes` of plaintext in chunks of
    /// `chunk` bytes, no more than a third of it, so a read of a chunk is
    /// always one the queue can cover ([`read`](Self::read)).
    fn new(next: u64, bytes: u64, chunk: usize) -> Lead {
        let chunk = chunk.clamp(1, usize::try_from(bytes / 3).unwrap_or(usize::MAX).max(1));
        Lead {
            state: Mutex::new(Queued {
                chunks: VecDeque::new(),
                held: 0,
                next,
                ended: false,
                failed: None,
                stopped: false,
            }),
            moved: Condvar::new(),
            bytes,
            chunk,
            parked: Mutex::new(None),
            #[cfg(test)]
            answered: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Start the thread on `runtime`, leading from the frontier at `next` by
    /// up to `bytes`, in chunks of `chunk` bytes, each decoded by `step` —
    /// the frontier's decode from an offset into a chunk, how many bytes and
    /// whether it met the end, or `None` once there is no pass to decode or
    /// its run is cancelled.
    pub(super) fn start(
        next: u64,
        bytes: u64,
        chunk: usize,
        runtime: &tokio::runtime::Handle,
        step: impl FnMut(u64, &mut [u8]) -> Option<Result<(usize, bool)>> + Send + 'static,
    ) -> Arc<Lead> {
        let lead = Arc::new(Lead::new(next, bytes, chunk));
        let guard = StopOnDrop(Arc::clone(&lead));
        let parked = runtime.spawn(async move {
            let _guard = guard;
            std::future::pending::<()>().await;
        });
        *lock(&lead.parked) = Some(parked.abort_handle());
        let thread = Arc::clone(&lead);
        drop(runtime.spawn_blocking(move || thread.run(step)));
        lead
    }

    /// Tell the thread to stop once its chunk is decoded, and end the parked
    /// task.
    pub(super) fn stop(&self) {
        lock(&self.state).stopped = true;
        self.moved.notify_all();
        if let Some(parked) = lock(&self.parked).take() {
            parked.abort();
        }
    }

    /// **Up to `len` bytes at `offset` from the queue**, all of them where
    /// `strict`, waiting for the thread where it has not reached them; `None`
    /// where the queue cannot answer — the read lies behind it, past what
    /// it can hold, past the file's end, or the thread has stopped — and the
    /// shell's read must.
    pub(super) fn read(&self, offset: u64, len: usize, strict: bool) -> Option<Result<Bytes>> {
        let want = len as u64;
        // The queue waits with more than `bytes` less a chunk, its front
        // chunk holding up to a chunk before the read: a longer read than
        // what is left would wait for a thread waiting for it.
        if want + 2 * self.chunk as u64 > self.bytes {
            return None;
        }
        let mut queued = lock(&self.state);
        loop {
            self.pass_before(&mut queued, offset);
            let front = queued.chunks.front().map_or(queued.next, |(at, _)| *at);
            if offset < front {
                return None;
            }
            let covered = queued.next >= offset + want;
            if covered || queued.ended || queued.failed.is_some() || queued.stopped {
                return self.answer(&mut queued, offset, want, strict, covered);
            }
            queued = self.moved.wait(queued).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// The read of `want` bytes at `offset` the queue holds, `covered` whole
    /// or up to where the thread ended, failed or stopped.
    fn answer(
        &self,
        queued: &mut Queued,
        offset: u64,
        want: u64,
        strict: bool,
        covered: bool,
    ) -> Option<Result<Bytes>> {
        if !covered {
            if let Some(failed) = queued.failed.take() {
                return Some(Err(failed));
            }
            if queued.stopped && !queued.ended || offset >= queued.next {
                return None;
            }
            if strict {
                return Some(Err(short_read()));
            }
        }
        #[cfg(test)]
        self.answered.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let end = queued.next.min(offset + want);
        let mut parts = queued.chunks.iter().skip_while(|(at, b)| at + b.len() as u64 <= offset);
        let (at, first) = parts.next().expect("the queue covers the read's start");
        let start = usize::try_from(offset - at).expect("inside a chunk");
        if at + first.len() as u64 >= end {
            return Some(Ok(first.slice(start..start + (end - offset) as usize)));
        }
        let mut out = BytesMut::with_capacity((end - offset) as usize);
        out.extend_from_slice(&first[start..]);
        for (at, chunk) in parts {
            if *at >= end {
                break;
            }
            let take = usize::try_from(end - at).unwrap_or(usize::MAX).min(chunk.len());
            out.extend_from_slice(&chunk[..take]);
        }
        Some(Ok(out.freeze()))
    }

    /// Drop every chunk wholly before `offset`, the reader having passed it,
    /// letting the thread decode on.
    fn pass_before(&self, queued: &mut Queued, offset: u64) {
        let mut passed = false;
        while let Some((at, chunk)) = queued.chunks.front() {
            if at + chunk.len() as u64 > offset {
                break;
            }
            queued.held -= chunk.len() as u64;
            queued.chunks.pop_front();
            passed = true;
        }
        if passed {
            self.moved.notify_all();
        }
    }

    /// The thread: decode the frontier a chunk at a time into the queue,
    /// waiting while it holds a unit, until the frontier meets the end or
    /// fails, or the thread is told to stop.
    fn run(&self, mut step: impl FnMut(u64, &mut [u8]) -> Option<Result<(usize, bool)>>) {
        while let Some(at) = self.room() {
            let mut chunk = vec![0u8; self.chunk];
            let Some(decoded) = step(at, &mut chunk) else { break };
            let mut queued = lock(&self.state);
            let last = match decoded {
                Ok((filled, ended)) => {
                    chunk.truncate(filled);
                    queued.held += filled as u64;
                    queued.next += filled as u64;
                    if filled > 0 {
                        queued.chunks.push_back((at, Bytes::from(chunk)));
                    }
                    queued.ended = ended;
                    ended
                }
                Err(failed) => {
                    queued.failed = Some(failed);
                    true
                }
            };
            drop(queued);
            self.moved.notify_all();
            if last {
                break;
            }
        }
        self.stop();
    }

    /// Where the thread's next chunk begins, once the queue has room for it
    /// within the lead's charge; `None` once it is told to stop.
    fn room(&self) -> Option<u64> {
        let mut queued = lock(&self.state);
        loop {
            if queued.stopped {
                return None;
            }
            if queued.held + self.chunk as u64 <= self.bytes {
                return Some(queued.next);
            }
            queued = self.moved.wait(queued).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// How the thread stands: whether it has stopped, and whether short of
    /// the end.
    #[cfg(test)]
    pub(crate) fn stopped(&self) -> (bool, bool) {
        let queued = lock(&self.state);
        (queued.stopped, queued.stopped && !queued.ended)
    }

    /// The most plaintext the queue holds, the chunk being decoded counted:
    /// its charge.
    #[cfg(test)]
    pub(crate) fn bound(&self) -> u64 {
        self.bytes
    }

    /// How many reads the queue has answered.
    #[cfg(test)]
    pub(crate) fn answered(&self) -> usize {
        self.answered.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// What the queue holds now.
    #[cfg(test)]
    pub(crate) fn held(&self) -> u64 {
        lock(&self.state).held
    }
}

/// Say a pass whose frontier leads its reader has started, `resumed` at a
/// checkpoint and plaintext offset where it resumes
/// (`docs/design/decisions.md`, "D64").
pub(super) fn say_started(resumed: Option<(usize, u64)>, source: &str, codec: &str) {
    match resumed {
        None => tracing::info!(
            %source,
            %codec,
            "first pass started, decoding ahead of its scan on one thread while it builds the \
             index, its scan one reader",
        ),
        Some((checkpoint, plaintext)) => tracing::info!(
            %source,
            %codec,
            checkpoint,
            plaintext,
            "first pass started, resuming from a saved checkpoint and decoding ahead of its scan \
             on one thread while it builds the index, its scan one reader",
        ),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests;
