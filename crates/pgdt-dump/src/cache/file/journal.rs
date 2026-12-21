//! **The journal: what an unfinished cache's map is**, beside the cache's file
//! at [`head_path`](super::layout::head_path), appended to at each save and
//! never rewritten (`docs/design/decisions.md`, "D318") — its frames here,
//! what of a cache each save owes it ([`written`]), their appending
//! ([`append`]) and their replay ([`replay`]).
//!
//! - **It opens with a prefix** naming the cache ([`prefix`](super::layout::prefix))
//!   and the save whose head, inside the cache's file, its frames go over:
//!   none, 0, but in a run over a finished cache.
//! - **A frame** is its [`Kind`], the length of its payload, the payload, and a
//!   CRC-32 over the CRC-32 before it — the prefix's, ahead of the first —
//!   and those three, so a frame put among others than it was written after is
//!   no frame of theirs.
//! - **A save is its frames and the [`Kind::Save`] ending them**, which says what
//!   the map's small state is: a kill inside one leaves the saves before it,
//!   and the frames of one may come in any order, each keyed by what it is of,
//!   a later save's of a key superseding the earlier's.
//!
//! Every number but a payload's own is little-endian.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use pgdt_io::{Extent, WindowPlace};
use pgdt_model::{FileLine, StandardStrings};

use super::ContainerKind;
use crate::cache::identity::SourceIdentity;

mod append;
mod replay;
mod written;

pub(super) use self::append::{Encoding, Journal, encode};
pub(super) use self::replay::{Found, Replayed, Rest};
pub(in crate::cache) use self::written::Written;

/// What a frame is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Kind {
    /// The head the frames go over, as it was inside the cache's file, copied
    /// here before the one there is cut off. **No part of a save**, the map
    /// being the same with it.
    Base = 1,
    /// A span, by its place in the map: `(u64, Span)`. A place is fixed from an
    /// archive's open, its blocks not yet found all lying at one offset, but for
    /// the large objects' spans a walk inserts, past every block.
    Span = 2,
    /// Where a span now starts and ends, nothing else of it having changed:
    /// `(u64, u64, u64)`, its place first. What most spans owe once another joins the map after
    /// them, which moves their end, so a block's record is written once.
    Moved = 3,
    /// The metadata, `Option<DumpMetadata>`.
    Metadata = 4,
    /// An archive's header and entries, `Option<Archive>`.
    Archive = 5,
    /// What the source is: [`Stated`].
    Stated = 6,
    /// A stream's checkpoints from one on, and where the window of each is:
    /// `(Option<Arc<EntryName>>, u64, IndexTail, Vec<WindowPlace>)`.
    Stream = 7,
    /// The save's number, eight bytes, then the map's small state: [`Small`].
    Save = 8,
}

impl Kind {
    fn of(byte: u8) -> Option<Kind> {
        use Kind::{Archive, Base, Metadata, Moved, Save, Span, Stated, Stream};
        let kinds = [Base, Span, Moved, Metadata, Archive, Stated, Stream, Save];
        kinds.into_iter().find(|kind| *kind as u8 == byte)
    }
}

/// The bytes of a frame ahead of its payload: its kind and the payload's
/// length.
const FRAME_HEAD: u64 = 1 + 8;
/// The bytes of the CRC-32 after it.
const FRAME_CRC: u64 = 4;

/// The CRC-32 of a frame of `kind`, begun: over the one `before` it. Its
/// payload and then that one's length follow.
fn frame_crc(before: u32, kind: u8) -> crc32fast::Hasher {
    let mut crc = crc32fast::Hasher::new();
    crc.update(&before.to_le_bytes());
    crc.update(&[kind]);
    crc
}

/// What a cache states of its source, which a run seldom moves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Stated {
    container_kind: ContainerKind,
    identity: SourceIdentity,
    calendar_end: i32,
}

/// The map's small state, whole in every save: `R` a set of names, borrowed to
/// be written.
#[derive(Debug, Serialize, Deserialize)]
struct Small<R> {
    extent: Extent,
    /// How many spans the map is.
    spans: u64,
    scanned_through: u64,
    standard_strings: StandardStrings,
    line: FileLine,
    roles: R,
    tablespaces: R,
}

/// Whether the window at `place` lies in a cache's file `file_len` bytes long.
fn holds(file_len: u64, place: &WindowPlace) -> bool {
    place.len == 0 || place.end() <= file_len
}

/// A value decoded from `from`, or `None` where the bytes are none.
pub(super) fn decoded<T: DeserializeOwned>(
    from: &mut impl std::io::Read,
) -> std::io::Result<Option<T>> {
    use bincode::error::DecodeError;
    match bincode::serde::decode_from_std_read(from, bincode::config::standard()) {
        Ok(value) => Ok(Some(value)),
        Err(DecodeError::Io { inner, .. }) if inner.kind() != std::io::ErrorKind::UnexpectedEof => {
            Err(inner)
        }
        Err(_) => Ok(None),
    }
}

#[cfg(test)]
mod tests;
