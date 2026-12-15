//! An archive's header and table of contents read off the file's first bytes
//! (`docs/design/postgres-invariants.md`, I106, I107, I110, I115), every field as
//! `pg_dump` wrote it and nothing concluded from them, which is
//! [`super::mapped`]'s.

use pgdt_core::ArchiveRefusal;
use pgdt_model::{ArchiveFormat, ArchiveMethod, ArchiveSection, ArchiveTime, ArchiveVersion};

/// What every archive opens with, ahead of its format's version (I106).
pub(super) const MAGIC: &[u8] = b"PGDMP";

/// Why the bytes held did not read whole.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Stop {
    /// They end inside the value starting at `offset`, which runs to
    /// `through`: to be read again over that many at least.
    Short { offset: u64, through: u64 },
    /// No more of them would help.
    Refused(ArchiveRefusal),
}

/// An archive's header and its entries.
#[derive(Debug)]
pub(super) struct Contents<'a> {
    pub(super) version: ArchiveVersion,
    pub(super) method: ArchiveMethod,
    pub(super) created: ArchiveTime,
    pub(super) database: Option<String>,
    pub(super) server_version: Option<String>,
    pub(super) pg_dump_version: Option<String>,
    pub(super) entries: Vec<Entry<'a>>,
    /// Just past the last entry.
    pub(super) end: u64,
}

/// One entry, in the fields something reads: its OIDs, its drop statement, its
/// access method, its `relkind` and its dependencies are passed over.
#[derive(Debug)]
pub(super) struct Entry<'a> {
    /// Where its first byte is in the file; it ends where the next starts.
    pub(super) start: u64,
    pub(super) dump_id: u32,
    pub(super) tag: String,
    pub(super) kind: String,
    pub(super) section: ArchiveSection,
    /// What creates the object, empty where nothing does, and where it is in
    /// the file.
    pub(super) defn: &'a [u8],
    pub(super) defn_at: u64,
    /// The `COPY` its data is for, and where it is in the file.
    pub(super) copy: Option<&'a [u8]>,
    pub(super) copy_at: u64,
    pub(super) schema: Option<String>,
    pub(super) tablespace: Option<String>,
    pub(super) owner: Option<String>,
    pub(super) data: DataPlace,
}

/// What an entry's last field says of its data (I110, I115).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DataPlace {
    /// It has none.
    None,
    /// It has some, and no offset was set.
    Unplaced,
    /// It starts this many bytes into the file.
    At(u64),
    /// The name of its file, in a directory's, or of its member, in a tar's.
    File(String),
}

impl<'a> Contents<'a> {
    /// The archive of `format` whose file's first bytes are `head`, its table
    /// of contents opening with its magic `base` bytes in: a tar's behind its
    /// first member's header.
    pub(super) fn read(head: &'a [u8], format: ArchiveFormat, base: usize) -> Result<Self, Stop> {
        let mut at = Reader { head, at: base + MAGIC.len() };
        let (major, minor, revision) = (at.byte()?, at.byte()?, at.byte()?);
        if major != 1 || !(14..=16).contains(&minor) || revision != 0 {
            return Err(Stop::Refused(ArchiveRefusal::Version((major, minor, revision))));
        }
        let version = ArchiveVersion { major, minor, revision };
        let widths = at.at;
        let (integer, offset) = (at.byte()?, at.byte()?);
        if (integer, offset) != (INTEGER as u8, OFFSET as u8) {
            let found = format!("integers of {integer} bytes and offsets of {offset}");
            return Err(damaged(widths, found));
        }
        let stated = at.byte()?;
        match (format, stated) {
            (ArchiveFormat::Custom, CUSTOM)
            | (ArchiveFormat::Directory | ArchiveFormat::Tar, TAR) => {}
            (ArchiveFormat::Custom, TAR) => {
                return Err(Stop::Refused(ArchiveRefusal::ContentsAlone { directory: None }));
            }
            (ArchiveFormat::Custom, other) => {
                return Err(Stop::Refused(ArchiveRefusal::Format(other)));
            }
            (ArchiveFormat::Directory | ArchiveFormat::Tar, other) => {
                let found =
                    format!("the format {other}, where a directory's or a tar's states {TAR}");
                return Err(damaged(at.at - 1, found));
            }
        }
        let method = at.method(version)?;
        let created = at.time()?;
        let (database, server_version, pg_dump_version) = (at.text()?, at.text()?, at.text()?);
        let counted = at.at;
        let count = at.integer()?;
        if count < 0 {
            return Err(damaged(counted, format!("a count of {count} entries")));
        }
        // Grown as they are read: a damaged count reserves nothing.
        let mut entries = Vec::new();
        for _ in 0..count {
            entries.push(at.entry(version, format)?);
        }
        Ok(Self {
            version,
            method,
            created,
            database,
            server_version,
            pg_dump_version,
            entries,
            end: at.at as u64,
        })
    }
}

/// The widths every archive observed states of an integer and an offset
/// (I106).
const INTEGER: usize = 4;
const OFFSET: usize = 8;
/// `archCustom` and `archTar`, the format's byte, a directory's table of
/// contents stating a tar's so that its files can be put in one (I115).
const CUSTOM: u8 = 1;
const TAR: u8 = 3;

fn damaged(at: usize, found: String) -> Stop {
    Stop::Refused(ArchiveRefusal::Damaged { offset: at as u64, found })
}

/// Text as a person reads it, in the dump's encoding, which a plain dump's
/// lines are read in too: a byte that is not UTF-8 replaced.
fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Where `head` is read to.
struct Reader<'a> {
    head: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], Stop> {
        let through = self.at.saturating_add(len);
        let Some(taken) = self.head.get(self.at..through) else {
            return Err(Stop::Short { offset: self.at as u64, through: through as u64 });
        };
        self.at = through;
        Ok(taken)
    }

    fn byte(&mut self) -> Result<u8, Stop> {
        Ok(self.take(1)?[0])
    }

    /// `WriteInt`'s: a sign, then a magnitude, least byte first.
    fn integer(&mut self) -> Result<i64, Stop> {
        let at = self.at;
        let value = self.take(1 + INTEGER)?;
        let magnitude = i64::from(u32::from_le_bytes([value[1], value[2], value[3], value[4]]));
        match value[0] {
            0 => Ok(magnitude),
            1 => Ok(-magnitude),
            sign => Err(damaged(at, format!("an integer whose sign is the byte {sign}"))),
        }
    }

    /// `WriteStr`'s: a length, -1 a null's, then that many bytes.
    fn string(&mut self) -> Result<Option<&'a [u8]>, Stop> {
        let at = self.at;
        match self.integer()? {
            -1 => Ok(None),
            len if len < 0 => Err(damaged(at, format!("a string of {len} bytes"))),
            // A `u32`'s magnitude.
            len => self.take(len as usize).map(Some),
        }
    }

    fn text(&mut self) -> Result<Option<String>, Stop> {
        Ok(self.string()?.map(lossy))
    }

    /// The method 1.15 and later name, or what 1.14's zlib level says of it.
    fn method(&mut self, version: ArchiveVersion) -> Result<ArchiveMethod, Stop> {
        let at = self.at;
        if version.minor < 15 {
            return Ok(match self.integer()? {
                0 => ArchiveMethod::None,
                _ => ArchiveMethod::Gzip,
            });
        }
        match self.byte()? {
            0 => Ok(ArchiveMethod::None),
            1 => Ok(ArchiveMethod::Gzip),
            2 => Ok(ArchiveMethod::Lz4),
            3 => Ok(ArchiveMethod::Zstd),
            other => Err(damaged(at, format!("the unknown compression method {other}"))),
        }
    }

    /// `struct tm`'s fields, its daylight-saving flag passed over.
    fn time(&mut self) -> Result<ArchiveTime, Stop> {
        let (second, minute, hour) = (self.integer()?, self.integer()?, self.integer()?);
        let (day, month, year) = (self.integer()?, self.integer()? + 1, self.integer()? + 1900);
        self.integer()?;
        Ok(ArchiveTime { year, month, day, hour, minute, second })
    }

    /// An entry's last field: an offset and its state, or a file's name.
    fn data(&mut self, dump_id: u32, format: ArchiveFormat) -> Result<DataPlace, Stop> {
        let at = self.at;
        if matches!(format, ArchiveFormat::Directory | ArchiveFormat::Tar) {
            let name = self.text()?.filter(|name| !name.is_empty());
            return Ok(name.map_or(DataPlace::None, DataPlace::File));
        }
        let state = self.byte()?;
        let offset = self.take(OFFSET)?;
        match state {
            1 => Ok(DataPlace::Unplaced),
            2 => {
                let offset = offset.iter().rev().fold(0, |sum, byte| sum << 8 | u64::from(*byte));
                Ok(DataPlace::At(offset))
            }
            3 => Ok(DataPlace::None),
            other => {
                let found =
                    format!("entry {dump_id}, its data's place in the unknown state {other}");
                Err(damaged(at, found))
            }
        }
    }

    fn entry(&mut self, version: ArchiveVersion, format: ArchiveFormat) -> Result<Entry<'a>, Stop> {
        let start = self.at;
        let dump_id = self.integer()?;
        let dump_id = u32::try_from(dump_id)
            .ok()
            .filter(|id| *id > 0)
            .ok_or_else(|| damaged(start, format!("an entry whose dump ID is {dump_id}")))?;
        // Whether it has data, which its last field says too, then its OIDs.
        self.integer()?;
        self.string()?;
        self.string()?;
        let named = self.at;
        let (tag, kind) = (self.text()?, self.text()?);
        let (Some(tag), Some(kind)) = (tag, kind) else {
            return Err(damaged(named, format!("entry {dump_id}, with no name or no kind")));
        };
        let at = self.at;
        let section = match self.integer()? {
            1 => ArchiveSection::None,
            2 => ArchiveSection::PreData,
            3 => ArchiveSection::Data,
            4 => ArchiveSection::PostData,
            other => {
                return Err(damaged(
                    at,
                    format!("entry {dump_id}, in the unknown section {other}"),
                ));
            }
        };
        let defn = self.string()?.unwrap_or_default();
        let defn_at = (self.at - defn.len()) as u64;
        // Its drop statement.
        self.string()?;
        let copy = self.string()?.filter(|copy| !copy.is_empty());
        let copy_at = (self.at - copy.map_or(0, <[u8]>::len)) as u64;
        let (schema, tablespace) = (self.text()?, self.text()?);
        // Its access method, its relation's kind from 1.16, its owner, and
        // whether it has OIDs, which no supported major writes.
        self.string()?;
        if version.minor >= 16 {
            self.integer()?;
        }
        let owner = self.text()?;
        self.string()?;
        // Its dependencies, to a null.
        while self.string()?.is_some() {}
        let data = self.data(dump_id, format)?;
        let stated = |field: Option<String>| field.filter(|field| !field.is_empty());
        Ok(Entry {
            start: start as u64,
            dump_id,
            tag,
            kind,
            section,
            defn,
            defn_at,
            copy,
            copy_at,
            schema: stated(schema),
            tablespace: stated(tablespace),
            owner: stated(owner),
            data,
        })
    }
}
