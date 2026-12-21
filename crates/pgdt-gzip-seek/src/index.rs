//! The index: a gzip file's checkpoints, or a zlib stream's, and the pallets
//! between them.
//!
//! **One layout for every shape a gzip file takes**, a zlib stream being a
//! file of one member. A checkpoint is a place a
//! decode can begin: a plaintext offset, the compressed bit the deflate data
//! resumes at, and the window of history a back-reference there may reach —
//! none at a member's start, which begins with no history. A single member's
//! checkpoints are block boundaries a forward pass chose, or places inside a
//! static block, before one of its symbols; a BGZF file's are
//! member starts, chosen alike by its walk and by a forward pass; a file of
//! several members has both. The span
//! from one checkpoint to the next is a **pallet**, the thing a caller decodes
//! independently, as an `.xz` block is.
//!
//! **A pallet is a run of parcels, each with its own [`ParcelStart`]**: its
//! offsets and its checks, a pallet's first parcel's at its checkpoint. A place
//! the spacing owed whose window its caller kept none of is a parcel start alone:
//! no decode begins there, but a pallet's decode passes it, comparing the CRC-32
//! of the parcel it ends, so each parcel — the span from one parcel start to the
//! next, no deflate block — is checked as it ends (`docs/design/decisions.md`,
//! "D320"). A pallet no window was left out of is one parcel, as is a pallet of
//! whole BGZF members, whose parcel start carries no checks.
//!
//! **No window is held here.** A checkpoint states its window's length; the
//! window itself is the forward pass's output, kept wherever the caller keeps
//! it and handed back to a decode that needs it, so the index stays the size
//! of its offsets.
//!
//! **An index is a shareable handle**: [`Index`] is a reference-counted value,
//! so a clone is a count and never a copy, and a [`PalletTask`] carries what one
//! decode needs, holding no index but sharing its parcel starts by count.

use std::num::NonZeroU64;
use std::ops::Range;
use std::sync::Arc;

use crate::check::Check;
use crate::error::{Error, Result};
use crate::framing::Framing;
use crate::zlib::WINDOW_SIZE;

/// Where a checkpoint's decode begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Start {
    /// At a member's header, or a zlib stream's, with no history. Its bit is a
    /// byte's start.
    Member,
    /// Inside a member's deflate data, at the start of a block, with the
    /// member's last `window` bytes of plaintext as history — all of it, up
    /// to 32 KiB.
    Block {
        /// The window's length.
        window: u16,
    },
    /// Inside a member's static block, before one of its symbols, with the
    /// member's last `window` bytes of plaintext as history: a decode primes
    /// a static block's header ahead of the bit.
    Symbol {
        /// The window's length.
        window: u16,
        /// Whether the block is its member's final one, which the header a
        /// decode primes says.
        last: bool,
    },
}

/// A place a decode can begin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Checkpoint {
    /// Plaintext offset of the first byte a decode from here produces.
    pub plaintext: u64,
    /// Compressed offset, in bits, the decode begins at.
    pub bit: u64,
    /// Whether the decode begins at a header or inside a member.
    pub start: Start,
}

/// Where a parcel begins, and its checks: at a checkpoint, a pallet's first, or
/// at a place the spacing owed whose window was not kept, inside a pallet and
/// never at a member's start, where a decode of it checks the parcel before and
/// goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ParcelStart {
    /// Plaintext offset of the first byte of the parcel it begins.
    pub plaintext: u64,
    /// Compressed offset, in bits, a decode begins at, or could have: a
    /// member's header, a deflate block's start, or a static block's symbol.
    pub bit: u64,
    /// The checks of the parcel it begins, up to the next parcel start or the
    /// file's end, where they were recorded: a forward pass records every
    /// parcel's but a pallet's of whole BGZF members, which their own trailers
    /// check, and a walk none, its pallets being all such; only a forward pass
    /// holds a parcel open, its checks not yet known.
    pub check: Option<Check>,
}

impl Checkpoint {
    /// The window a decode from here needs, in bytes; zero at a member start.
    pub fn window_len(&self) -> usize {
        match self.start {
            Start::Member => 0,
            Start::Block { window } | Start::Symbol { window, .. } => usize::from(window),
        }
    }
}

/// Where a complete file ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct End {
    /// The whole plaintext's length.
    pub plaintext: u64,
    /// The compressed length the members occupy: the file's.
    pub compressed: u64,
}

/// The plaintext's length as far as it is known: exact once a pass has read
/// to the end, open until then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Size {
    /// The whole plaintext's length.
    Exact(u64),
    /// At least this long; the rest is not yet decoded.
    Open {
        /// The plaintext decoded so far, or, from [`Index::size`], the last
        /// checkpoint's offset.
        at_least: u64,
    },
}

/// A gzip file's checkpoints, complete or as far as a pass has got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    inner: Arc<Inner>,
}

#[derive(Debug, PartialEq, Eq)]
struct Inner {
    framing: Framing,
    spacing: NonZeroU64,
    checkpoints: Vec<Checkpoint>,
    parcel_starts: Arc<[ParcelStart]>,
    /// For each checkpoint, the checkpoint its member begins at.
    member_of: Vec<u32>,
    /// [`Index::member_count`].
    members: u64,
    end: Option<End>,
}

impl Index {
    /// Rebuild an index from what [`Index::framing`], [`Index::spacing`],
    /// [`Index::checkpoints`], [`Index::parcel_starts`],
    /// [`Index::member_count`] and [`Index::end`] answered, as a caller that
    /// persisted it hands it back.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidIndex`] where the parts break an invariant every index
    /// this crate builds holds: no checkpoint at the file's start, offsets
    /// running backward, a member start inside a byte, a window other than its
    /// member's last 32 KiB, a member start past the checkpoints a `u32`
    /// counts, an end before the last checkpoint, a count of fewer members than
    /// the checkpoints begin, or a zlib stream of more than one; a decodable
    /// pallet with no parcel start at its checkpoint, or a parcel start out of
    /// file order, at a checkpoint's bit elsewhere in plaintext or past the last
    /// decodable pallet; a pallet that no check would cover, a parcel start
    /// inside a pallet of whole members or with no checks inside any other, and
    /// an Adler-32 missing from a zlib stream's parcel or on a gzip file's.
    pub fn from_parts(
        framing: Framing,
        spacing: NonZeroU64,
        checkpoints: Vec<Checkpoint>,
        parcel_starts: Vec<ParcelStart>,
        members: u64,
        end: Option<End>,
    ) -> Result<Index> {
        let invalid = |reason| Error::InvalidIndex { reason };
        let first = checkpoints.first().ok_or(invalid("no checkpoint"))?;
        if *first != Checkpoint::member(0, 0) {
            return Err(invalid("the first checkpoint is not a member start at the file's start"));
        }
        let mut member_of = Vec::with_capacity(checkpoints.len());
        let mut member = 0usize;
        for (i, c) in checkpoints.iter().enumerate() {
            if i > 0 {
                let before = &checkpoints[i - 1];
                if c.bit <= before.bit || c.plaintext < before.plaintext {
                    return Err(invalid("checkpoints are not in file order"));
                }
            }
            match c.start {
                Start::Member => {
                    if c.bit % 8 != 0 {
                        return Err(invalid("a member start inside a byte"));
                    }
                    member = i;
                }
                Start::Block { window } | Start::Symbol { window, .. } => {
                    let history = c.plaintext - checkpoints[member].plaintext;
                    if u64::from(window) != history.min(WINDOW_SIZE as u64) {
                        return Err(invalid("a window that is not its member's last 32 KiB"));
                    }
                }
            }
            member_of.push(u32::try_from(member).map_err(|_| invalid("too many checkpoints"))?);
        }
        let last = checkpoints.last().expect("not empty");
        if let Some(end) = end
            && (end.plaintext < last.plaintext || end.compressed * 8 <= last.bit)
        {
            return Err(invalid("the end is before the last checkpoint"));
        }
        let starts = checkpoints.iter().filter(|c| c.start == Start::Member).count();
        if members < starts as u64 {
            return Err(invalid("the index counts fewer members than its checkpoints begin"));
        }
        if framing == Framing::Zlib && members != 1 {
            return Err(invalid("a zlib stream is one member"));
        }
        let wanted = framing == Framing::Zlib;
        if parcel_starts.iter().filter_map(|s| s.check).any(|c| c.adler.is_some() != wanted) {
            return Err(invalid("an Adler-32 is a zlib stream's parcels' alone, and each one's"));
        }
        parcel_starts_hold(&checkpoints, &parcel_starts, end).map_err(invalid)?;
        let parcel_starts = parcel_starts.into();
        let index = Index::of(Inner {
            framing,
            spacing,
            checkpoints,
            parcel_starts,
            member_of,
            members,
            end,
        });
        for pallet in 0..index.pallet_count() {
            let task = index.pallet(pallet).expect("a counted pallet");
            let (first, inside) = task.parcel_starts().split_first().expect("a pallet's first");
            if first.check.is_none() {
                if !(task.start.start == Start::Member && task.ends_at_member) {
                    return Err(invalid("a pallet that is not whole members carries no CRC-32"));
                }
                if !inside.is_empty() {
                    return Err(invalid("a parcel start inside a pallet of whole members"));
                }
            }
            if inside.iter().any(|s| s.check.is_none()) {
                return Err(invalid("a parcel start carries no checks"));
            }
        }
        Ok(index)
    }

    /// Built by this crate, so every invariant [`Index::from_parts`] checks
    /// holds; checked anyway under `debug_assertions`.
    pub(crate) fn built(
        framing: Framing,
        spacing: NonZeroU64,
        checkpoints: Vec<Checkpoint>,
        parcel_starts: Vec<ParcelStart>,
        members: u64,
        end: Option<End>,
    ) -> Index {
        if cfg!(debug_assertions) {
            return Index::from_parts(framing, spacing, checkpoints, parcel_starts, members, end)
                .expect("an index this crate built");
        }
        let mut member = 0u32;
        let member_of = checkpoints
            .iter()
            .enumerate()
            .map(|(i, c)| {
                if c.start == Start::Member {
                    member = i as u32;
                }
                member
            })
            .collect();
        let parcel_starts = parcel_starts.into();
        Index::of(Inner { framing, spacing, checkpoints, parcel_starts, member_of, members, end })
    }

    fn of(inner: Inner) -> Index {
        Index { inner: Arc::new(inner) }
    }

    /// What surrounds the deflate data of the file it describes.
    pub fn framing(&self) -> Framing {
        self.inner.framing
    }

    /// The plaintext spacing checkpoints were placed at.
    pub fn spacing(&self) -> NonZeroU64 {
        self.inner.spacing
    }

    /// Every checkpoint, in file order.
    pub fn checkpoints(&self) -> &[Checkpoint] {
        &self.inner.checkpoints
    }

    /// Every parcel start, in file order: one for each parcel of the decodable
    /// pallets, a pallet's first at its checkpoint.
    pub fn parcel_starts(&self) -> &[ParcelStart] {
        &self.inner.parcel_starts
    }

    /// Where the file ends, once a pass has reached it.
    pub fn end(&self) -> Option<End> {
        self.inner.end
    }

    /// How many members the index reaches: every member of the file once
    /// complete, and otherwise each beginning at or before the last
    /// checkpoint — a pallet of whole members holding several, so the count is
    /// stated rather than read off the checkpoints.
    pub fn member_count(&self) -> u64 {
        self.inner.members
    }

    /// Whether the index covers the whole file.
    pub fn is_complete(&self) -> bool {
        self.inner.end.is_some()
    }

    /// The plaintext's length: exact once complete, otherwise at least to the
    /// last checkpoint.
    pub fn size(&self) -> Size {
        match self.inner.end {
            Some(end) => Size::Exact(end.plaintext),
            None => {
                Size::Open { at_least: self.inner.checkpoints.last().map_or(0, |c| c.plaintext) }
            }
        }
    }

    /// How many pallets can be decoded: every checkpoint's, but the last's
    /// while the index is incomplete, whose end is not yet known.
    pub fn pallet_count(&self) -> usize {
        let n = self.inner.checkpoints.len();
        if self.is_complete() { n } else { n - 1 }
    }

    /// The pallet whose plaintext holds offset `plaintext`, `None` past the
    /// decodable pallets.
    pub fn pallet_at(&self, plaintext: u64) -> Option<usize> {
        let checkpoints = &self.inner.checkpoints;
        let pallet = checkpoints.partition_point(|c| c.plaintext <= plaintext).checked_sub(1)?;
        let task = self.pallet(pallet)?;
        (plaintext < task.plaintext_range().end).then_some(pallet)
    }

    /// Pallet `pallet`, as a task one decode can take; `None` past the decodable
    /// pallets.
    pub fn pallet(&self, pallet: usize) -> Option<PalletTask> {
        if pallet >= self.pallet_count() {
            return None;
        }
        let checkpoints = &self.inner.checkpoints;
        let start = checkpoints[pallet];
        let member = checkpoints[self.inner.member_of[pallet] as usize];
        let (end_plaintext, end_bit, ends_at_member, ends_at_symbol) =
            match checkpoints.get(pallet + 1) {
                Some(next) => (
                    next.plaintext,
                    next.bit,
                    next.start == Start::Member,
                    matches!(next.start, Start::Symbol { .. }),
                ),
                None => {
                    let end = self.inner.end.expect("the last pallet of a complete index");
                    (end.plaintext, end.compressed * 8, true, false)
                }
            };
        let parcel_starts = &self.inner.parcel_starts;
        let first = parcel_starts.partition_point(|s| s.bit < start.bit);
        let parcel_starts_in =
            first..first + parcel_starts[first..].partition_point(|s| s.bit < end_bit);
        Some(PalletTask {
            pallet,
            framing: self.inner.framing,
            start,
            parcel_starts: Arc::clone(parcel_starts),
            parcel_starts_in,
            end_plaintext,
            end_bit,
            ends_at_member,
            ends_at_symbol,
            member_plaintext: member.plaintext,
            member_offset: member.bit / 8,
        })
    }

    /// The checks of the plaintext from the member holding checkpoint
    /// `checkpoint` to that checkpoint, from the parcels between: what a pass
    /// resumed there compares the member's trailer against. `None` where a
    /// parcel between carries none.
    pub(crate) fn member_prefix(&self, checkpoint: usize) -> Option<Check> {
        let checkpoints = &self.inner.checkpoints;
        let (member, to) =
            (checkpoints[self.inner.member_of[checkpoint] as usize], checkpoints[checkpoint]);
        let parcel_starts = &self.inner.parcel_starts;
        let from = parcel_starts.partition_point(|s| s.bit < member.bit);
        let between = &parcel_starts[from..parcel_starts.partition_point(|s| s.bit < to.bit)];
        let mut check = Check::empty(self.inner.framing);
        for (i, parcel) in between.iter().enumerate() {
            let end = between.get(i + 1).map_or(to.plaintext, |next| next.plaintext);
            check = check.then(parcel.check?, end - parcel.plaintext);
        }
        Some(check)
    }
}

impl Checkpoint {
    pub(crate) fn member(plaintext: u64, offset: u64) -> Checkpoint {
        Checkpoint { plaintext, bit: offset * 8, start: Start::Member }
    }

    /// A block's start at compressed `bit`, `window` bytes of its member's
    /// history before it.
    pub(crate) fn block(plaintext: u64, bit: u64, window: usize) -> Checkpoint {
        let window = u16::try_from(window).expect("a window is at most 32 KiB");
        Checkpoint { plaintext, bit, start: Start::Block { window } }
    }

    /// A static block's symbol at compressed `bit`, `window` bytes of its
    /// member's history before it, `last` whether the block is its member's
    /// final one.
    pub(crate) fn symbol(plaintext: u64, bit: u64, window: usize, last: bool) -> Checkpoint {
        let window = u16::try_from(window).expect("a window is at most 32 KiB");
        Checkpoint { plaintext, bit, start: Start::Symbol { window, last } }
    }
}

/// Why `parcel_starts` break an invariant every index this crate builds holds,
/// if they do: in file order, one at each decodable pallet's checkpoint and the
/// rest inside a decodable pallet. Which carry checks is each pallet's to say.
fn parcel_starts_hold(
    checkpoints: &[Checkpoint],
    parcel_starts: &[ParcelStart],
    end: Option<End>,
) -> std::result::Result<(), &'static str> {
    let decodable = checkpoints.len() - usize::from(end.is_none());
    let mut opening = 0;
    for (i, start) in parcel_starts.iter().enumerate() {
        if i > 0
            && (start.bit <= parcel_starts[i - 1].bit
                || start.plaintext < parcel_starts[i - 1].plaintext)
        {
            return Err("parcel starts are not in file order");
        }
        let pallet = checkpoints.partition_point(|c| c.bit <= start.bit);
        let before = &checkpoints[pallet - 1];
        if before.bit == start.bit {
            if before.plaintext != start.plaintext {
                return Err("a parcel start at a checkpoint's bit elsewhere in plaintext");
            }
            opening += 1;
        } else if start.plaintext < before.plaintext {
            return Err("a parcel start before its pallet's checkpoint");
        }
        let past = match (checkpoints.get(pallet), end) {
            _ if pallet > decodable => true,
            (Some(next), _) => start.plaintext > next.plaintext,
            (None, Some(end)) => start.bit >= end.compressed * 8 || start.plaintext > end.plaintext,
            (None, None) => true,
        };
        if past {
            return Err("a parcel start past its pallet's end");
        }
    }
    if opening != decodable {
        return Err("a decodable pallet with no parcel start at its checkpoint");
    }
    Ok(())
}

/// One pallet, as one decode takes it: `Send`, holding no index, and cloned
/// for the count of the parcel starts it shares with its index.
///
/// **Its equality compares that whole shared list**, so a pallet of a partial
/// index and the same pallet of the complete one are unequal: key a pallet by
/// its index and number, never by this value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PalletTask {
    pub(crate) pallet: usize,
    pub(crate) framing: Framing,
    pub(crate) start: Checkpoint,
    parcel_starts: Arc<[ParcelStart]>,
    parcel_starts_in: Range<usize>,
    pub(crate) end_plaintext: u64,
    pub(crate) end_bit: u64,
    /// The pallet ends where a member does: at the next member's header, or at
    /// the file's end.
    pub(crate) ends_at_member: bool,
    /// The pallet ends inside a static block, before a symbol.
    pub(crate) ends_at_symbol: bool,
    pub(crate) member_plaintext: u64,
    pub(crate) member_offset: u64,
}

impl PalletTask {
    /// Which pallet of its index this is.
    pub fn pallet(&self) -> usize {
        self.pallet
    }

    /// The checkpoint the pallet begins at.
    pub fn checkpoint(&self) -> Checkpoint {
        self.start
    }

    /// The pallet's parcel starts, in file order: its first at its checkpoint,
    /// so one for each of its parcels.
    pub fn parcel_starts(&self) -> &[ParcelStart] {
        &self.parcel_starts[self.parcel_starts_in.clone()]
    }

    /// The plaintext the pallet decodes to.
    pub fn plaintext_range(&self) -> Range<u64> {
        self.start.plaintext..self.end_plaintext
    }

    /// The compressed bytes a decode of the whole pallet reads: from the byte
    /// holding its first bit to the byte holding its last, the trailers of
    /// the members it ends included.
    pub fn compressed_range(&self) -> Range<u64> {
        let end = if self.ends_at_member { self.end_bit / 8 } else { self.end_bit.div_ceil(8) };
        self.start.bit / 8..end
    }

    /// The window a decode of it needs, in bytes.
    pub fn window_len(&self) -> usize {
        self.start.window_len()
    }
}

#[cfg(test)]
mod tests;
