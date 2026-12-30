//! A `pg_dump` archive as the cache persists it beside its map: what
//! its header states that no span holds, and its table of contents' entries
//! (`docs/design/decisions.md`, "D303"). What reads an archive's bytes into
//! these is `pgdt_dump`'s `archive`.

use std::sync::Arc;

use pgdt_core::{ChunkPlace, EntryName};
use serde::{Deserialize, Serialize};

/// **What an archive states beside its spans** ([`crate::DumpIndex::archive`]).
/// Its database and the versions it was dumped under are the schema's
/// ([`crate::DatabaseMetadata`]), as a plain dump's are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Archive {
    pub format: ArchiveFormat,
    pub version: ArchiveVersion,
    /// What its header states its entries are compressed by. Nothing is decoded
    /// under it, each entry stating its own ([`ArchiveEntry::method`]).
    pub method: ArchiveMethod,
    pub created: ArchiveTime,
    /// Every entry of its table of contents, in that table's order, which is
    /// their data's: an entry's index is its [`EntryName::place`].
    pub entries: Vec<ArchiveEntry>,
}

/// How an archive holds its entries' data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArchiveFormat {
    /// One file, each entry's data a run of chunks in it (I109).
    Custom,
    /// A directory, each entry's data a file of its own (I116). **Its map lays
    /// its files end to end**, `toc.dat` first, then each entry's in the table
    /// of contents' order, so an offset in the map is nowhere in any file but
    /// through the entry's own start ([`EntryData::At`])
    /// (`docs/design/decisions.md`, "D309").
    Directory,
    /// One file, a tar: `toc.dat` its first member and each entry's data a
    /// member after it (I119), whose place it never states, so each is found
    /// as a read needs it (`docs/design/decisions.md`, "D307", "D314").
    Tar,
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
    /// `None` exactly where it has none ([`EntryData::None`]) or its file is not
    /// there ([`EntryFile::found`]) (`docs/design/decisions.md`, "D308").
    pub method: Option<ArchiveMethod>,
    pub data: EntryData,
    /// **Where a read enters its data, a custom archive's**: a chunk at
    /// or a little ahead of where each parcel past its compressed stream's first
    /// begins, one where several share it and none for some a run of skippable
    /// frames leads, or of data not
    /// compressed one every checkpoint's spacing, in order, and
    /// last the length of 0 ending them, whose offset is their data's length.
    /// Empty until a read has met its end, and in an archive of another format
    /// (`docs/design/decisions.md`, "D334", "D335").
    pub places: Arc<[ChunkPlace]>,
    /// The file holding its data, in a directory archive alone; a large-object
    /// entry's is its listing.
    pub file: Option<EntryFile>,
}

/// An entry's file in a directory archive, found as `pg_restore` finds it
/// (I118).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryFile {
    /// The name looked for: the one the entry states, or a listing's own where
    /// the entry states another (I117).
    pub stated: String,
    /// The name it was found under, `stated` or that with a compression's
    /// suffix; `None` where it was under none.
    pub found: Option<String>,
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
    /// It has some, and the archive does not say where: a tar, or a custom one
    /// written to a pipe, whose dump did not finish, or that v19 dumped with
    /// `--binary-upgrade --no-data` (I110). It lies past every entry that is
    /// placed, where no pass has walked to it
    /// (`docs/design/decisions.md`, "D307").
    Unplaced,
    /// Its data block starts this many bytes into the file, or, in a directory,
    /// its file does into the files laid end to end ([`ArchiveFormat::Directory`]);
    /// in a tar, where the last entry's data ends, its member's header at the
    /// next block past it, and a large-object entry's where the first's is
    /// where the tar is whole ([`ArchiveFormat::Tar`]).
    At(u64),
    /// It has some, and the file ends before it does, inside it or ahead of
    /// it; or in a directory its own file is not whole: not there, short of
    /// its rows' end or its compressed stream's, or a listing naming a large
    /// object whose file is not there.
    Cut,
}
