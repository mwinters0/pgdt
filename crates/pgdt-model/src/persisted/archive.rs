//! A `--format=custom` archive as the cache persists it beside its map: what
//! its header states that no span holds, and its table of contents' entries
//! (`docs/design/decisions.md`, "D303"). What reads an archive's bytes into
//! these is `pgdt_dump`'s `archive`.

use std::sync::Arc;

use pgdt_core::EntryName;
use serde::{Deserialize, Serialize};

/// **What an archive states beside its spans** ([`crate::DumpIndex::archive`]).
/// Its database and the versions it was dumped under are the schema's
/// ([`crate::DatabaseMetadata`]), as a plain dump's are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Archive {
    pub version: ArchiveVersion,
    /// What its header states its entries are compressed by. Nothing is decoded
    /// under it, each entry stating its own ([`ArchiveEntry::method`]).
    pub method: ArchiveMethod,
    pub created: ArchiveTime,
    /// Every entry of its table of contents, in that table's order, which is
    /// their data's: an entry's index is its [`EntryName::place`].
    pub entries: Vec<ArchiveEntry>,
}

/// The version of the archive format, `1.15.0` the one v16 writes (I106).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ArchiveVersion {
    pub major: u8,
    pub minor: u8,
    pub revision: u8,
}

/// How an entry's data is compressed, each a stream of its own (I112).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArchiveMethod {
    None,
    Gzip,
    Lz4,
    Zstd,
}

/// When an archive was begun, as its header states it: the writer's local
/// time, in a zone nothing in the file names (I106), so a clock's reading and
/// no instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveTime {
    pub year: i64,
    /// From 1.
    pub month: i64,
    pub day: i64,
    pub hour: i64,
    pub minute: i64,
    pub second: i64,
}

/// One entry of an archive's table of contents: what a reader of its data
/// needs of it. What it declares and what it names are its span's
/// ([`crate::Span::toc`]), but for an entry of framing, whose span holds none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveEntry {
    /// As a position in its data names it, shared with its block's address
    /// ([`crate::BlockStart::entry`]).
    pub name: Arc<EntryName>,
    pub section: ArchiveSection,
    /// How its data is compressed, [`ArchiveMethod::None`] data that is not;
    /// `None` exactly where it has none ([`EntryData::None`])
    /// (`docs/design/decisions.md`, "D308").
    pub method: Option<ArchiveMethod>,
    pub data: EntryData,
}

/// The section an entry states, [`ArchiveSection::None`] for an `ACL`, a
/// `COMMENT` or a `SECURITY LABEL`, which belong to the last one stated before
/// them (I107).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArchiveSection {
    None,
    PreData,
    Data,
    PostData,
}

/// Where an entry's data is (I110).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryData {
    /// It has none.
    None,
    /// It has some, and the archive does not say where: one written to a
    /// pipe, or whose dump did not finish. It lies past every entry that is
    /// placed, where no pass has walked to it
    /// (`docs/design/decisions.md`, "D307").
    Unplaced,
    /// Its data block starts this many bytes into the file.
    At(u64),
    /// It has some, and the file ends before it does, inside it or ahead of
    /// it.
    Cut,
}
