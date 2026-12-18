//! The decoders standing between a pallet's parcels: each the decode a reader
//! kept after landing a parcel, so the next parcel of its pallet goes on from
//! there rather than from the pallet's start (`docs/design/decisions.md`,
//! "D322").

use std::sync::Mutex;

use pgdt_core::Result;

use super::super::{Codec, PalletRead, Positioned};

/// The decoders standing in their pallets between reads, least-recently-used
/// first, **at most one a reader still reading**.
///
/// **Found by where it stands, not by whose it was**: a read of parcel `n` of
/// a pallet takes the decoder standing furthest into that pallet at or before
/// `n`, whichever reader left it there. So a reader whose tail read landed in
/// its successor's pallet leaves the successor its decoder, and an async read,
/// which keeps nothing of its own between calls, finds the one its last read
/// left. **Both arms hold one**: the local arm decodes through it on its
/// read's thread ([`Standing::decode`]); the fetched arm takes and stands its
/// decoders around the fetches between parcels
/// (`docs/design/decisions.md`, "D323"). *Rejected:* a decoder held by each reader's `BlockingRead`, which an
/// async read does not have and a neighbour could not reach.
///
/// **Charged as the decode a reader is charged** (`DecodeBudget::readers`
/// bounding how many stand), so keeping one raises no charge. Every parcel it
/// decoded was checked before it was handed out, so one is dropped
/// unfinished freely: as it finishes its pallet, as the readers still reading
/// fall below those standing, and as a run's reads complete.
#[derive(Default)]
pub(in crate::source::compressed) struct Standing {
    decoders: Mutex<Vec<Stand>>,
    /// How many decoders were begun at a pallet's start.
    #[cfg(test)]
    begun: std::sync::atomic::AtomicUsize,
}

/// One decoder standing in pallet `pallet`, at the start of the parcel its
/// [`PalletRead::parcel`] names.
struct Stand {
    pallet: usize,
    read: Box<dyn PalletRead>,
}

impl Standing {
    /// Decode parcel `nth` of pallet `pallet` into `out`, exactly its
    /// plaintext long, checked before this returns: by the decoder standing
    /// furthest into the pallet at or before that parcel, or by one begun at
    /// the pallet's start, the parcels before it decoded, checked and
    /// discarded. The decoder then stands at the next parcel, `readers` of
    /// them at most, or is dropped where the pallet is finished.
    ///
    /// A decode that fails drops its decoder, there being no state the next
    /// read can reason about.
    pub(in crate::source::compressed) fn decode(
        &self,
        codec: &dyn Codec,
        source: &dyn Positioned,
        (pallet, nth): (usize, usize),
        out: &mut [u8],
        readers: usize,
    ) -> Result<()> {
        let mut read = match self.take(pallet, nth, readers) {
            Some(read) => read,
            None => codec.begin(pallet, source)?,
        };
        read.read_parcel(source, nth, out)?;
        self.stand(pallet, read, readers);
        Ok(())
    }

    /// The decoder standing furthest into `pallet` at or before parcel `nth`,
    /// taken from the list; or `None`, the caller to begin one at the
    /// pallet's start, room made for it first, so a decoder begun beside every
    /// reader's standing one stays inside the count of `readers`.
    pub(in crate::source::compressed) fn take(
        &self,
        pallet: usize,
        nth: usize,
        readers: usize,
    ) -> Option<Box<dyn PalletRead>> {
        let taken = {
            let mut decoders = self.decoders.lock().unwrap_or_else(|e| e.into_inner());
            decoders
                .iter()
                .enumerate()
                .filter(|(_, stand)| stand.pallet == pallet && stand.read.parcel() <= nth)
                .max_by_key(|(_, stand)| stand.read.parcel())
                .map(|(at, _)| at)
                .map(|at| decoders.remove(at).read)
        };
        if taken.is_none() {
            self.trim(readers.saturating_sub(1));
            #[cfg(test)]
            self.begun.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        taken
    }

    /// Stand `read` in `pallet` as most-recently-used, dropping the
    /// least-recently-used past `readers`; or drop it, where it has finished
    /// its pallet.
    pub(in crate::source::compressed) fn stand(
        &self,
        pallet: usize,
        read: Box<dyn PalletRead>,
        readers: usize,
    ) {
        if read.is_finished() {
            return;
        }
        let dropped = {
            let mut decoders = self.decoders.lock().unwrap_or_else(|e| e.into_inner());
            decoders.push(Stand { pallet, read });
            let over = decoders.len().saturating_sub(readers.max(1));
            decoders.drain(..over).collect::<Vec<_>>()
        };
        drop(dropped);
    }

    /// Drop the least-recently-used decoders down to `keep`: before a decoder
    /// is begun, and as a reader parks (`CompressedFileSource::hint_parked`).
    /// What is dropped is freed outside the lock.
    pub(in crate::source::compressed) fn trim(&self, keep: usize) {
        let dropped = {
            let mut decoders = self.decoders.lock().unwrap_or_else(|e| e.into_inner());
            let over = decoders.len().saturating_sub(keep);
            decoders.drain(..over).collect::<Vec<_>>()
        };
        drop(dropped);
    }

    /// How many decoders stand now.
    #[cfg(test)]
    pub(in crate::source::compressed) fn len(&self) -> usize {
        self.decoders.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// How many decoders were begun at a pallet's start.
    #[cfg(test)]
    pub(in crate::source::compressed) fn begun(&self) -> usize {
        self.begun.load(std::sync::atomic::Ordering::Relaxed)
    }
}
