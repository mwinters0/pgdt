//! **Where a byte of a dump is**: what an error names, the ledger orders held
//! lines by and a block is identified by, whatever holds the dump
//! (`docs/design/decisions.md`, "D298").

use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// **A position in a dump**: an offset in one entry's plaintext, or in the
/// file itself, which a plain dump is all of.
///
/// **It orders as the dump does**: by entry, in the order the archive's table
/// of contents lists them, then by offset, and the file's own bytes before
/// any entry's. Offsets in two entries are never compared, each counting from
/// its own start, so a reader derives every position in the block it reads
/// from that block's ([`Position::at`]).
///
/// It prints as the number a message puts after "offset": `93`, or `93 of
/// entry 3456 (TABLE DATA public.big)`. Exported as that number alone in the
/// file, and as the number beside its entry in one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position {
    /// The entry `offset` counts in, `None` the file itself. First, so the
    /// derived order is the dump's.
    entry: Option<Arc<EntryName>>,
    offset: u64,
}

impl Position {
    /// `offset` bytes into the file itself.
    pub const fn in_file(offset: u64) -> Self {
        Self { entry: None, offset }
    }

    /// `offset` bytes into `entry`'s plaintext.
    pub const fn in_entry(entry: Arc<EntryName>, offset: u64) -> Self {
        Self { entry: Some(entry), offset }
    }

    /// The position `offset` bytes into what this one is in: the same entry,
    /// or the file.
    pub fn at(&self, offset: u64) -> Self {
        Self { entry: self.entry.clone(), offset }
    }

    /// The position `bytes` past this one, in the same entry or file.
    pub fn past(&self, bytes: u64) -> Self {
        self.at(self.offset + bytes)
    }

    /// The bytes before it in what it is in.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// The entry it is in, `None` where it is in the file itself.
    pub fn entry(&self) -> Option<&EntryName> {
        self.entry.as_deref()
    }
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.entry {
            None => self.offset.fmt(f),
            Some(entry) => write!(f, "{} of {entry}", self.offset),
        }
    }
}

impl Serialize for Position {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct InEntry<'a> {
            entry: &'a EntryName,
            offset: u64,
        }
        match &self.entry {
            None => self.offset.serialize(serializer),
            Some(entry) => InEntry { entry, offset: self.offset }.serialize(serializer),
        }
    }
}

/// **An archive's entry as a [`Position`] names it**: by the dump ID
/// `pg_restore -l` lists it under, its kind and its table, and ordered by its
/// place in the table of contents, which a dump ID does not follow. Persisted
/// as it is, in an archive's entries and each block's address.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct EntryName {
    /// Its place in the table of contents, from zero, in whose order the data
    /// lies (`docs/design/postgres-invariants.md`, I109). First, so the
    /// derived order is the archive's.
    pub place: u32,
    pub dump_id: u32,
    /// `TABLE DATA`, `BLOBS`.
    pub kind: String,
    /// The table its data is of, qualified, where it is one's.
    pub table: Option<String>,
}

impl fmt::Display for EntryName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { dump_id, kind, table, .. } = self;
        match table {
            Some(table) => write!(f, "entry {dump_id} ({kind} {table})"),
            None => write!(f, "entry {dump_id} ({kind})"),
        }
    }
}

/// **A place in an entry's data held in an archive's chunks**
/// (`docs/design/postgres-invariants.md`, I111): what a read of the entry goes
/// on from, walking nothing ahead of it. Persisted as it is, in an archive's
/// entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkPlace {
    /// How many of the entry's bytes, put back together, lie ahead of the
    /// chunk's first.
    pub offset: u64,
    /// The byte of the file the chunk's length is at.
    pub at: u64,
}

#[cfg(test)]
mod tests;
