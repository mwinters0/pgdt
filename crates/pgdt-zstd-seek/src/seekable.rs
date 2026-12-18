//! The seekable format: a zstd file whose last frame is a skippable one
//! listing every frame before it, so its index is read rather than decoded.
//!
//! **The seek table** (`contrib/seekable_format` in zstd's repository) is a
//! skippable frame of magic `0x184D2A5E` holding one entry per frame from the
//! file's start — its compressed length, its plaintext length, and where the
//! table says so the low 32 bits of its plaintext's XXH64 — then a footer of
//! nine bytes: the entry count, a descriptor byte and the magic `0x8F92EAB1`,
//! the file's last bytes. An entry may list a skippable frame, its plaintext
//! empty (`docs/design/runtime-invariants.md`, "RT35").
//!
//! **Read in three steps, none of which reads a file**: [`Footer::read`] from
//! the last [`FOOTER_LEN`] bytes, which says whether the file is seekable and
//! where its table lies; [`SeekTable::read`] from those bytes, which says
//! where each frame begins; and [`SeekTable::index`] from each frame's first
//! bytes, [`SeekTable::head`]'s, which a decode's charge needs: the windows
//! the frames declare (`docs/design/decisions.md`, "D287", "D290").
//!
//! **Frames coalesce into pallets** at the caller's spacing, a pallet beginning
//! at the first frame's start at or after each multiple of it — at the
//! skippable frames before that frame, as a pass's does. No window widens
//! that spacing, as it does a pass's checkpoints ([`spacing`](crate::spacing)): a pallet begins at
//! a frame and stores no history (`docs/design/decisions.md`, "D290"). A pass
//! begins one at the first block boundary instead, so the two place the same
//! checkpoints only where each multiple falls on a frame's start, or inside a
//! frame's last block, and no window widens the pass's; and a frame is a pallet's least, so one wider than
//! the spacing is a pallet wider than it. A pallet's window is its entries as the
//! table holds them, read back from [`SeekTable::window`], and a decode holds
//! each frame to its entry: a table a decode contradicts is refused, never
//! re-walked.
//!
//! **A pass may be held to a table too** ([`Forward::check_against`]), where
//! its file is read by a pass rather than indexed from the table: each frame
//! checked against its entry's checksum as it ends, a table whose places or
//! lengths the pass contradicts set aside rather than refused.
//!
//! [`Forward::check_against`]: crate::Forward::check_against

use std::num::NonZeroU64;
use std::ops::Range;

use crate::entries::{self, entry_len};
use crate::error::{Error, Result};
use crate::frame::{Descriptor, HEADER_MAX, Magic, Spacing, mark_after};
use crate::index::{Checkpoint, End, Index, ParcelStart, Start};

/// The magic a seekable file's last four bytes hold.
pub const SEEKABLE_MAGIC: u32 = 0x8F92_EAB1;

/// The seek table's footer: the entry count, the descriptor and
/// [`SEEKABLE_MAGIC`].
pub const FOOTER_LEN: usize = 9;

/// The skippable magic the seek table's frame begins with.
const TABLE_MAGIC: u32 = 0x184D_2A5E;

/// A skippable frame's magic and length.
const SKIPPABLE_HEADER: usize = 8;

/// The most entries the format admits.
const ENTRIES_MAX: u32 = 0x0800_0000;

const CHECKSUM_FLAG: u8 = 0x80;
const RESERVED_BITS: u8 = 0x7C;

/// What a seek table's footer states: how many entries the table holds, and
/// whether each carries a checksum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Footer {
    entries: u32,
    checksums: bool,
    table_at: u64,
    file_len: u64,
}

impl Footer {
    /// The footer `bytes`, the last [`FOOTER_LEN`] of a file `file_len` long,
    /// state: `None` where they do not end in [`SEEKABLE_MAGIC`], the file
    /// not being seekable.
    ///
    /// # Errors
    ///
    /// [`Error::SeekTable`] for a footer that ends in the magic and states a
    /// table the format does not lay out: reserved bits set, more entries
    /// than it admits, or a table longer than the file.
    pub fn read(bytes: [u8; FOOTER_LEN], file_len: u64) -> Result<Option<Footer>> {
        let le = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four"));
        if le(5) != SEEKABLE_MAGIC {
            return Ok(None);
        }
        let table = |reason| Error::SeekTable { reason };
        let (entries, descriptor) = (le(0), bytes[4]);
        if descriptor & RESERVED_BITS != 0 {
            return Err(table("its descriptor sets a reserved bit"));
        }
        if entries > ENTRIES_MAX {
            return Err(table("more entries than the format admits"));
        }
        let checksums = descriptor & CHECKSUM_FLAG != 0;
        let len = (SKIPPABLE_HEADER + FOOTER_LEN) as u64
            + u64::from(entries) * entry_len(checksums) as u64;
        let table_at = file_len.checked_sub(len).ok_or(table("a table longer than its file"))?;
        Ok(Some(Footer { entries, checksums, table_at, file_len }))
    }

    /// How many entries the table holds.
    pub fn entries(&self) -> u32 {
        self.entries
    }

    /// Whether each entry carries its frame's checksum.
    pub fn checksums(&self) -> bool {
        self.checksums
    }

    /// The bytes [`SeekTable::read`] takes: the table's frame from its magic
    /// up to this footer.
    pub fn table_range(&self) -> Range<u64> {
        self.table_at..self.file_len - FOOTER_LEN as u64
    }
}

/// A seekable file's table, read: where each entry's frame begins, and the
/// entries as the table holds them, which a pallet's window is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeekTable {
    footer: Footer,
    /// The entries, as the file holds them.
    entries: Vec<u8>,
    /// Each entry's compressed and plaintext offset, then the table's.
    starts: Vec<(u64, u64)>,
}

impl SeekTable {
    /// The table `bytes`, its [`Footer::table_range`]'s, holds.
    ///
    /// # Errors
    ///
    /// [`Error::BufferSize`] for bytes of another length; [`Error::SeekTable`]
    /// for a table that is not the skippable frame the format lays out, or
    /// whose frames end elsewhere than it begins.
    pub fn read(footer: Footer, bytes: &[u8]) -> Result<SeekTable> {
        let range = footer.table_range();
        let len = (range.end - range.start) as usize;
        if bytes.len() != len {
            return Err(Error::BufferSize { expected: len, given: bytes.len() });
        }
        let table = |reason| Error::SeekTable { reason };
        let le = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four"));
        if le(0) != TABLE_MAGIC {
            return Err(table("its frame is not the skippable frame the format names"));
        }
        if le(4) as usize != len - SKIPPABLE_HEADER + FOOTER_LEN {
            return Err(table("its frame's length is not its entries' and footer's"));
        }
        let entries = bytes[SKIPPABLE_HEADER..].to_vec();
        let mut starts = Vec::with_capacity(footer.entries as usize + 1);
        let (mut compressed, mut plaintext) = (0u64, 0u64);
        for entry in entries::parse(&entries, footer.checksums) {
            starts.push((compressed, plaintext));
            compressed += entry.compressed;
            plaintext += entry.plaintext;
        }
        starts.push((compressed, plaintext));
        if compressed != range.start {
            return Err(table("its frames end elsewhere than it begins"));
        }
        Ok(SeekTable { footer, entries, starts })
    }

    /// How many entries the table holds.
    pub fn entry_count(&self) -> usize {
        self.starts.len() - 1
    }

    /// The bytes [`SeekTable::index`] reads of entry `entry`'s frame: its
    /// first [`HEADER_MAX`], whatever length the entry lists, as a pass reads
    /// its header. They lie inside the file, the table and its footer, longer
    /// than that, following every entry's start. `None` past the entries.
    pub fn head(&self, entry: usize) -> Option<Range<u64>> {
        let at = self.starts[..self.entry_count()].get(entry)?.0;
        Some(at..at + HEADER_MAX as u64)
    }

    /// The file's index: its frames coalesced into pallets, `heads` the bytes
    /// [`SeekTable::head`] names for each entry, in order, from which each
    /// frame's window is read. Its spacing is `base`, whatever the windows:
    /// they enter only the charge ([`Index::largest_window`]).
    ///
    /// # Errors
    ///
    /// [`Error::BufferSize`] for a head of another length than its range;
    /// [`Error::NotZstd`] where one is no frame's; what [`Descriptor::read`]
    /// refuses of a header — a reserved bit, a window past the largest, a
    /// dictionary named — which a pass reading the frame refuses alike,
    /// whatever its entry lists; [`Error::SeekTable`] for an entry its head
    /// contradicts — a skippable frame of another length or listed with
    /// plaintext, a frame listed shorter than its header or stating another
    /// size — for heads other than one an entry, or for a table listing no
    /// frame.
    pub fn index<H: AsRef<[u8]>>(
        &self,
        base: NonZeroU64,
        heads: impl IntoIterator<Item = H>,
    ) -> Result<Index> {
        let table = |reason| Error::SeekTable { reason };
        let mut framed = Vec::with_capacity(self.entry_count());
        let mut largest = None;
        for (entry, head) in heads.into_iter().enumerate() {
            let range = self.head(entry).ok_or(table("more heads than entries"))?;
            let window = self.frame(entry, range, head.as_ref())?.map(|d| d.window);
            framed.push(window.is_some());
            largest = largest.max(window);
        }
        if framed.len() != self.entry_count() {
            return Err(table("fewer heads than entries"));
        }
        if largest.is_none() {
            return Err(table("a table listing no zstd frame"));
        }
        let count = framed.iter().filter(|&&f| f).count() as u64;

        let mut firsts: Vec<usize> = Vec::new();
        let (mut next_mark, mut run) = (0, None);
        for (entry, &is_frame) in framed.iter().enumerate() {
            if !is_frame {
                run.get_or_insert(entry);
                continue;
            }
            let from = run.take().unwrap_or(entry);
            let plaintext = self.starts[from].1;
            if firsts.is_empty() || plaintext >= next_mark {
                firsts.push(from);
                next_mark = mark_after(plaintext, base);
            }
        }
        let checksums = self.footer.checksums;
        let checkpoints = firsts
            .iter()
            .enumerate()
            .map(|(k, &from)| {
                let to = firsts.get(k + 1).copied().unwrap_or(self.entry_count());
                let (offset, plaintext) = self.starts[from];
                let entries = u32::try_from(to - from).expect("the format's entries fit a u32");
                Checkpoint { plaintext, offset, start: Start::Seekable { entries, checksums } }
            })
            .collect::<Vec<_>>();
        let parcel_starts = checkpoints
            .iter()
            .map(|c| ParcelStart { plaintext: c.plaintext, offset: c.offset, crc: None })
            .collect();
        let plaintext = self.starts.last().expect("the table's own").1;
        let end = End { plaintext, compressed: self.footer.file_len };
        Ok(Index::built(
            Spacing::uniform(base),
            checkpoints,
            parcel_starts,
            count,
            largest,
            Some(end),
        ))
    }

    /// The window a decode of the pallet `checkpoint` begins needs: its
    /// entries, as the table holds them. `None` for a checkpoint of another
    /// kind, or one at no entry's start, stating more entries than follow or
    /// other checksums than the table's.
    pub fn window(&self, checkpoint: &Checkpoint) -> Option<&[u8]> {
        let Start::Seekable { entries, checksums } = checkpoint.start else { return None };
        if checksums != self.footer.checksums {
            return None;
        }
        let first = self.starts.binary_search_by_key(&checkpoint.offset, |s| s.0).ok()?;
        let step = entry_len(checksums);
        self.entries.get(first * step..(first + entries as usize) * step)
    }

    /// The entries of the frames beginning at or after compressed `offset`,
    /// as the table holds them, where the first of them begins, and whether
    /// each carries a checksum: what a pass from `offset` is held to.
    pub(crate) fn entries_from(&self, offset: u64) -> (u64, &[u8], bool) {
        let first = self.starts[..self.entry_count()].partition_point(|s| s.0 < offset);
        let checksums = self.footer.checksums;
        (self.starts[first].0, &self.entries[first * entry_len(checksums)..], checksums)
    }

    /// What entry `entry`'s head, `range`'s bytes, says its frame is: a
    /// zstd frame's descriptor, or `None` for a skippable frame.
    fn frame(&self, entry: usize, range: Range<u64>, head: &[u8]) -> Result<Option<Descriptor>> {
        let table = |reason| Error::SeekTable { reason };
        let want = (range.end - range.start) as usize;
        if head.len() != want {
            return Err(Error::BufferSize { expected: want, given: head.len() });
        }
        let (at, compressed) = (range.start, self.starts[entry + 1].0 - range.start);
        let plaintext = self.starts[entry + 1].1 - self.starts[entry].1;
        match Magic::of(head[..4].try_into().expect("four")) {
            None => Err(Error::NotZstd { offset: at }),
            Some(Magic::Skippable) => {
                let len = u32::from_le_bytes(head[4..8].try_into().expect("four"));
                if u64::from(len) + SKIPPABLE_HEADER as u64 != compressed {
                    return Err(table("a skippable frame of another length than its entry"));
                }
                if plaintext != 0 {
                    return Err(table("a skippable frame listed with plaintext"));
                }
                Ok(None)
            }
            Some(Magic::Frame) => {
                // The header before its entry: a pass, reading no entry,
                // refuses the same header.
                let descriptor = Descriptor::read(head, at)?;
                if compressed < Descriptor::header_len(head[4]) as u64 {
                    return Err(table("a frame listed shorter than its header"));
                }
                if descriptor.content_size.is_some_and(|size| size != plaintext) {
                    return Err(table("a frame stating another size than its entry"));
                }
                Ok(Some(descriptor))
            }
        }
    }
}

#[cfg(test)]
mod tests;
