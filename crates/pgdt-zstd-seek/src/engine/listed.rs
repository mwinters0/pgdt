//! A decode held to a seek table's entries, each frame to its own: where it
//! begins, its compressed and plaintext lengths, and its checksum where the
//! table carries one — a pallet read from a seek table's (`docs/design/decisions.md`,
//! "D290"), and a forward pass told its file's table ("D292").
//!
//! A skippable frame past the entries is the seek table itself, which the
//! file's last pallet and a pass read through; a zstd frame there is one the
//! table does not list. **A pass is not resting on the table**, so where it
//! finds an entry's place or lengths contradicted it sets the table aside
//! rather than failing ([`Listed::sets_aside`]); a frame failing its listed
//! checksum fails either.

use std::hash::Hasher;

use twox_hash::XxHash64;

use crate::entries::{self, Entry};
use crate::error::{Error, Result};

/// The entries a pallet's frames are held to, and how far the decode has got.
pub(super) struct Listed {
    entries: Vec<Entry>,
    /// The entry the next frame is held to.
    next: usize,
    /// Where that frame begins.
    at: u64,
    /// The XXH64 of the open frame's plaintext, where its entry lists one.
    hash: Option<XxHash64>,
    /// Whether a frame held to its entry is open: a pass resumed inside a
    /// frame begins with none, that frame's entry not among those held.
    open: bool,
    /// Whether a contradiction sets the table aside, as a pass's does,
    /// rather than failing the decode.
    sets_aside: bool,
}

impl Listed {
    /// The entries `window` holds, the first frame's at compressed `offset`,
    /// a contradiction failing the decode where not `sets_aside`.
    pub(super) fn new(window: &[u8], checksums: bool, offset: u64, sets_aside: bool) -> Listed {
        Listed {
            entries: entries::parse(window, checksums).collect(),
            next: 0,
            at: offset,
            hash: None,
            open: false,
            sets_aside,
        }
    }

    /// Whether a contradiction of an entry's place or lengths
    /// ([`Error::IndexMismatch`]) sets the table aside rather than failing.
    pub(super) fn sets_aside(&self) -> bool {
        self.sets_aside
    }

    /// Whether every listed frame has been read.
    pub(super) fn is_done(&self) -> bool {
        self.next == self.entries.len()
    }

    /// A skippable frame `len` long begins at `at`, `plaintext` the decode's
    /// position.
    pub(super) fn skippable(&mut self, at: u64, len: u64, plaintext: u64) -> Result<()> {
        if self.is_done() {
            return Ok(());
        }
        let entry = self.entry(at, plaintext)?;
        if entry.compressed != len || entry.plaintext != 0 {
            return Err(mismatch(plaintext, "a skippable frame its seek table lists otherwise"));
        }
        if let Some(stored) = entry.checksum {
            let computed = entries::checksum(XxHash64::with_seed(0).finish());
            if computed != stored {
                return Err(Error::FrameCheck { offset: at, stored, computed });
            }
        }
        self.advance(len);
        Ok(())
    }

    /// A zstd frame's header was read, the frame beginning at `at`.
    pub(super) fn frame(&mut self, at: u64, plaintext: u64) -> Result<()> {
        if self.is_done() {
            return Err(mismatch(plaintext, "a frame its seek table does not list"));
        }
        let entry = self.entry(at, plaintext)?;
        self.hash = entry.checksum.map(|_| XxHash64::with_seed(0));
        self.open = true;
        Ok(())
    }

    /// The open frame decoded `plaintext`.
    pub(super) fn update(&mut self, plaintext: &[u8]) {
        if let Some(hash) = &mut self.hash {
            hash.write(plaintext);
        }
    }

    /// The open frame ended at compressed `end`, `decoded` bytes of
    /// plaintext long, the decode at `plaintext`; nothing, for a frame a pass
    /// was resumed inside, which no entry was held to.
    pub(super) fn frame_ends(&mut self, end: u64, decoded: u64, plaintext: u64) -> Result<()> {
        if !std::mem::take(&mut self.open) {
            return Ok(());
        }
        let entry = self.entries[self.next];
        if end - self.at != entry.compressed || decoded != entry.plaintext {
            return Err(mismatch(plaintext, "a frame of other lengths than its seek table lists"));
        }
        if let (Some(stored), Some(hash)) = (entry.checksum, self.hash.take()) {
            let computed = entries::checksum(hash.finish());
            if computed != stored {
                return Err(Error::FrameCheck { offset: self.at, stored, computed });
            }
        }
        self.advance(entry.compressed);
        Ok(())
    }

    /// The next entry, its frame found where the table puts it.
    fn entry(&self, at: u64, plaintext: u64) -> Result<Entry> {
        if at != self.at {
            return Err(mismatch(plaintext, "a frame elsewhere than its seek table puts it"));
        }
        Ok(self.entries[self.next])
    }

    fn advance(&mut self, len: u64) {
        self.next += 1;
        self.at += len;
    }
}

fn mismatch(plaintext: u64, reason: &'static str) -> Error {
    Error::IndexMismatch { plaintext, reason }
}
