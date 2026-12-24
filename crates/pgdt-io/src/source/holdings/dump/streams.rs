//! **An opened dump's table of compression indexes by stream**, laid out as a
//! cache's is: what each compressed source and first pass built over the dump
//! files, and a save reads (`docs/design/decisions.md`, "D330").

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use pgdt_core::EntryName;

use crate::source::compressed::CompressionIndex;

/// What answers a stream's index as it stands.
type Indexed = Arc<dyn Fn() -> CompressionIndex + Send + Sync>;

/// The streams indexed, each by its entry's name, the file's own by none,
/// which orders first and the entries by their place in the archive.
#[derive(Default)]
pub(super) struct Streams(Mutex<BTreeMap<Option<Arc<EntryName>>, Indexed>>);

impl Streams {
    pub(super) fn file(&self, stream: Option<Arc<EntryName>>, index: Indexed) {
        self.rows().insert(stream, index);
    }

    pub(super) fn holds(&self, stream: Option<Arc<EntryName>>) -> bool {
        self.rows().contains_key(&stream)
    }

    /// **Asked with the table unlocked**: a first pass answers under the lock
    /// it files its indexed source's row under.
    pub(super) fn index(&self, stream: Option<Arc<EntryName>>) -> Option<CompressionIndex> {
        let row = self.rows().get(&stream).cloned();
        row.map(|index| index())
    }

    /// Every row, each asked so.
    pub(super) fn indexes(&self) -> Vec<(Option<Arc<EntryName>>, CompressionIndex)> {
        let rows = self.rows().clone();
        rows.into_iter().map(|(stream, index)| (stream, index())).collect()
    }

    fn rows(&self) -> MutexGuard<'_, BTreeMap<Option<Arc<EntryName>>, Indexed>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
