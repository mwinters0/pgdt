//! The journal's end: frames appended a save at a time ([`Journal::save`]).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::FileExt;
use std::path::Path;

use bincode::error::EncodeError;
use serde::Serialize;

use super::{FRAME_HEAD, Kind, frame_crc};
use crate::cache::file::layout::{PREFIX_LEN, Version, prefix};

/// How much of a save is held before it is written: most saves whole, and a
/// block's record no more than this of it at a time
/// (`docs/design/decisions.md`, "D78").
const BUFFER: usize = 64 * 1024;

/// What a frame states of its payload's length until all of it is written:
/// past any file's end, so a kill there leaves a frame cut short.
const UNWRITTEN: u64 = u64::MAX;

/// **A journal being appended to**, by the one owner of its end
/// ([`CacheStore`](super::super::CacheStore)).
pub(in crate::cache::file) struct Journal {
    file: File,
    /// The save whose head inside the cache's file its frames go over, or 0.
    pub base: u64,
    /// Whether it holds that head itself.
    pub holds_base: bool,
    /// Where its last whole save ends, and the next begins.
    end: u64,
    /// The CRC-32 of the frame ending there.
    crc: u32,
}

impl Journal {
    /// A journal made at `at`, where there is no file: the cache `id`'s, over
    /// the head of its save `base` inside its file, or over none, 0.
    pub(in crate::cache::file) fn made(at: &Path, id: u64, base: u64) -> std::io::Result<Journal> {
        let file = OpenOptions::new().read(true).write(true).create_new(true).open(at)?;
        let opening = prefix(Version { id, save: base });
        file.write_all_at(&opening, 0)?;
        Ok(Journal { file, base, holds_base: false, end: PREFIX_LEN, crc: opening_crc(&opening) })
    }

    /// The journal at `at`, written on from `end`, where `crc` is the last
    /// frame's.
    pub(in crate::cache::file) fn over(
        at: &Path,
        (base, holds_base): (u64, bool),
        (end, crc): (u64, u32),
    ) -> std::io::Result<Journal> {
        let file = OpenOptions::new().read(true).write(true).open(at)?;
        Ok(Journal { file, base, holds_base, end, crc })
    }

    pub(in crate::cache::file) fn file(&self) -> &File {
        &self.file
    }

    /// **Append one save**: the frames `write` writes, counted only once every
    /// one is in the file. What lies past the last save is a killed run's or a
    /// failed save's part, cut off first, so nothing of it is read after
    /// these.
    pub(in crate::cache::file) fn save(
        &mut self,
        write: impl FnOnce(&mut Frames<'_>) -> Result<(), Encoding>,
    ) -> Result<(), Encoding> {
        if self.file.metadata()?.len() != self.end {
            self.file.set_len(self.end)?;
        }
        let mut to =
            Frames { file: &self.file, at: self.end, held: Vec::with_capacity(512), crc: self.crc };
        write(&mut to)?;
        to.put()?;
        (self.end, self.crc) = (to.at, to.crc);
        Ok(())
    }

    /// Append the head its frames go over, `head`'s bytes.
    pub(in crate::cache::file) fn take_base(
        &mut self,
        head: &mut impl std::io::Read,
    ) -> Result<(), Encoding> {
        self.save(|to| to.frame(Kind::Base, |to| Ok(std::io::copy(head, to).map(drop)?)))?;
        self.holds_base = true;
        Ok(())
    }
}

/// The CRC-32 the first frame's is taken over.
pub(super) fn opening_crc(opening: &[u8]) -> u32 {
    crc32fast::hash(opening)
}

/// The frames of one save, going to the journal's end.
pub(in crate::cache::file) struct Frames<'a> {
    file: &'a File,
    /// Where what is held goes.
    at: u64,
    held: Vec<u8>,
    /// The last frame's CRC-32.
    crc: u32,
}

impl Frames<'_> {
    /// A frame of `kind` holding `value`.
    pub(super) fn of(&mut self, kind: Kind, value: &impl Serialize) -> Result<(), Encoding> {
        self.frame(kind, |to| encode(to, value))
    }

    /// A frame of `kind`, its payload what `write` writes. Its length is stated
    /// once that has passed, the payload being held whole nowhere.
    pub(super) fn frame(
        &mut self,
        kind: Kind,
        write: impl FnOnce(&mut Payload<'_, '_>) -> Result<(), Encoding>,
    ) -> Result<(), Encoding> {
        let begins = self.at + self.held.len() as u64;
        self.held.push(kind as u8);
        self.held.extend_from_slice(&UNWRITTEN.to_le_bytes());
        let mut payload = Payload { crc: frame_crc(self.crc, kind as u8), to: self, len: 0 };
        write(&mut payload)?;
        let Payload { mut crc, len, .. } = payload;
        let stated = len.to_le_bytes();
        crc.update(&stated);
        self.crc = crc.finalize();
        self.held.extend_from_slice(&self.crc.to_le_bytes());
        let len_at = begins + FRAME_HEAD - 8;
        match len_at.checked_sub(self.at) {
            Some(held) => self.held[held as usize..][..8].copy_from_slice(&stated),
            // Written already, the frame's first bytes going as one.
            None => self.file.write_all_at(&stated, len_at)?,
        }
        Ok(())
    }

    /// Write what is held.
    fn put(&mut self) -> std::io::Result<()> {
        self.file.write_all_at(&self.held, self.at)?;
        self.at += self.held.len() as u64;
        self.held.clear();
        Ok(())
    }
}

/// A frame's payload as it is written.
pub(super) struct Payload<'a, 'f> {
    to: &'a mut Frames<'f>,
    crc: crc32fast::Hasher,
    len: u64,
}

impl Write for Payload<'_, '_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let buf = &buf[..buf.len().min(BUFFER)];
        self.crc.update(buf);
        self.len += buf.len() as u64;
        self.to.held.extend_from_slice(buf);
        if self.to.held.len() >= BUFFER {
            self.to.put()?;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Why a save was not written whole.
pub(in crate::cache::file) enum Encoding {
    Io(std::io::Error),
    Encoder(EncodeError),
}

impl From<std::io::Error> for Encoding {
    fn from(cause: std::io::Error) -> Self {
        Self::Io(cause)
    }
}

/// Encode `value` to `to`.
pub(in crate::cache::file) fn encode(
    to: &mut impl Write,
    value: &impl Serialize,
) -> Result<(), Encoding> {
    match bincode::serde::encode_into_std_write(value, to, bincode::config::standard()) {
        Ok(_) => Ok(()),
        Err(EncodeError::Io { inner, .. }) => Err(Encoding::Io(inner)),
        Err(other) => Err(Encoding::Encoder(other)),
    }
}
