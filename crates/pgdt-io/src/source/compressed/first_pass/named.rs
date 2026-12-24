//! What a first pass calls what it reads, in its status lines and its
//! refusals.

use std::sync::Arc;

use pgdt_core::{EntryName, Position};

/// **What a first pass reads, named**: by its origin as a message to the user
/// names it, and an archive's entry by its name beside, which its index is
/// filed under and what its refusals count from.
///
/// A `String` because naming `source::origin` here closes a module cycle
/// through the openers.
#[derive(Clone)]
pub(crate) struct Named {
    source: String,
    entry: Option<Arc<EntryName>>,
    said_past: u64,
}

impl Named {
    /// The stream of the entry `entry`, `source` the file it is in: its pass
    /// says it has started, and completed, only once it is read past
    /// `said_past` bytes in, an archive holding thousands of entries no pass
    /// is long over (`docs/design/decisions.md`, "D333").
    pub(crate) fn entry(source: String, entry: Arc<EntryName>, said_past: u64) -> Named {
        Named { source, entry: Some(entry), said_past }
    }

    /// The file, as a status line names it.
    pub(crate) fn source(&self) -> &str {
        &self.source
    }

    /// The entry whose stream it is, `None` where it is the dump's own file.
    pub(crate) fn stream(&self) -> Option<&Arc<EntryName>> {
        self.entry.as_ref()
    }

    /// Where a refusal of what lies `stored` bytes into it is, `plaintext`
    /// bytes decoded before it: a file's byte, or its entry's.
    pub(crate) fn at(&self, stored: u64, plaintext: u64) -> Position {
        match &self.entry {
            None => Position::in_file(stored),
            Some(entry) => Position::in_entry(Arc::clone(entry), plaintext),
        }
    }

    /// Whether a read ending `to` bytes in is one its pass says it has started
    /// for.
    pub(super) fn says(&self, to: u64) -> bool {
        self.entry.is_none() || to > self.said_past
    }
}

impl From<String> for Named {
    /// A file, whose pass says it has started at its first read.
    fn from(source: String) -> Named {
        Named { source, entry: None, said_past: 0 }
    }
}

impl From<&str> for Named {
    fn from(source: &str) -> Named {
        source.to_owned().into()
    }
}
