//! The decoders standing between a pallet's parcels: each the decode a reader
//! kept after landing a parcel, so the next parcel of its pallet goes on from
//! there rather than from the pallet's start (`docs/design/decisions.md`,
//! "D322").

use std::sync::{Arc, Mutex};

use pgdt_core::Result;

use crate::source::runs::Seats;

use super::super::{Codec, PalletRead};
use super::same_index;
use crate::source::positioned::Positioned;

/// The parcel path's decoders, of every stream of the dump: those standing in
/// their pallets between reads, least-recently-used first, and how many are in a reader's
/// hand ([`InHand`]), **those standing trimmed to the readers still reading
/// less those in hand**.
///
/// **Found by where it stands, not by whose it was**: a read of parcel `n` of
/// a pallet takes the decoder standing furthest into that pallet of its
/// stream, named by the index it decodes by, at or before
/// `n`, whichever reader left it there. So a reader whose tail read landed in
/// its successor's pallet leaves the successor its decoder, and an async read,
/// which keeps nothing of its own between calls, finds the one its last read
/// left. **Both arms hold one**: the local arm decodes through it on its
/// read's thread, the fetched arm around the fetches between parcels
/// (`docs/design/decisions.md`, "D323"). *Rejected:* a decoder held by each
/// reader's `BlockingRead`, which an async read does not have and a neighbour
/// could not reach; dropping first, over the least recently used, a decoder
/// further into its pallet than its owner, which saves nothing
/// (`runs/p55.4.1-decoders/count-behind.txt`); no parcel at all, every reader of
/// every codec a decoder and a chunk, which loses the retained parcel a read
/// behind is answered by.
///
/// **Charged as the decode a reader is charged** ([`Seats::reading`] bounding
/// how many there are), so keeping one raises no charge, and **every decode of
/// the parcel path is counted**, a pallet of one parcel's included, which
/// never stands: what may stand is the readers still reading less the decodes
/// in hand, so a reader beginning one drops what stands over that first.
/// Every parcel a standing decoder decoded was checked before it was handed
/// out, so one is dropped unfinished freely.
///
/// **The readers are those of every run registered with its owner**, so two
/// scans of one dump keep a decoder a reader each, and none stands where no
/// run is registered: a decode a cancelled reader left running frees its
/// decoder as it ends (`docs/design/decisions.md`, "D324"). *Rejected:* the
/// count of the last run to say it reads, under which two scans at once leave
/// nothing standing, every parcel decoded from its pallet's start.
pub(in crate::source::compressed) struct Standing {
    decoders: Mutex<Decoders>,
    /// The readers still reading, of every run registered with its owner.
    seats: Arc<Seats>,
    /// How many decodes were begun at a pallet's start.
    #[cfg(test)]
    begun: std::sync::atomic::AtomicUsize,
}

/// What [`Standing`] holds behind its lock.
#[derive(Default)]
struct Decoders {
    standing: Vec<Stand>,
    /// How many [`InHand`]s are out, each a decoder or room for one.
    in_hand: usize,
}

impl Decoders {
    /// Take out the least-recently-used decoders standing over the `reading`
    /// readers less those in hand, for the caller to drop outside the lock.
    #[must_use]
    fn surplus(&mut self, reading: usize) -> Vec<Stand> {
        let keep = reading.saturating_sub(self.in_hand);
        let over = self.standing.len().saturating_sub(keep);
        self.standing.drain(..over).collect()
    }
}

/// One decoder standing in pallet `pallet` of the stream `index` is of, at the
/// start of the parcel its [`PalletRead::parcel`] names.
struct Stand {
    index: Arc<dyn Codec>,
    pallet: usize,
    read: Box<dyn PalletRead>,
}

impl Standing {
    /// None standing and none in hand, over the readers `seats` counts.
    pub(super) fn over(seats: Arc<Seats>) -> Self {
        Self {
            decoders: Mutex::default(),
            seats,
            #[cfg(test)]
            begun: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// A decode of parcel `nth` of pallet `pallet` of the stream `index` is of,
    /// in the caller's hand until it is dropped or stands: the decoder standing furthest into the pallet
    /// at or before that parcel, or room for one to begin at the pallet's
    /// start, what stands over it dropped before this returns.
    pub(in crate::source::compressed) fn take(
        self: &Arc<Self>,
        index: &Arc<dyn Codec>,
        pallet: usize,
        nth: usize,
    ) -> InHand {
        let (read, over) = {
            let mut decoders = self.decoders.lock().unwrap_or_else(|e| e.into_inner());
            let read = decoders
                .standing
                .iter()
                .enumerate()
                .filter(|(_, stand)| stand.pallet == pallet && same_index(&stand.index, index))
                .filter(|(_, stand)| stand.read.parcel() <= nth)
                .max_by_key(|(_, stand)| stand.read.parcel())
                .map(|(at, _)| at)
                .map(|at| decoders.standing.remove(at).read);
            decoders.in_hand += 1;
            (read, decoders.surplus(self.seats.reading()))
        };
        drop(over);
        #[cfg(test)]
        if read.is_none() {
            self.begun.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let (standing, index) = (Arc::clone(self), Arc::clone(index));
        InHand { standing, index, pallet, read, stands: false }
    }

    /// Drop the least-recently-used decoders standing over the readers still
    /// reading less the decodes in hand: as a reader parks
    /// and as a run ends, told by its owner (`DecodeBudget::settle`).
    ///
    /// The count is read under the lock here and as a decode is taken and
    /// given back, so a decoder standing as a reader parks or a run ends is
    /// dropped by one or the other.
    pub(in crate::source::compressed) fn trim(&self) {
        let over = {
            let mut decoders = self.decoders.lock().unwrap_or_else(|e| e.into_inner());
            decoders.surplus(self.seats.reading())
        };
        drop(over);
    }

    /// One decode out of hand, its decoder standing as most-recently-used
    /// where it is `stand`.
    fn give_back(&self, stand: Option<Stand>) {
        let over = {
            let mut decoders = self.decoders.lock().unwrap_or_else(|e| e.into_inner());
            decoders.in_hand -= 1;
            decoders.standing.extend(stand);
            decoders.surplus(self.seats.reading())
        };
        drop(over);
    }

    /// How many decoders stand now.
    #[cfg(test)]
    pub(in crate::source::compressed) fn len(&self) -> usize {
        self.decoders.lock().unwrap_or_else(|e| e.into_inner()).standing.len()
    }

    /// How many decodes were begun at a pallet's start.
    #[cfg(test)]
    pub(in crate::source::compressed) fn begun(&self) -> usize {
        self.begun.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// One decode in a reader's hand ([`Standing::take`]), counted from before its
/// decoder is begun, or its window fetched, until after it is freed or stands.
///
/// **Dropped, it frees its decoder**: a decode that fails, or whose future is
/// cancelled, leaves no state the next read can reason about.
pub(in crate::source::compressed) struct InHand {
    standing: Arc<Standing>,
    index: Arc<dyn Codec>,
    pallet: usize,
    read: Option<Box<dyn PalletRead>>,
    /// Whether the decoder stands when this is dropped ([`InHand::stand`]).
    stands: bool,
}

impl InHand {
    /// The decoder, where one was standing or has begun.
    pub(in crate::source::compressed) fn read(&self) -> Option<&dyn PalletRead> {
        self.read.as_deref()
    }

    /// The decoder, begun at the pallet's start where none was standing.
    pub(in crate::source::compressed) fn decoder(
        &mut self,
        source: &dyn Positioned,
    ) -> Result<&mut dyn PalletRead> {
        let read = match self.read.take() {
            Some(read) => read,
            None => self.index.begin(self.pallet, source)?,
        };
        Ok(&mut **self.read.insert(read))
    }

    /// Stand the decoder in its pallet as most-recently-used, or drop it where
    /// it has finished its pallet.
    pub(in crate::source::compressed) fn stand(mut self) {
        self.stands = true;
    }
}

impl Drop for InHand {
    fn drop(&mut self) {
        // A decoder that does not stand is freed here, before it is uncounted.
        let kept = self.read.take().filter(|read| self.stands && !read.is_finished());
        let index = Arc::clone(&self.index);
        self.standing.give_back(kept.map(|read| Stand { index, pallet: self.pallet, read }));
    }
}

#[cfg(test)]
mod tests;
