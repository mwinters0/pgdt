//! **What a first pass has filed ahead of its readers, and where the decode filing
//! it stands**: the state `ahead.rs` drives, which the pass holds
//! (`docs/design/decisions.md`, "D295").

use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use bytes::Bytes;
use pgdt_core::Error;
use tokio::sync::Notify;

use crate::source::compressed::parcels::OpenParcels;

/// How far past its parcels' spacing a slot goes, the spacing itself where that
/// is less: a parcel ends with the block that crosses its spacing, and one
/// longer still is filed in pieces.
const OVERRUN: u64 = 4 << 20;

/// **The slot a pass decodes a parcel into**, its parcels beginning `spacing`
/// apart: what is billed for each parcel it files.
pub(crate) const fn parcel_slot(spacing: u64) -> u64 {
    spacing.saturating_add(if spacing < OVERRUN { spacing } else { OVERRUN })
}

/// **The last read decoded in step with its reader, kept for a fold begun inside
/// it**: a leader finds a block in the text it holds, and the pass files from
/// where that ends, so the block's first piece would have what lies before
/// decoded again, its whole pallet with it for the check it owes.
///
/// **A buffer of the chunk pool only until a stretch of the stream is cut**
/// ([`InHand::begins`]), before which no read waits on that pool, and a copy
/// outside it from there to where the fold goes past, or the next read decoded
/// in step begins (`docs/design/decisions.md`, "D5").
#[derive(Default)]
pub(super) struct InHand(Mutex<Option<Held>>);

struct Held {
    at: u64,
    bytes: Bytes,
}

impl Held {
    fn holds(&self, at: u64) -> bool {
        (self.at..self.at + self.bytes.len() as u64).contains(&at)
    }
}

impl InHand {
    fn held(&self) -> MutexGuard<'_, Option<Held>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `bytes`, read from `at` on, is the last.
    pub(super) fn keep(&self, at: u64, bytes: Bytes) {
        *self.held() = Some(Held { at, bytes });
    }

    pub(super) fn let_go(&self) {
        self.held().take();
    }

    /// Keep what is held from `from` on past the chunk pool where a stretch
    /// beginning there begins in it, and let it go elsewhere.
    pub(super) fn begins(&self, from: u64) {
        let mut held = self.held();
        *held = held.take().filter(|held| held.holds(from)).map(|held| {
            let left = (from - held.at) as usize;
            Held { at: from, bytes: Bytes::copy_from_slice(&held.bytes[left..]) }
        });
    }

    /// Keep all that is held past the chunk pool.
    pub(super) fn unpooled(&self) {
        let at = self.held().as_ref().map(|held| held.at);
        at.into_iter().for_each(|at| self.begins(at));
    }

    /// Let go where the fold has ended or gone past what is held.
    pub(super) fn folded(&self, through: Option<u64>) {
        let mut held = self.held();
        *held = held.take().filter(|held| through.is_some_and(|through| held.holds(through)));
    }

    /// Whether byte `at` is held.
    pub(super) fn holds(&self, at: u64) -> bool {
        self.held().as_ref().is_some_and(|held| held.holds(at))
    }

    /// Up to `len` bytes from `at` on, where that is held.
    pub(super) fn from(&self, at: u64, len: usize) -> Option<Bytes> {
        let held = self.held();
        let held = held.as_ref().filter(|held| held.holds(at))?;
        let from = (at - held.at) as usize;
        Some(held.bytes.slice(from..held.bytes.len().min(from + len)))
    }
}

/// What a pass has filed and what is filing it.
pub(super) struct Ahead {
    /// The parcels filed, which the cache keeps under this value's address.
    pub(super) parcels: Arc<OpenParcels>,
    /// The slot a parcel is decoded into.
    pub(super) slot: usize,
    /// The last read decoded in step with its reader.
    pub(super) in_hand: InHand,
    driver: Mutex<Driver>,
    /// Told each time a parcel is filed and as the driver rests
    /// ([`Ahead::moves`]): the reads waiting for one on their threads, and a
    /// leader waiting to cut there.
    pub(super) moved: Condvar,
    pub(super) placed: Notify,
}

/// Where the decode on the kept thread stands.
#[derive(Default)]
pub(super) struct Driver {
    pub(super) run: Run,
    /// What stopped it ([`Driver::refusal`]).
    refused: Option<Refused>,
    /// Whether the pass's source is gone.
    pub(super) over: bool,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Run {
    /// No job of it is out.
    #[default]
    Rests,
    /// A job is queued, behind whatever the thread runs first: **no read waits
    /// for it**, one running on that very thread among them.
    Sent,
    /// A job files, or is about to.
    Files,
}

impl Ahead {
    /// Nothing filed, of a stream whose parcels begin `spacing` apart.
    pub(super) fn new(spacing: u64) -> Self {
        Self {
            parcels: Arc::default(),
            slot: usize::try_from(parcel_slot(spacing)).unwrap_or(usize::MAX),
            in_hand: InHand::default(),
            driver: Mutex::default(),
            moved: Condvar::new(),
            placed: Notify::new(),
        }
    }

    /// The pass's source is gone: a driver running files no more.
    pub(super) fn end(&self) {
        self.driver().over = true;
    }

    /// Every one waiting for a parcel, or for the driver to rest, looks again.
    pub(super) fn moves(&self) {
        self.moved.notify_all();
        self.placed.notify_waiters();
    }

    /// The driver's standing, locked.
    pub(super) fn driver(&self) -> MutexGuard<'_, Driver> {
        self.driver.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// What stopped a pass's decode: the error as it was met, for the first read to
/// come to it, and what a later one is told, that first being perhaps a piece's
/// read past the end of its block, which nobody hears.
struct Refused {
    met: Option<Error>,
    again: Option<Again>,
}

/// An error of the two kinds a decode is stopped by, said once more.
enum Again {
    Codec { codec: &'static str, said: String },
    Io { kind: std::io::ErrorKind, said: String },
}

impl Driver {
    /// `error` stopped the decode.
    pub(super) fn refuse(&mut self, error: Error) {
        let again = match &error {
            Error::Codec { codec, cause } => Some(Again::Codec { codec, said: cause.to_string() }),
            Error::Io(cause) => Some(Again::Io { kind: cause.kind(), said: cause.to_string() }),
            _ => None,
        };
        self.refused = Some(Refused { met: Some(error), again });
    }

    /// Whether the decode was stopped, by an error or with its source.
    pub(super) fn stopped(&self) -> bool {
        self.refused.is_some() || self.over
    }

    /// What stopped it, for a read come to where it did, the text before it
    /// filed and read first: `None` where nothing has, or where it is said to
    /// one read alone, which the pass then refuses as it does any past a failure.
    pub(super) fn refusal(&mut self) -> Option<Error> {
        let refused = self.refused.as_mut()?;
        refused.met.take().or_else(|| {
            Some(match refused.again.as_ref()? {
                Again::Codec { codec, said } => {
                    Error::codec(codec, std::io::Error::other(said.clone()))
                }
                Again::Io { kind, said } => Error::Io(std::io::Error::new(*kind, said.clone())),
            })
        })
    }
}
