//! **What one opened dump is**, asked of it and of none of its sources
//! (`docs/design/decisions.md`, "D330"): what identifies it, the files of a
//! directory archive, what decoding one of its entries holds and where a
//! first pass over one keeps its windows, and the compression index of each
//! stream it is read out of, with where a custom archive's lies in its chunks
//! ([`streams`]).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use pgdt_core::{ChunkPlace, EntryName};

pub use self::charge::EntryCharge;
use self::streams::{Row, Streams};
use crate::cores;
use crate::parallelism::{RowWork, WorkerMemory};
use crate::source::compressed::{Codec, CompressionIndex, WindowStore, codec_over, parcel_slot};
use crate::source::directory::DirectoryFiles;
use crate::source::identity::Identity;

mod charge;
mod streams;

/// **What the dump behind a source is**, whichever source of it is asked
/// through: its file's, an entry's, a wrapper's. Made with the root source and
/// held by its owner ([`Holdings`](crate::Holdings)), so a source built over
/// another forwards none of it (`docs/design/decisions.md`, "D330").
///
/// **A clone is the same dump.**
#[derive(Clone)]
pub struct OpenedDump {
    /// What its bytes are stored in.
    identity: Arc<dyn Identity>,
    known: Arc<Known>,
}

/// What is known of a dump beside its identity.
#[derive(Default)]
struct Known {
    /// Where it is a directory archive.
    directory: Option<Arc<DirectoryFiles>>,
    /// What a reader of the archive it holds is charged for its compressed
    /// entries ([`OpenedDump::set_entry_charge`]).
    entry_charge: Mutex<EntryCharge>,
    /// Where a first pass over an entry keeps its windows
    /// ([`OpenedDump::keep_windows`]).
    windows: Mutex<WindowStore>,
    streams: Streams,
}

/// What the compressed stream of an archive's entry is stored in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryStored {
    /// A file of its own of so many bytes, in a directory archive.
    File(u64),
    /// A custom archive's chunks, a read entering them at these places, the
    /// last where they end.
    Chunks(Arc<[ChunkPlace]>),
}

impl EntryStored {
    /// How many bytes the stream is, `None` where nothing says.
    fn bytes(&self) -> Option<u64> {
        match self {
            Self::File(bytes) => Some(*bytes),
            Self::Chunks(places) => places.last().map(|end| end.offset),
        }
    }
}

impl OpenedDump {
    /// The dump stored in what `identity` identifies.
    pub(crate) fn of(identity: Arc<dyn Identity>) -> Self {
        Self { identity, known: Arc::default() }
    }

    /// The directory archive whose files are `files`, its `toc.dat`
    /// identified by `contents`.
    pub(in crate::source) fn of_directory(
        contents: Arc<dyn Identity>,
        files: Arc<DirectoryFiles>,
    ) -> Self {
        let known = Known { directory: Some(files), ..Known::default() };
        Self { identity: contents, known: Arc::new(known) }
    }

    /// This dump, everything known of it shared, identified by `identity`.
    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn identified(&self, identity: Arc<dyn Identity>) -> Self {
        Self { identity, known: Arc::clone(&self.known) }
    }

    /// **What identifies it**: what a cache records and a run's watch
    /// compares.
    pub fn identity(&self) -> &dyn Identity {
        self.identity.as_ref()
    }

    /// Whether it is fetched, each read of it a request, rather than read off
    /// this machine.
    pub fn is_fetched(&self) -> bool {
        self.identity.remote_identity().is_some()
    }

    /// The files of the directory archive it is, `None` where it is none.
    pub fn directory(&self) -> Option<&DirectoryFiles> {
        self.known.directory.as_deref()
    }

    /// Whether its file is compressed whole, whatever the file holds.
    pub fn is_compressed(&self) -> bool {
        self.known.streams.holds(None)
    }

    /// **The index of the file compressed whole**, `None` where it is not one:
    /// built at open or handed in from a cache, or as far as a first pass over
    /// it has got — its last pallet open until the end — which a save persists
    /// and a later pass resumes from (`docs/design/decisions.md`, "D18").
    ///
    /// A value rather than a borrow: a caller building a `CacheFile` needs to
    /// own it across an `await`.
    pub fn compression_index(&self) -> Option<CompressionIndex> {
        self.known.streams.index(None)
    }

    /// The codec of the file a first pass is still building the index of, one
    /// partition until a read reaches its end; `None` once one has, and where
    /// nothing has to be built.
    pub fn in_first_pass(&self) -> Option<&'static str> {
        self.compression_index().filter(|index| !index.is_complete()).map(|index| index.codec())
    }

    /// **Every compressed stream it is read out of and its index**, laid out
    /// as a cache's table of them is: a stream by its entry's name, the file's
    /// own by none and first, the entries in the archive's order.
    pub fn compression_indexes(&self) -> Vec<(Option<Arc<EntryName>>, CompressionIndex)> {
        self.known.streams.indexes()
    }

    /// **File what answers the file's own index while a first pass builds
    /// it**, asked afresh each time, so an index is held where it is read and
    /// never twice. What `index` holds must reach no source holding this dump,
    /// which would then free neither.
    pub(in crate::source) fn file_pass(
        &self,
        index: impl Fn() -> CompressionIndex + Send + Sync + 'static,
    ) {
        self.known.streams.file(None, Row::Passing(Arc::new(index)));
    }

    /// **File what `stream` decodes by, its complete index**, in place of what
    /// answered for it: a compressed source over the file as it is built, or
    /// a first pass handing over. What `codec` holds must reach no source
    /// holding this dump, which would then free neither.
    pub(in crate::source) fn file_index(
        &self,
        stream: Option<Arc<EntryName>>,
        codec: Arc<dyn Codec>,
    ) {
        self.known.streams.file(stream, Row::Indexed(codec));
    }

    /// What the entry `stream` decodes by, where its index is filed: the one
    /// value every source of it takes, so they share its parcels
    /// (`docs/design/decisions.md`, "D332").
    pub(in crate::source) fn entry_index(&self, stream: &Arc<EntryName>) -> Option<Arc<dyn Codec>> {
        self.known.streams.codec(Arc::clone(stream))
    }

    /// **File where the stream of the entry `stream` lies in its chunks**, a
    /// custom archive's, as a first pass over it found them, ahead of the index
    /// that pass files: whoever finds the index finds them
    /// (`docs/design/decisions.md`, "D334").
    pub(in crate::source) fn file_places(
        &self,
        stream: &Arc<EntryName>,
        places: Arc<[ChunkPlace]>,
    ) {
        self.known.streams.file_places(Arc::clone(stream), places);
    }

    /// What [`Self::file_places`] was told of the entry `stream`.
    pub(in crate::source) fn entry_places(
        &self,
        stream: &Arc<EntryName>,
    ) -> Option<Arc<[ChunkPlace]>> {
        self.known.streams.places(stream)
    }

    /// **File the entries' indexes a cache holds**, each beside what its stream
    /// is stored in, checked against how long that is reading no byte of it, so
    /// that a read of one enters at its rows: all of them, or none and `false`
    /// where one does not describe its stream.
    #[must_use]
    pub fn load_entry_indexes(
        &self,
        indexes: impl IntoIterator<Item = (Arc<EntryName>, EntryStored, CompressionIndex)>,
    ) -> bool {
        let rows = indexes.into_iter().map(|(name, stored, index)| {
            let codec = codec_over(index, stored.bytes()?).ok()?;
            Some((name, stored, codec))
        });
        let Some(rows) = rows.collect::<Option<Vec<_>>>() else { return false };
        for (name, stored, codec) in rows {
            if let EntryStored::Chunks(places) = stored {
                self.file_places(&name, places);
            }
            self.file_index(Some(name), codec);
        }
        true
    }

    /// **What a reader of the archive this dump is must hold to read one of
    /// its entries**, told once as the archive is opened: what its file's
    /// source then recommends a reader is charged
    /// ([`ByteRangeSource::default_worker_memory`](crate::ByteRangeSource::default_worker_memory)),
    /// an arrangement being carved by that source whatever its readers read
    /// through (`docs/design/decisions.md`, "D299", "D306").
    pub fn set_entry_charge(&self, charge: EntryCharge) {
        *locked(&self.known.entry_charge) = charge;
    }

    /// What [`Self::set_entry_charge`] was told, nothing before it is.
    pub(in crate::source) fn entry_charge(&self) -> EntryCharge {
        *locked(&self.known.entry_charge)
    }

    /// **What a reader of its entries costs, reading `chunk` bytes at a
    /// time and doing `work` with their rows**, `None` where it holds that chunk
    /// alone: what holds a first read of one and, once any is indexed, a read of
    /// the widest of those too (`docs/design/decisions.md`, "D333").
    pub(in crate::source) fn entry_memory(
        &self,
        chunk: usize,
        work: RowWork,
    ) -> Option<WorkerMemory> {
        let charge = self.entry_charge();
        if charge == EntryCharge::default() {
            return None;
        }
        let read = charge.beside(chunk);
        let indexed = self.known.streams.entries().worker_memory(read as u64);
        Some(charge.memory(read, self.entry_parcel(), work).most(indexed.unwrap_or_default()))
    }

    /// **What a first pass over an entry holds going ahead of its readers**, each
    /// reading `chunk` bytes at a time, them among it: apart from its tasks, which
    /// the budget must hold for it to go ahead, and with them, which a count of
    /// workers costs. The two are one unless it `runs_tasks`
    /// (`docs/design/decisions.md`, "D344", "D346").
    pub(in crate::source) fn entry_filing(
        &self,
        chunk: usize,
        runs_tasks: bool,
    ) -> (WorkerMemory, WorkerMemory) {
        let (charge, parcel) = (self.entry_charge(), self.entry_parcel());
        let read = charge.beside(chunk) as u64;
        if runs_tasks {
            let apart = charge.filing_beside_tasks(read, parcel);
            return (apart, charge.filing_with_tasks(read, parcel));
        }
        let filing = charge.filing(read, parcel);
        (filing, filing)
    }

    /// The slot a first pass over an entry decodes a parcel into.
    fn entry_parcel(&self) -> u64 {
        parcel_slot(self.windows().spacing().get())
    }

    /// **Tell how many reaches a first pass over each of `entries` is cut into**
    /// ([`EntryCodec::pass_reaches`](crate::EntryCodec::pass_reaches)), before a
    /// run over the archive is carved: what a first read of one allows is then
    /// part of what its file's source recommends, until that read has indexed
    /// it (`docs/design/decisions.md`, "D336").
    pub fn expect_passes(&self, entries: impl IntoIterator<Item = (Arc<EntryName>, u64)>) {
        for (name, reaches) in entries {
            self.known.streams.expect_pass(name, reaches);
        }
    }

    /// **How many workers the widest of its entries' compressed streams
    /// allows**, each recommended what a dump compressed so is: an indexed one
    /// its pallets, a gzip file no read has finished its reaches
    /// ([`Self::expect_passes`]), any other one (`docs/design/decisions.md`,
    /// "D336").
    pub(in crate::source) fn entry_workers(&self) -> usize {
        let (pallets, reaches) = self.known.streams.widest();
        cores::reading(pallets).max(cores::passing(reaches))
    }

    /// **Where a first pass over one of its entries keeps its windows**, told
    /// as the dump is opened: the OS temp directory, before it is.
    pub fn keep_windows(&self, store: WindowStore) {
        *locked(&self.known.windows) = store;
    }

    /// What [`Self::keep_windows`] was told.
    pub(in crate::source) fn windows(&self) -> WindowStore {
        locked(&self.known.windows).clone()
    }

    /// A first read of one of its entries begun from now on places its
    /// checkpoints, or an uncompressed one's places among its chunks, `spacing`
    /// apart, wherever its windows are kept: a test's, whose entry spans a few.
    #[cfg(any(test, feature = "test-support"))]
    pub fn space_entries(&self, spacing: std::num::NonZeroU64) {
        self.keep_windows(self.windows().spaced(spacing));
    }
}

fn locked<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

impl std::fmt::Debug for OpenedDump {
    /// What identifies it is `dyn`, so what is printable is its kind.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenedDump")
            .field("fetched", &self.is_fetched())
            .field("directory", &self.directory().is_some())
            .field("compressed", &self.is_compressed())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
