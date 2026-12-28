//! One decode of the pass and the compressed input it is fed from: the
//! frontier's forward pass, or a decode behind it, each filling a read from
//! what it holds and saying where it needs more.

use pgdt_core::{Error, Result};

use super::super::codec::{Decode, PassCodec, Step};
use crate::source::compressed::{INPUT_CHUNK, short_read};
use crate::source::positioned::Positioned;

/// What filling a read left its decode at: the pass's `Served`, and the end of
/// a closed pallet, past which the read goes on in the next pallet's decode.
pub(super) enum Filled {
    Full,
    Needs(u64),
    Ended,
    /// At a parcel's start, some of the read behind it.
    Parcel,
    PalletEnded,
    Waits,
}

/// One decode, and the compressed input it is fed from.
pub(super) struct Feeding<D> {
    pub(super) decode: D,
    input: Vec<u8>,
    /// The compressed offset of `input`'s first byte.
    input_at: u64,
}

impl<D> Feeding<D> {
    pub(super) fn new(decode: D) -> Feeding<D> {
        Feeding { decode, input: Vec::new(), input_at: 0 }
    }

    /// Replace the input with the bytes of `stream` from `at`, `want` of them or
    /// what the stream has left, answering how many: none where the read
    /// fails, so a later read of the pass is fed only bytes the stream gave.
    fn pull(&mut self, stream: &dyn Positioned, at: u64, want: usize) -> Result<usize> {
        self.input.resize(want, 0);
        self.input_at = at;
        let read = stream.read_at(at, &mut self.input);
        self.input.truncate(*read.as_ref().unwrap_or(&0));
        Ok(read?)
    }

    /// Replace the input with `bytes`, fetched from `at`.
    #[cfg(any(feature = "http", test))]
    pub(super) fn supply(&mut self, at: u64, bytes: &[u8]) {
        self.input.clear();
        self.input.extend_from_slice(bytes);
        self.input_at = at;
    }
}

impl<D: Decode> Feeding<D> {
    /// Replace the input with the compressed bytes of `stream` from `at`, up to
    /// [`INPUT_CHUNK`] of them and no further than the decode may be fed, `end`
    /// being where the stream ends. A read falling short is where a stream
    /// whose end was unmet ends, which `end` is told, and refused otherwise.
    pub(super) fn refill<C: PassCodec>(
        &mut self,
        stream: &dyn Positioned,
        at: u64,
        end: &mut Option<u64>,
    ) -> Result<()> {
        let limit = self.decode.input_end().or(*end);
        let want = limit.map_or(INPUT_CHUNK, |limit| INPUT_CHUNK.min(limit.saturating_sub(at)));
        let want = usize::try_from(want).map_err(|_| short_read())?;
        let got = self.pull(stream, at, want)?;
        if got < want {
            if limit.is_some() {
                return Err(Error::Io(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    format!("the {} file ended before the length it was opened at", C::CODEC),
                )));
            }
            *end = Some(at + got as u64);
        }
        Ok(())
    }

    /// Decode on into `out[filled..]`, skipping the plaintext before
    /// `offset` through `scratch`, `placed` told of each step a forward pass
    /// places a checkpoint or meets a parcel's start in, stopping the read there
    /// where it says to and any of it is filled, and failing the read
    /// where it fails; a closed pallet's decode stops at the pallet's end,
    /// compared. `end` is where the stream ends, `None` while that is unmet:
    /// the decode then ends only once a read has met it.
    ///
    /// **A decode is fed nothing only where its bytes are all taken, or where
    /// it says a step needs none**: a
    /// codec's decode gathers a piece arriving short across calls, so a step given
    /// some input always moves, and one given none is asked only for
    /// plaintext a block or a task ahead decoded earlier, or to say the input
    /// has ended.
    pub(super) fn fill<C: PassCodec>(
        &mut self,
        offset: u64,
        out: &mut [u8],
        filled: &mut usize,
        end: Option<u64>,
        scratch: &mut [u8],
        mut placed: impl FnMut(&mut D, &Step) -> Result<bool>,
    ) -> Result<Filled> {
        loop {
            let position = self.decode.position();
            let skipping = position < offset;
            if !skipping && *filled == out.len() {
                return Ok(Filled::Full);
            }
            if self.decode.pallet_ended() {
                return Ok(Filled::PalletEnded);
            }
            let at = self.decode.compressed_position();
            let limit = self.decode.input_end().or(end);
            let held_end = self.input_at + self.input.len() as u64;
            let held: &[u8] = if at >= self.input_at && at <= held_end {
                let from = (at - self.input_at) as usize;
                let to = limit.map_or(held_end, |limit| limit.max(at).min(held_end));
                let to = (to - self.input_at) as usize;
                &self.input[from..to]
            } else {
                &[]
            };
            let reaches_end = limit.is_some_and(|limit| at + held.len() as u64 >= limit);
            if held.is_empty() && !reaches_end && !self.decode.steps_without_input() {
                return Ok(Filled::Needs(at));
            }
            let target = if skipping {
                let skip = usize::try_from(offset - position).unwrap_or(usize::MAX);
                let len = skip.min(scratch.len());
                &mut scratch[..len]
            } else {
                &mut out[*filled..]
            };
            let given = held.len();
            let step = self.decode.step(held, target)?;
            if !skipping {
                *filled += step.produced;
            }
            if step.parcel.is_some() && placed(&mut self.decode, &step)? && *filled > 0 {
                return Ok(Filled::Parcel);
            }
            if step.waits {
                return Ok(Filled::Waits);
            }
            if !step.moved {
                if self.decode.pallet_ended() {
                    return Ok(Filled::PalletEnded);
                }
                if reaches_end {
                    return Ok(Filled::Ended);
                }
                if given > 0 {
                    return Err(Error::Io(std::io::Error::other(format!(
                        "{} decode took none of the input it was given",
                        C::A_CODEC
                    ))));
                }
                return Ok(Filled::Needs(at));
            }
        }
    }
}
