//! **What one opened dump is**, asked of it and of none of its sources
//! (`docs/design/decisions.md`, "D330"): what identifies it, the files of a
//! directory archive, what decoding one of its entries holds, and the
//! compression index of each stream it is read out of ([`streams`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use pgdt_core::EntryName;

use self::streams::Streams;
use crate::source::compressed::CompressionIndex;
use crate::source::directory::DirectoryFiles;
use crate::source::identity::Identity;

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
    /// What a reader of the archive it holds decodes an entry in, zero where
    /// it holds none or decodes nothing ([`OpenedDump::set_entry_decode`]).
    entry_decode: AtomicU64,
    streams: Streams,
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

    /// **File what answers `stream`'s index**, in place of what did: a
    /// compressed source as it is built, and a first pass until the indexed
    /// source it hands over to is. Asked afresh each time, so an index is held
    /// where it is read and never twice. What `index` holds must reach no
    /// source holding this dump, which would then free neither.
    pub(in crate::source) fn file_index(
        &self,
        stream: Option<Arc<EntryName>>,
        index: impl Fn() -> CompressionIndex + Send + Sync + 'static,
    ) {
        self.known.streams.file(stream, Arc::new(index));
    }

    /// **What a reader of the archive this dump is must hold to decode one of
    /// its entries**, the plaintext aside, told once as the archive is opened:
    /// part of what its file's source then recommends a reader is charged
    /// ([`ByteRangeSource::default_worker_memory`](crate::ByteRangeSource::default_worker_memory)),
    /// an arrangement being carved by that source whatever its readers read
    /// through (`docs/design/decisions.md`, "D299", "D306").
    pub fn set_entry_decode(&self, decoder: u64) {
        self.known.entry_decode.store(decoder, Ordering::Relaxed);
    }

    /// What [`Self::set_entry_decode`] was told, zero before it is.
    pub(in crate::source) fn entry_decode(&self) -> u64 {
        self.known.entry_decode.load(Ordering::Relaxed)
    }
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
