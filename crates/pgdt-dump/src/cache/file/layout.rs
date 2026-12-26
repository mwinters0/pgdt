//! The bytes a cache's two files are laid out in: the header the cache's file
//! opens with, the trailer it ends with once its head is inside it, and the
//! prefix of the journal beside it while no parse has finished
//! (`docs/design/decisions.md`, "D114", "D318").
//!
//! - **The cache's file**: the header ([`HEADER_LEN`] bytes), each checkpoint's
//!   window in its stored form, in the order they were placed, and once
//!   finished the head and its trailer, which end the file.
//! - **The head**: the encoded [`CacheFile`](super::CacheFile) and a CRC-32
//!   taken over its [`Version`] and it.
//! - **The journal**, at [`head_path`]: [`HEAD_MAGIC`], the format's version,
//!   the [`Version`] its frames go over, then they
//!   ([`journal`](super::journal)).
//!
//! Every number is little-endian.

use std::ffi::OsString;
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

use pgdt_core::Unusable;
use pgdt_model::CACHE_FORMAT_VERSION;

/// The bytes every cache file opens with, ahead of [`CACHE_FORMAT_VERSION`] as
/// a little-endian `u32`. **Both are read before anything else, and neither is
/// ever reshaped**, so any build tells a file that is not a pgdt cache
/// ([`Unusable::NotACache`]) from another build's
/// ([`Unusable::UnsupportedVersion`]) — the difference between a file no scan
/// may overwrite and one `--overwrite-unusable-cache` may
/// ([`CacheMode::with_overwrite_unusable`](crate::cache::CacheMode::with_overwrite_unusable)).
pub const CACHE_MAGIC: [u8; 8] = *b"pgdtcach";
/// The bytes a journal opens with, then the version as a cache has it.
const HEAD_MAGIC: [u8; 8] = *b"pgdthead";
/// The bytes a finished cache's file ends with.
const TRAILER_MAGIC: [u8; 8] = *b"pgdtdone";

/// The magic, the format's version, the cache's id and where its map is.
pub(super) const HEADER_LEN: u64 = 8 + 4 + 8 + 1;
/// Where in the header its last byte, [`HeadAt`], is.
const HEAD_AT: u64 = HEADER_LEN - 1;
/// The magic, the format's version, and the [`Version`] its frames go over.
pub(super) const PREFIX_LEN: u64 = 8 + 4 + Version::LEN as u64;
/// The head's [`Version`], its length, the CRC-32 of both, and the magic.
pub(super) const TRAILER_LEN: u64 = Version::LEN as u64 + 8 + 4 + 8;
/// The bytes of the CRC-32 a head ends with.
pub(super) const CRC_LEN: u64 = 4;

/// The file a cache's map is in while no parse has finished it, its journal:
/// the cache's own name and `.head`.
pub(in crate::cache) fn head_path(cache: &Path) -> PathBuf {
    let mut name: OsString = cache.file_name().map(ToOwned::to_owned).unwrap_or_default();
    name.push(".head");
    cache.with_file_name(name)
}

/// Which map of which cache: the id its file was begun with, and how many
/// saves it had had. Of a head inside and a journal beside, the later is the
/// cache's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::cache) struct Version {
    pub id: u64,
    pub save: u64,
}

impl Version {
    const LEN: usize = 16;

    pub(super) fn bytes(self) -> [u8; Self::LEN] {
        let mut bytes = [0; Self::LEN];
        bytes[..8].copy_from_slice(&self.id.to_le_bytes());
        bytes[8..].copy_from_slice(&self.save.to_le_bytes());
        bytes
    }

    fn read(bytes: &[u8]) -> Version {
        Version { id: u64_at(bytes, 0), save: u64_at(bytes, 8) }
    }
}

/// Where a cache's map was last put: **what tells, of a cache's file with no
/// map to be found, a finished one cut short from one whose journal is gone**.
/// Written after each move, so it is behind the files where a run was killed
/// between, and read only where neither holds one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum HeadAt {
    Beside = 1,
    Inside = 2,
}

/// What a cache's file opens with.
#[derive(Debug, Clone, Copy)]
pub(super) struct Header {
    pub id: u64,
    pub head: HeadAt,
}

impl Header {
    /// The header of `file`, or why the file is no cache of this build's.
    pub(super) fn read(file: &File) -> std::io::Result<Result<Header, Unusable>> {
        let mut bytes = [0; HEADER_LEN as usize];
        let read = read_up_to(file, &mut bytes, 0)?;
        if let Err(why) = opening(&bytes[..read], CACHE_MAGIC) {
            return Ok(Err(why.unwrap_or(Unusable::NotACache)));
        }
        let head = match bytes[HEAD_AT as usize] {
            _ if read < bytes.len() => return Ok(Err(Unusable::Unreadable)),
            1 => HeadAt::Beside,
            2 => HeadAt::Inside,
            _ => return Ok(Err(Unusable::Unreadable)),
        };
        Ok(Ok(Header { id: u64_at(&bytes, 12), head }))
    }

    /// Begin `file` with this header.
    pub(super) fn write(self, file: &File) -> std::io::Result<()> {
        let mut bytes = [0; HEADER_LEN as usize];
        bytes[..12].copy_from_slice(&magic_and_version(CACHE_MAGIC));
        bytes[12..20].copy_from_slice(&self.id.to_le_bytes());
        bytes[HEAD_AT as usize] = self.head as u8;
        file.write_all_at(&bytes, 0)
    }

    /// Say in `file`'s header that its map is now `at`.
    pub(super) fn moved(file: &File, at: HeadAt) -> std::io::Result<()> {
        file.write_all_at(&[at as u8], HEAD_AT)
    }
}

/// What a finished cache's file ends with.
#[derive(Debug, Clone, Copy)]
pub(super) struct Trailer {
    pub version: Version,
    /// Where the head begins.
    pub at: u64,
    /// The head's length, its CRC-32 included.
    pub len: u64,
}

impl Trailer {
    /// The trailer `file`, `file_len` bytes long, ends with, if it does: none
    /// where the file ends otherwise, cut short or run on past one.
    pub(super) fn read(file: &File, file_len: u64) -> std::io::Result<Option<Trailer>> {
        let Some(begins) = file_len.checked_sub(TRAILER_LEN).filter(|&at| at >= HEADER_LEN) else {
            return Ok(None);
        };
        let mut bytes = [0; TRAILER_LEN as usize];
        let read = read_up_to(file, &mut bytes, begins)?;
        let (stated, magic) = bytes.split_at(28);
        let (stated, crc) = stated.split_at(24);
        if read < bytes.len()
            || magic != TRAILER_MAGIC
            || crc != crc32fast::hash(stated).to_le_bytes()
        {
            return Ok(None);
        }
        let (version, len) = (Version::read(stated), u64_at(stated, 16));
        let at = begins.checked_sub(len).filter(|&at| at >= HEADER_LEN);
        Ok(at.map(|at| Trailer { version, at, len }))
    }

    /// The trailer of a head `len` bytes long.
    pub(super) fn bytes(version: Version, len: u64) -> [u8; TRAILER_LEN as usize] {
        let mut bytes = [0; TRAILER_LEN as usize];
        bytes[..16].copy_from_slice(&version.bytes());
        bytes[16..24].copy_from_slice(&len.to_le_bytes());
        let crc = crc32fast::hash(&bytes[..24]);
        bytes[24..28].copy_from_slice(&crc.to_le_bytes());
        bytes[28..].copy_from_slice(&TRAILER_MAGIC);
        bytes
    }
}

/// What a journal opens with, its frames going over the map `version`, or over
/// none, its save 0.
pub(super) fn prefix(version: Version) -> [u8; PREFIX_LEN as usize] {
    let mut bytes = [0; PREFIX_LEN as usize];
    bytes[..12].copy_from_slice(&magic_and_version(HEAD_MAGIC));
    bytes[12..].copy_from_slice(&version.bytes());
    bytes
}

/// The version the journal `file`'s frames go over: `Ok(None)` where it
/// names no cache of this build's, being another build's or cut short past
/// its magic, and [`Unusable::NotAHead`] where it does not open with that.
pub(super) fn read_prefix(file: &File) -> std::io::Result<Result<Option<Version>, Unusable>> {
    let mut bytes = [0; PREFIX_LEN as usize];
    let read = read_up_to(file, &mut bytes, 0)?;
    Ok(match opening(&bytes[..read], HEAD_MAGIC) {
        Err(None) => Err(Unusable::NotAHead),
        Err(Some(_)) => Ok(None),
        Ok(()) => Ok((read == bytes.len()).then(|| Version::read(&bytes[12..]))),
    })
}

fn magic_and_version(magic: [u8; 8]) -> [u8; 12] {
    let mut bytes = [0; 12];
    bytes[..8].copy_from_slice(&magic);
    bytes[8..].copy_from_slice(&CACHE_FORMAT_VERSION.to_le_bytes());
    bytes
}

/// Whether `bytes` open with `magic` and this build's version: `Err(None)`
/// where the magic is another.
fn opening(bytes: &[u8], magic: [u8; 8]) -> Result<(), Option<Unusable>> {
    let Some(version) = bytes.strip_prefix(&magic) else { return Err(None) };
    let Some(version) = version.first_chunk::<4>() else { return Err(Some(Unusable::Unreadable)) };
    let found = u32::from_le_bytes(*version);
    match found == CACHE_FORMAT_VERSION {
        true => Ok(()),
        false => Err(Some(Unusable::UnsupportedVersion { found })),
    }
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("eight bytes"))
}

/// Fill `buf` from `file` at `at`, answering how much of it the file held.
fn read_up_to(file: &File, buf: &mut [u8], at: u64) -> std::io::Result<usize> {
    let mut read = 0;
    while read < buf.len() {
        match file.read_at(&mut buf[read..], at + read as u64) {
            Ok(0) => break,
            Ok(n) => read += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(read)
}

/// `file` from `at` on, written and read in order, its cursor left alone: the
/// descriptor is shared with whatever else holds the file open.
pub(super) struct Upon<'a> {
    pub file: &'a File,
    pub at: u64,
}

impl std::io::Write for Upon<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let written = self.file.write_at(buf, self.at)?;
        self.at += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl std::io::Read for Upon<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let read = self.file.read_at(buf, self.at)?;
        self.at += read as u64;
        Ok(read)
    }
}
