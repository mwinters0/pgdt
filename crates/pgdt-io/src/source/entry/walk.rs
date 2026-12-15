//! An entry's data block read: the chunks `pg_dump` cut an entry's bytes into
//! put back together, whatever those bytes are, from wherever a read goes on
//! (`docs/design/postgres-invariants.md`, I109, I111); or a directory's file,
//! which nothing frames, read as its bytes are.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};

use pgdt_core::{ArchiveRefusal, EntryName, Error, Result};
use tokio_util::sync::CancellationToken;

use crate::source::ByteRangeSource;
use crate::source::compressed::HeldIn;

/// The most framed bytes one read of the archive asks for: what a reader
/// holds of them beside the chunk of plaintext it fills, whatever that
/// chunk's length.
pub(super) const FRAMED_READ: usize = 64 * 1024;

/// The fewest, so that the last bytes of a chunk cut into values a few bytes
/// long are not a read each.
const FRAMED_READ_LEAST: usize = 4 * 1024;

/// The places kept in an entry, one a reader going on through it: as many as
/// the sub-streams a plan is likely to cut one block's pruned runs into. A place dropped costs its reader one walk from the
/// nearest kept before it, or the entry's start.
const PLACES: usize = 64;

/// `BLK_DATA` and `BLK_BLOBS` (I109).
const ROWS: u8 = 1;
const LARGE_OBJECTS: u8 = 3;
/// `WriteInt`'s: a sign and four bytes of magnitude (I106).
const INTEGER: usize = 5;
/// A data block's type byte and its entry's dump ID.
const HEAD: usize = 1 + INTEGER;

/// Which entry, and what reads of it have found.
pub(super) struct Entry {
    start: u64,
    name: Arc<EntryName>,
    held: HeldIn,
    /// Its plaintext's length, and the byte of the file just past its data
    /// block, once a read has met its end.
    end: OnceLock<(u64, u64)>,
    /// Where reads ended, the latest last.
    places: Mutex<VecDeque<Place>>,
}

/// An offset of what an entry's chunks hold, and the byte of the file a walk
/// reads on from there.
#[derive(Debug, Clone, Copy)]
pub(super) struct Place {
    pub(super) offset: u64,
    at: u64,
    next: Next,
}

/// What a walk meets at a [`Place`].
#[derive(Debug, Clone, Copy)]
enum Next {
    /// The data block's head.
    Head,
    /// A large object's OID, its own run of chunks behind it, or the 0 ending
    /// the last of them.
    Object,
    /// A chunk's length.
    Length,
    /// This many bytes of a chunk, never none.
    Chunk(u64),
    /// A file's bytes, unframed, to its end.
    File,
    /// The entry's end.
    End,
}

impl Place {
    /// Whether the entry ends here.
    pub(super) fn ends(&self) -> bool {
        matches!(self.next, Next::End)
    }

    /// The byte of the file a walk reads on from.
    pub(super) fn at(&self) -> u64 {
        self.at
    }
}

impl Entry {
    /// Entry `name`, its data block starting `start` bytes into the file.
    pub(super) fn at(start: u64, name: Arc<EntryName>) -> Self {
        let held = HeldIn::Chunks;
        Self { start, name, held, end: OnceLock::new(), places: Mutex::default() }
    }

    /// Entry `name`, the whole of the file its own, as a directory's is.
    pub(super) fn file(name: Arc<EntryName>) -> Self {
        let held = HeldIn::File;
        Self { start: 0, name, held, end: OnceLock::new(), places: Mutex::default() }
    }

    /// What it is held in.
    pub(super) fn held(&self) -> HeldIn {
        self.held
    }

    /// Where its data block starts.
    pub(super) fn opening(&self) -> Place {
        let next = match self.held {
            HeldIn::Chunks => Next::Head,
            HeldIn::File => Next::File,
        };
        Place { offset: 0, at: self.start, next }
    }

    /// How long it is, once a read has met its end.
    pub(super) fn end(&self) -> Option<u64> {
        self.end.get().map(|(plaintext, _)| *plaintext)
    }

    /// The byte of the file just past its data block, once a read has met its
    /// end.
    pub(super) fn data_end(&self) -> Option<u64> {
        self.end.get().map(|(_, at)| *at)
    }

    /// A read met its end, `plaintext` bytes in and at `at` in the file: the
    /// one value every read to it finds.
    pub(super) fn ended(&self, plaintext: u64, at: u64) {
        self.end.get_or_init(|| (plaintext, at));
    }

    pub(super) fn name(&self) -> &Arc<EntryName> {
        &self.name
    }

    /// A walk filling a read from `offset`: from the place kept nearest
    /// before it, which that walk's end replaces where the read goes on from
    /// there, or from the entry's start.
    pub(super) fn walk(&self, offset: u64) -> Walk {
        let mut places = self.places.lock().unwrap_or_else(|e| e.into_inner());
        let before = places.iter().enumerate().filter(|(_, place)| place.offset <= offset);
        let nearest = before.max_by_key(|(_, place)| place.offset).map(|(i, place)| (i, *place));
        let place = match nearest {
            Some((i, place)) => {
                if place.offset == offset {
                    places.remove(i);
                }
                place
            }
            None => self.opening(),
        };
        Walk { place, from: offset, filled: 0 }
    }

    /// Keep where `walk` ended, and answer how many bytes it filled.
    pub(super) fn leave(&self, walk: Walk) -> usize {
        if walk.place.ends() {
            self.ended(walk.place.offset, walk.place.at);
        }
        let mut places = self.places.lock().unwrap_or_else(|e| e.into_inner());
        if places.len() == PLACES {
            places.pop_front();
        }
        places.push_back(walk.place);
        walk.filled
    }

    fn damaged(&self, offset: u64, found: String) -> Error {
        let dump_id = self.name.dump_id;
        Error::ArchiveRefused(ArchiveRefusal::EntryDamaged { dump_id, offset, found })
    }

    /// The type its data block states: a table's rows, or large objects.
    fn holds(&self) -> u8 {
        if self.name.table.is_some() { ROWS } else { LARGE_OBJECTS }
    }
}

/// `WriteInt`'s integer at the front of `framed`: its sign and magnitude.
fn integer(framed: &[u8]) -> (u8, u32) {
    (framed[0], u32::from_le_bytes([framed[1], framed[2], framed[3], framed[4]]))
}

/// **One read of what an entry's chunks hold**, handed the file's bytes as it asks
/// for them: the whole of the de-framing, whichever way the file is read.
pub(super) struct Walk {
    pub(super) place: Place,
    /// The first byte wanted; those before it are walked over.
    from: u64,
    pub(super) filled: usize,
}

impl Walk {
    /// A walk going on from `place`, passing over nothing.
    pub(super) fn on_from(place: Place) -> Self {
        Self { place, from: place.offset, filled: 0 }
    }

    /// A walk from `place` to its entry's end, passing over everything.
    fn to_the_end(place: Place) -> Self {
        Self { place, from: u64::MAX, filled: 0 }
    }

    /// The next of the file's bytes it needs to fill `len`, and at most how
    /// many, or `None` once it has filled them or met the entry's end.
    pub(super) fn wants(&mut self, len: usize) -> Option<(u64, usize)> {
        // What is walked over inside a chunk or a file is passed unread.
        match self.place.next {
            Next::Chunk(left) => self.pass(left.min(self.from.saturating_sub(self.place.offset))),
            Next::File => self.pass(self.from.saturating_sub(self.place.offset)),
            Next::Head | Next::Object | Next::Length | Next::End => {}
        }
        let left = self.from.saturating_sub(self.place.offset) + (len - self.filled) as u64;
        if left == 0 || matches!(self.place.next, Next::End) {
            return None;
        }
        let want = usize::try_from(left).unwrap_or(FRAMED_READ);
        Some((self.place.at, want.clamp(FRAMED_READ_LEAST, FRAMED_READ)))
    }

    /// Take `framed`, the file's bytes from where it asked and fewer than it
    /// asked for only where the file ends, filling `out` as far as they go.
    pub(super) fn take(&mut self, entry: &Entry, framed: &[u8], out: &mut [u8]) -> Result<()> {
        let began = self.place.at;
        loop {
            let framed =
                usize::try_from(self.place.at - began).ok().and_then(|at| framed.get(at..));
            let framed = framed.unwrap_or_default();
            match self.place.next {
                Next::Head if framed.len() >= HEAD => {
                    let (kind, (sign, id)) = (framed[0], integer(&framed[1..]));
                    if (kind, sign, id) != (entry.holds(), 0, entry.name.dump_id) {
                        let sign = if sign == 0 { "" } else { "-" };
                        let found = format!("a data block of type {kind}, entry {sign}{id}'s");
                        return Err(entry.damaged(self.place.at, found));
                    }
                    self.place.at += HEAD as u64;
                    self.place.next = if kind == ROWS { Next::Length } else { Next::Object };
                }
                // An OID of 2^31 and up is written as the negative integer it
                // is read as.
                Next::Object if framed.len() >= INTEGER => {
                    self.place.next = match integer(framed) {
                        (_, 0) => Next::End,
                        _ => Next::Length,
                    };
                    self.place.at += INTEGER as u64;
                }
                Next::Length if framed.len() >= INTEGER => {
                    self.place.next = match integer(framed) {
                        (0, 0) if entry.holds() == ROWS => Next::End,
                        (0, 0) => Next::Object,
                        (0, length) => Next::Chunk(length.into()),
                        (sign, _) => {
                            let found = format!("a chunk's length whose sign is the byte {sign}");
                            return Err(entry.damaged(self.place.at, found));
                        }
                    };
                    self.place.at += INTEGER as u64;
                }
                Next::Chunk(left) if !framed.is_empty() => {
                    let over = self.from.saturating_sub(self.place.offset);
                    if over > 0 {
                        self.pass(left.min(over));
                        continue;
                    }
                    let room = &mut out[self.filled..];
                    let held = framed.len().min(room.len());
                    let held = usize::try_from(left).map_or(held, |left| left.min(held));
                    if held == 0 {
                        return Ok(());
                    }
                    room[..held].copy_from_slice(&framed[..held]);
                    self.filled += held;
                    self.pass(held as u64);
                }
                // What it walks over [`Self::wants`] passed unread.
                Next::File if !framed.is_empty() => {
                    let room = &mut out[self.filled..];
                    let held = framed.len().min(room.len());
                    if held == 0 {
                        return Ok(());
                    }
                    room[..held].copy_from_slice(&framed[..held]);
                    self.filled += held;
                    self.pass(held as u64);
                }
                // Nothing from where it asked: the file's end, which is its.
                Next::File if self.place.at == began => self.place.next = Next::End,
                Next::File => return Ok(()),
                Next::End => return Ok(()),
                // Less than it needs, from where it asked: the file's end.
                Next::Head | Next::Object | Next::Length | Next::Chunk(_)
                    if self.place.at == began =>
                {
                    let entry = Arc::clone(&entry.name);
                    return Err(Error::ArchiveRefused(ArchiveRefusal::EntryCut(entry)));
                }
                Next::Head | Next::Object | Next::Length | Next::Chunk(_) => return Ok(()),
            }
        }
    }

    /// Go on `bytes` of the chunk or the file it is in.
    fn pass(&mut self, bytes: u64) {
        self.place.next = match self.place.next {
            Next::Chunk(left) => match left - bytes {
                0 => Next::Length,
                left => Next::Chunk(left),
            },
            Next::File => Next::File,
            Next::Head | Next::Object | Next::Length | Next::End => return,
        };
        self.place.offset += bytes;
        self.place.at += bytes;
    }
}

/// **Where the data of the entry `name` ends in the archive `file` reads**, its
/// data block starting `start` bytes into it: the byte just past it, where the
/// next entry's starts (`docs/design/postgres-invariants.md`, I109). It is
/// walked to from chunk length to chunk length, nothing between them decoded or
/// kept, and a chunk past what one read holds passed over unread. `None` is
/// `cancel` stopping it, polled once a read; a file ending first is
/// [`ArchiveRefusal::EntryCut`].
pub async fn entry_end(
    file: &dyn ByteRangeSource,
    start: u64,
    name: &Arc<EntryName>,
    cancel: &CancellationToken,
) -> Result<Option<u64>> {
    let entry = Entry::at(start, Arc::clone(name));
    let mut walk = Walk::to_the_end(entry.opening());
    let Some(read) = file.blocking_read() else {
        while let Some((at, want)) = walk.wants(0) {
            if cancel.is_cancelled() {
                return Ok(None);
            }
            walk.take(&entry, &file.read_at_most(at, want).await?, &mut [])?;
        }
        return Ok(Some(walk.place.at));
    };
    let cancel = cancel.clone();
    let walked = tokio::task::spawn_blocking(move || {
        while let Some((at, want)) = walk.wants(0) {
            if cancel.is_cancelled() {
                return Ok(None);
            }
            walk.take(&entry, &read.read_at_most(at, want)?, &mut [])?;
        }
        Ok(Some(walk.place.at))
    });
    walked.await.map_err(Error::join)?
}

/// **Whether an entry's large objects, running to `end` in the archive `file`
/// reads, end there whole**: with the length of 0 ending the last object's
/// chunks and the OID of 0 ending the objects (I109). Ones a file is cut inside
/// pass only where the ten bytes ahead of the cut are zeros of an object's own.
pub async fn large_objects_end(file: &dyn ByteRangeSource, end: u64) -> Result<bool> {
    let Some(from) = end.checked_sub(2 * INTEGER as u64) else { return Ok(false) };
    let last = file.read_at_most(from, 2 * INTEGER).await?;
    Ok(last.len() == 2 * INTEGER && last.iter().all(|byte| *byte == 0))
}
