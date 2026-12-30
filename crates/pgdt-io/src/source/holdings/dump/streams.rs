//! **An opened dump's table of compression indexes by stream**, laid out as a
//! cache's is: what each compressed source and first pass built over the dump
//! files, and a load, and what a save reads and an entry's source is built by
//! (`docs/design/decisions.md`, "D330", "D333").

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use pgdt_core::{ChunkPlace, EntryName};

use crate::source::compressed::{Codec, CompressionIndex, StreamCost};

/// What answers a stream's index as it stands. **It must reach nothing holding
/// the dump**, or neither is freed: a source files its codec and a pass its
/// decodes, never themselves, and the transport a fetched pass's decodes hold
/// is built over no owner.
///
/// Deficiency register: `deficiency: KD271` — a gzip pass's decodes reach it once
/// a task has run ahead of them, `Seats` holding the owner, so a pass dropped
/// before its file's end is never freed, with its stream's descriptor and the
/// owner's pools: the row the end replaces is what breaks the ring. By the code
/// and no run. **(c) unowned**; closing it is a seat that holds what counts the
/// threads and not the owner whole.
#[derive(Clone)]
pub(super) enum Row {
    /// A first pass over the dump's own file, as far as it has got.
    Passing(Arc<dyn Fn() -> CompressionIndex + Send + Sync>),
    /// The complete index, which every source of the stream decodes by, so
    /// that they share its parcels (`docs/design/decisions.md`, "D332").
    Indexed(Arc<dyn Codec>),
}

impl Row {
    fn index(&self) -> CompressionIndex {
        match self {
            Self::Passing(index) => index(),
            Self::Indexed(codec) => codec.index(),
        }
    }
}

/// **What a first read of an archive's entry meets**, as far as is known before
/// a byte of it is ([`OpenedDump::expect_first_reads`](crate::OpenedDump::expect_first_reads)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirstRead {
    /// How many bytes of the archive it is stored in, or the most it could be
    /// where nothing says.
    pub stored: u64,
    /// How many reaches a pass over it is cut into for tasks ahead of its frontier
    /// ([`EntryCodec::pass_reaches`](crate::EntryCodec::pass_reaches)): one where it
    /// runs none.
    pub reaches: u64,
}

/// The streams indexed.
#[derive(Default)]
pub(super) struct Streams(Mutex<Table>);

#[derive(Default)]
struct Table {
    /// Each by its entry's name, the file's own by none, which orders first
    /// and the entries by their place in the archive.
    rows: BTreeMap<Option<Arc<EntryName>>, Row>,
    /// Where each custom archive's entry's stream lies in its chunks.
    places: BTreeMap<Arc<EntryName>, Arc<[ChunkPlace]>>,
    /// What holds the reader of any entry indexed.
    entries: StreamCost,
    /// How many pallets the indexed entry of the most has.
    pallets: usize,
    /// What a first read of each entry told of meets, until it is indexed.
    unread: BTreeMap<Arc<EntryName>, FirstRead>,
}

impl Streams {
    pub(super) fn file(&self, stream: Option<Arc<EntryName>>, row: Row) {
        let mut table = self.table();
        if let (Some(name), Row::Indexed(codec)) = (&stream, &row) {
            table.entries = table.entries.most(StreamCost::pulled(&**codec));
            table.pallets = table.pallets.max(codec.pallet_count());
            table.unread.remove(name);
        }
        table.rows.insert(stream, row);
    }

    /// A first read of the entry `stream` meets `read`: kept where the entry is
    /// not indexed yet.
    pub(super) fn expect(&self, stream: Arc<EntryName>, read: FirstRead) {
        let mut table = self.table();
        if !table.rows.contains_key(&Some(Arc::clone(&stream))) {
            table.unread.insert(stream, read);
        }
    }

    pub(super) fn file_places(&self, stream: Arc<EntryName>, places: Arc<[ChunkPlace]>) {
        self.table().places.insert(stream, places);
    }

    pub(super) fn places(&self, stream: &Arc<EntryName>) -> Option<Arc<[ChunkPlace]>> {
        self.table().places.get(stream).cloned()
    }

    pub(super) fn holds(&self, stream: Option<Arc<EntryName>>) -> bool {
        self.table().rows.contains_key(&stream)
    }

    /// **Asked with the table unlocked**: a first pass answers under the lock
    /// it files its indexed source's row under.
    pub(super) fn index(&self, stream: Option<Arc<EntryName>>) -> Option<CompressionIndex> {
        let row = self.table().rows.get(&stream).cloned();
        row.map(|row| row.index())
    }

    /// What the entry `stream` decodes by, once it is indexed.
    pub(super) fn codec(&self, stream: Arc<EntryName>) -> Option<Arc<dyn Codec>> {
        match self.table().rows.get(&Some(stream)) {
            Some(Row::Indexed(codec)) => Some(Arc::clone(codec)),
            Some(Row::Passing(_)) | None => None,
        }
    }

    /// Every row, each asked so.
    pub(super) fn indexes(&self) -> Vec<(Option<Arc<EntryName>>, CompressionIndex)> {
        let rows = self.table().rows.clone();
        rows.into_iter().map(|(stream, row)| (stream, row.index())).collect()
    }

    /// What the reader of any entry indexed costs.
    pub(super) fn entries(&self) -> StreamCost {
        self.table().entries
    }

    /// The most pallets of any entry indexed, and what holds a first read of any
    /// that is not: the most bytes and the most reaches, at least one.
    pub(super) fn widest(&self) -> (usize, FirstRead) {
        let table = self.table();
        let unread =
            table.unread.values().fold(FirstRead { stored: 0, reaches: 1 }, |most, read| {
                FirstRead {
                    stored: most.stored.max(read.stored),
                    reaches: most.reaches.max(read.reaches),
                }
            });
        (table.pallets, unread)
    }

    fn table(&self) -> MutexGuard<'_, Table> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
