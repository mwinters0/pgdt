//! **A `--format=tar` archive's members**, as `pg_restore` reads them
//! (`docs/design/postgres-invariants.md`, I119, I120): a header read
//! ([`TarBlock::of`]), the hop from header to header to an entry's member
//! ([`Hop`]), each entry read through its member ([`MemberSource`]), and where
//! a walk finds one ends ([`member_end`]) (`docs/design/decisions.md`, "D314").

use std::sync::Arc;

use pgdt_core::{ArchiveRefusal, EntryName, Error, Result};
use tokio_util::sync::CancellationToken;

use super::{BlockingRead, ByteRangeSource};

mod member;

pub use self::member::MemberSource;

/// A tar's block: a header is one, and a member's data is padded to a whole
/// number of them.
pub const TAR_BLOCK: usize = 512;

/// The fields of a header something reads, at their offsets (`src/port/tar.c`).
const NAME: std::ops::Range<usize> = 0..100;
const SIZE: std::ops::Range<usize> = 124..136;
const CHECKSUM: std::ops::Range<usize> = 148..156;
const MAGIC: usize = 257;

/// What a block read where a header is looked for is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TarBlock {
    /// A header whose checksum holds: a member named `name`, its data `size`
    /// bytes long behind it. `ustar` is whether it states one of the magics
    /// `pg_restore` takes a file for a tar by.
    Member { name: String, size: u64, ustar: bool },
    /// Every byte zero, as two of them end a tar, and as `pg_restore` passes
    /// over anywhere.
    Zeros,
    /// Neither.
    Damaged,
}

impl TarBlock {
    /// What `block`, a whole block, is: `isValidTarHeader`'s and
    /// `_tarGetHeader`'s reading of it.
    pub fn of(block: &[u8; TAR_BLOCK]) -> Self {
        if block.iter().all(|byte| *byte == 0) {
            return Self::Zeros;
        }
        if number(&block[CHECKSUM]) != checksum(block) {
            return Self::Damaged;
        }
        let name = &block[NAME];
        let name = &name[..name.iter().position(|byte| *byte == 0).unwrap_or(name.len())];
        let magic = &block[MAGIC..MAGIC + 8];
        let ustar = magic[..6] == *b"ustar\0" && magic[6..] == *b"00"
            || magic == b"ustar  \0"
            || magic == b"ustar00\0";
        let name = String::from_utf8_lossy(name).into_owned();
        Self::Member { name, size: number(&block[SIZE]), ustar }
    }

    /// What the first bytes of a file are, where they hold a block.
    pub fn leading(bytes: &[u8]) -> Option<Self> {
        bytes.first_chunk::<TAR_BLOCK>().map(Self::of)
    }
}

/// `read_tar_number`'s: base 256 where the first byte is 0x80, the rest most
/// significant first; else octal digits up to the first that is none.
fn number(field: &[u8]) -> u64 {
    match field.split_first() {
        Some((0x80, rest)) => rest.iter().fold(0, |sum, byte| sum << 8 | u64::from(*byte)),
        _ => {
            let digits = field.iter().take_while(|byte| (b'0'..=b'7').contains(byte));
            digits.fold(0, |sum, digit| sum << 3 | u64::from(digit - b'0'))
        }
    }
}

/// `tarChecksum`'s: every byte's sum, the checksum's own counted as spaces.
fn checksum(block: &[u8; TAR_BLOCK]) -> u64 {
    let outside = block.iter().enumerate().filter(|(at, _)| !CHECKSUM.contains(at));
    let sum: u64 = outside.map(|(_, byte)| u64::from(*byte)).sum();
    sum + 8 * u64::from(b' ')
}

/// **Where an entry's member is**: its data's first byte and how long it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Member {
    pub(crate) data: u64,
    pub(crate) size: u64,
}

impl Member {
    /// The byte just past its data, where the next member's header follows
    /// the padding.
    pub(crate) fn end(&self) -> u64 {
        self.data + self.size
    }
}

/// What an entry's member is found as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sought {
    /// A table's rows, the member `<dumpId>.dat` (I119).
    Rows,
    /// Large objects: a member an object, each named `blob_…`, then the
    /// listing, the first after them named otherwise (I117), what an entry's
    /// data ends with.
    Objects { met: bool },
}

/// **The hop from header to header to the member of the entry `name`**, from
/// `at`, where the last one's data ended: the next header is at the next
/// multiple of a block, a member named otherwise is passed over and a block
/// of zeros passed as `pg_restore` passes it (`_tarPositionTo`, I120). Handed
/// each block as it asks for it ([`Self::next`], [`Self::take`]), whichever
/// way the file is read.
pub(crate) struct Hop {
    name: Arc<EntryName>,
    sought: Sought,
    at: u64,
}

impl Hop {
    pub(crate) fn from(at: u64, name: &Arc<EntryName>) -> Self {
        let sought = match name.table {
            Some(_) => Sought::Rows,
            None => Sought::Objects { met: false },
        };
        Self { name: Arc::clone(name), sought, at }
    }

    /// Where the next header is.
    pub(crate) fn next(&self) -> u64 {
        self.at.next_multiple_of(TAR_BLOCK as u64)
    }

    /// `read`, the file's bytes at [`Self::next`], fewer than a block only
    /// where it ends: the entry's member where it is that, `None` where the
    /// hop goes on.
    pub(crate) fn take(&mut self, read: &[u8]) -> Result<Option<Member>> {
        let at = self.next();
        let Some(block) = read.first_chunk::<TAR_BLOCK>() else {
            // The file ends ahead of the member, or inside its header; or the
            // member lies behind, in a tar made again out of order, which is
            // not looked for and `pg_restore` refuses too (I120).
            return Err(Error::ArchiveRefused(ArchiveRefusal::EntryCut(Arc::clone(&self.name))));
        };
        let (name, size) = match TarBlock::of(block) {
            TarBlock::Member { name, size, .. } => (name, size),
            TarBlock::Zeros => {
                self.at = at + TAR_BLOCK as u64;
                return Ok(None);
            }
            TarBlock::Damaged => {
                let (dump_id, offset) = (self.name.dump_id, at);
                let found = "a tar header whose checksum does not hold".to_owned();
                return Err(Error::ArchiveRefused(ArchiveRefusal::EntryDamaged {
                    dump_id,
                    offset,
                    found,
                }));
            }
        };
        let member = Member { data: at + TAR_BLOCK as u64, size };
        self.at = member.end();
        match &mut self.sought {
            Sought::Rows if name == format!("{}.dat", self.name.dump_id) => Ok(Some(member)),
            Sought::Rows => Ok(None),
            Sought::Objects { met } if name.starts_with("blob_") => {
                *met = true;
                Ok(None)
            }
            Sought::Objects { met: true } => Ok(Some(member)),
            Sought::Objects { met: false } => Ok(None),
        }
    }

    /// Hopped through `file`, read on the thread that calls it.
    pub(crate) fn blocking(mut self, file: &dyn BlockingRead) -> Result<Member> {
        loop {
            if let Some(member) = self.take(&file.read_at_most(self.next(), TAR_BLOCK)?)? {
                return Ok(member);
            }
        }
    }

    /// Hopped through `file`; `None` is `cancel` stopping it, polled a header.
    pub(crate) async fn awaiting(
        mut self,
        file: &dyn ByteRangeSource,
        cancel: Option<&CancellationToken>,
    ) -> Result<Option<Member>> {
        loop {
            if cancel.is_some_and(CancellationToken::is_cancelled) {
                return Ok(None);
            }
            if let Some(member) = self.take(&file.read_at_most(self.next(), TAR_BLOCK).await?)? {
                return Ok(Some(member));
            }
        }
    }
}

/// **Where the data of the entry `name` ends in the tar `file` reads**, its
/// data starting at or after `start`, where the last entry's ended: the byte
/// just past its member, or of large objects past their listing. Hopped to
/// from header to header, nothing of a member read but its last byte, which
/// says the file holds it. `None` is `cancel` stopping it; a file ending
/// first is [`ArchiveRefusal::EntryCut`].
pub async fn member_end(
    file: &dyn ByteRangeSource,
    start: u64,
    name: &Arc<EntryName>,
    cancel: &CancellationToken,
) -> Result<Option<u64>> {
    let Some(member) = Hop::from(start, name).awaiting(file, Some(cancel)).await? else {
        return Ok(None);
    };
    if member.size > 0 && file.read_at_most(member.end() - 1, 1).await?.is_empty() {
        return Err(Error::ArchiveRefused(ArchiveRefusal::EntryCut(Arc::clone(name))));
    }
    Ok(Some(member.end()))
}

/// **Whether the tar `file` reads ends in its two blocks of zeros**, as one
/// `pg_dump` finished does (I119): what says its large objects are whole
/// without a hop over them. One whose length is not known does not, and one
/// cut inside an object passes only where the two blocks ahead of the cut are
/// zeros of the object's own.
pub async fn tar_ends_whole(file: &dyn ByteRangeSource) -> Result<bool> {
    let Some(size) = file.extent().await?.exact() else { return Ok(false) };
    let Some(from) = size.checked_sub(2 * TAR_BLOCK as u64) else { return Ok(false) };
    let last = file.read_at_most(from, 2 * TAR_BLOCK).await?;
    Ok(last.len() == 2 * TAR_BLOCK && last.iter().all(|byte| *byte == 0))
}

#[cfg(test)]
mod tests;
