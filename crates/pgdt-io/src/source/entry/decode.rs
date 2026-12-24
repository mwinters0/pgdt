//! A compressed entry decoded: its stream put back together from its chunks,
//! decoded start to finish, and what the last read answered kept for one going
//! back into it (`docs/design/decisions.md`, "D306").

use std::io::Error as IoError;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use pgdt_core::{ArchiveRefusal, Error, Position, Result};

use super::walk::{Entry, FRAMED_READ, Place, Walk};
use crate::ledger::RunFloor;
use crate::source::ByteRangeSource;
use crate::source::compressed::{EntryCodec, EntryStream, Fed, HeldIn, StreamBound};

/// The most of its stream's bytes a decode holds not yet taken: what one read
/// of the archive brings.
const INPUT: usize = FRAMED_READ;

/// What a decode holds beside its codec's decoder: the stream's bytes it is
/// fed, and the framed ones they are taken out of.
const BESIDE: u64 = (INPUT + FRAMED_READ) as u64;

/// The least buffer a read passing over some plaintext decodes it into.
const SKIP: usize = 64 * 1024;

/// What a reader of an entry under `codec` holds to decode it, the plaintext
/// aside, its stream opening with `head`.
pub(super) fn decode_bytes(codec: EntryCodec, head: &[u8]) -> u64 {
    codec.decoder_bytes(head) + BESIDE
}

/// **An entry's one decode, kept between its reads.**
pub(super) struct Decode {
    codec: EntryCodec,
    /// What each reader of the archive's entries is charged for a decode
    /// ([`OpenedDump::set_entry_decode`](crate::OpenedDump::set_entry_decode)).
    charged: u64,
    /// The run's floor, where it has a limit.
    floor: Mutex<Option<RunFloor>>,
    /// Where the last read left the decode: nothing before the first, while
    /// one runs, after one that failed, and once given back
    /// ([`Self::drop_live`]).
    live: Mutex<Option<Decoding>>,
}

impl Decode {
    pub(super) fn new(codec: EntryCodec, charged: u64) -> Self {
        Self { codec, charged, floor: Mutex::default(), live: Mutex::default() }
    }

    /// What a reader is charged for it.
    pub(super) fn charged(&self) -> u64 {
        self.charged
    }

    /// Hear the floor of the run about to read: what a decode begun from now
    /// on is held to.
    pub(super) fn bound(&self, floor: Option<RunFloor>) {
        *self.floor.lock().unwrap_or_else(|e| e.into_inner()) = floor;
    }

    /// Give back all a decode holds: the next read decodes from the entry's
    /// start.
    pub(super) fn drop_live(&self) {
        drop(self.take());
    }

    fn take(&self) -> Option<Decoding> {
        self.live.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// Up to `out`'s length at `offset` of `entry`'s plaintext, `read` the
    /// archive's: how many bytes, short only at the entry's end, its stream
    /// compared by then.
    pub(super) fn read(
        &self,
        entry: &Entry,
        offset: u64,
        out: &mut [u8],
        read: impl Fn(u64, usize) -> Result<Bytes>,
    ) -> Result<usize> {
        let (mut decoding, mut filled) = self.begin(entry, offset, out)?;
        while let Some((at, want)) = self.step(&mut decoding, entry, offset, out, &mut filled)? {
            decoding.supply(entry, &read(at, want)?)?;
        }
        self.leave(decoding, offset, &out[..filled]);
        Ok(filled)
    }

    /// [`Self::read`] through a `file` whose reads are awaited.
    pub(super) async fn read_awaiting(
        &self,
        entry: &Entry,
        offset: u64,
        out: &mut [u8],
        file: &dyn ByteRangeSource,
    ) -> Result<usize> {
        let (mut decoding, mut filled) = self.begin(entry, offset, out)?;
        while let Some((at, want)) = self.step(&mut decoding, entry, offset, out, &mut filled)? {
            decoding.supply(entry, &file.read_at_most(at, want).await?)?;
        }
        self.leave(decoding, offset, &out[..filled]);
        Ok(filled)
    }

    /// The decode a read at `offset` goes on with, and how many of `out`'s
    /// bytes the last read answered already: the one kept, or one from the
    /// entry's start where `offset` is before all it holds.
    fn begin(&self, entry: &Entry, offset: u64, out: &mut [u8]) -> Result<(Decoding, usize)> {
        if let Some(kept) = self.take().filter(|kept| kept.last_at <= offset) {
            let filled = kept.again(offset, out);
            return Ok((kept, filled));
        }
        let floor = self.floor.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let bound = floor.map(|floor| StreamBound {
            floor,
            charged: self.charged,
            beside: BESIDE,
            at: Position::in_entry(entry.name().clone(), 0),
        });
        let stream = self.codec.begin(bound, entry.held()).map_err(|e| undecodable(entry, e))?;
        Ok((Decoding::from(stream, entry.opening()), 0))
    }

    /// Decode on until a read of `out` from `offset` is answered, or the next
    /// of the file's bytes it needs and at most how many.
    fn step(
        &self,
        decoding: &mut Decoding,
        entry: &Entry,
        offset: u64,
        out: &mut [u8],
        filled: &mut usize,
    ) -> Result<Option<(u64, usize)>> {
        decoding.step(entry, offset, out, filled).map_err(|e| undecodable(entry, e))
    }

    /// Keep where a read at `offset` left the decode, and what it answered —
    /// or the longer answer it was wholly read out of, what is kept ending
    /// where the decode has got to.
    fn leave(&self, mut decoding: Decoding, offset: u64, answered: &[u8]) {
        let position = decoding.position();
        if offset + answered.len() as u64 >= position {
            decoding.last.clear();
            decoding.last.extend_from_slice(answered);
            decoding.last_at = offset.min(position);
        }
        *self.live.lock().unwrap_or_else(|e| e.into_inner()) = Some(decoding);
    }
}

/// `error` as `entry`'s where it is its codec's, whose offsets count the
/// entry's compressed bytes; any other as it is.
fn undecodable(entry: &Entry, error: Error) -> Error {
    match error {
        Error::Codec { codec, cause } => Error::ArchiveRefused(ArchiveRefusal::EntryUndecodable {
            dump_id: entry.name().dump_id,
            codec,
            found: cause.to_string(),
        }),
        error => error,
    }
}

/// One pass over an entry's stream.
struct Decoding {
    /// The decode, until it has met the stream's end.
    stream: Option<Box<dyn EntryStream>>,
    /// Where the stream ended, once it has.
    ended: u64,
    /// Where the chunks are read on from, past `input`.
    place: Place,
    /// The stream's bytes not yet taken, past the first `taken`.
    input: Vec<u8>,
    taken: usize,
    /// **What the last read answered, kept**: a reader searches a chunk for a
    /// row's start and then reads from it, or drops a chunk while it waits for
    /// memory and reads it again, and each would decode the entry from its
    /// start. It ends at [`Self::position`]. Where plaintext passed over is
    /// written while a read runs.
    last: Vec<u8>,
    last_at: u64,
}

impl Decoding {
    fn from(stream: Box<dyn EntryStream>, place: Place) -> Self {
        let (input, last) = (Vec::new(), Vec::new());
        Self { stream: Some(stream), ended: 0, place, input, taken: 0, last, last_at: 0 }
    }

    /// The plaintext offset it has got to.
    fn position(&self) -> u64 {
        self.stream.as_ref().map_or(self.ended, |stream| stream.position())
    }

    /// Fill `out`, a read at `offset`, with what the last one answered of it.
    fn again(&self, offset: u64, out: &mut [u8]) -> usize {
        let held = usize::try_from(offset - self.last_at).ok().and_then(|at| self.last.get(at..));
        let held = held.unwrap_or_default();
        let filled = held.len().min(out.len());
        out[..filled].copy_from_slice(&held[..filled]);
        filled
    }

    fn step(
        &mut self,
        entry: &Entry,
        offset: u64,
        out: &mut [u8],
        filled: &mut usize,
    ) -> Result<Option<(u64, usize)>> {
        loop {
            let Some(stream) = self.stream.as_mut() else { return Ok(None) };
            let over = offset.saturating_sub(stream.position());
            if over == 0 && *filled == out.len() {
                return Ok(None);
            }
            let into = if over > 0 {
                self.last.resize(out.len().max(SKIP), 0);
                let over = usize::try_from(over).unwrap_or(usize::MAX).min(self.last.len());
                &mut self.last[..over]
            } else {
                &mut out[*filled..]
            };
            let fed = stream.read(&self.input[self.taken..], into)?;
            self.taken += fed.consumed;
            if over == 0 {
                *filled += fed.produced;
            }
            if fed != Fed::default() {
                continue;
            }
            // It needs more than it holds.
            if self.place.ends() {
                self.ended = stream.position();
                let finished = self.stream.take().expect("a decode to finish").finish();
                // A file ending inside its stream is cut short, as a custom
                // archive's chunks ending is (`docs/design/decisions.md`, "D313").
                if let (Err(_), HeldIn::File) = (&finished, entry.held()) {
                    let cut = ArchiveRefusal::EntryCut(Arc::clone(entry.name()));
                    return Err(Error::ArchiveRefused(cut));
                }
                finished?;
                entry.ended(self.ended, self.place.at());
                self.input = Vec::new();
                return Ok(None);
            }
            self.input.drain(..self.taken);
            self.taken = 0;
            let room = INPUT - self.input.len();
            if room == 0 {
                let said = "an archive entry's decode took none of the input it was given";
                return Err(Error::Io(IoError::other(said)));
            }
            let mut walk = Walk::on_from(self.place);
            let wants = walk.wants(room);
            self.place = walk.place;
            if wants.is_some() {
                return Ok(wants);
            }
        }
    }

    /// Take `framed`, the file's bytes from where it asked.
    fn supply(&mut self, entry: &Entry, framed: &[u8]) -> Result<()> {
        let held = self.input.len();
        self.input.resize(INPUT, 0);
        let mut walk = Walk::on_from(self.place);
        walk.take(entry, framed, &mut self.input[held..])?;
        self.input.truncate(held + walk.filled);
        self.place = walk.place;
        Ok(())
    }
}
