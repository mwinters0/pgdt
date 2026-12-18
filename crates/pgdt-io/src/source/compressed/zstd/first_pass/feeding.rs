//! One decode of the pass and the compressed input it is fed from: the
//! frontier's forward pass, or a decode behind it, each filling a read from
//! what it holds and saying where it needs more.

use pgdt_core::{Error, Result};

use super::super::super::{INPUT_CHUNK, short_read};
use super::super::zstd_error;

/// What filling a read left its decode at: the pass's `Served`, and the end of
/// a closed pallet, past which the read goes on in the next pallet's decode.
pub(super) enum Filled {
    Full,
    Needs(u64),
    Ended,
    PalletEnded,
}

/// One step of a decode, as [`Feeding::fill`] drives either kind.
pub(super) struct Step {
    /// Plaintext bytes written.
    pub(super) produced: usize,
    /// The compressed offset of the checkpoint the step placed, if it did.
    pub(super) checkpoint: Option<u64>,
    /// Whether the step moved the decode at all; one that did not needs more
    /// input than it was given.
    pub(super) moved: bool,
}

/// A decode [`Feeding`] feeds: the frontier, or the decode behind it.
pub(super) trait Decode {
    fn position(&self) -> u64;
    fn compressed_position(&self) -> u64;
    /// Where the compressed bytes this decode may be fed end.
    fn input_end(&self, stored_size: u64) -> u64;
    fn step(&mut self, input: &[u8], out: &mut [u8]) -> Result<Step>;
    /// Whether it is a closed pallet decoded to its end and compared.
    fn pallet_ended(&self) -> bool;
}

impl Decode for pgdt_zstd_seek::Forward {
    fn position(&self) -> u64 {
        pgdt_zstd_seek::Forward::position(self)
    }

    fn compressed_position(&self) -> u64 {
        pgdt_zstd_seek::Forward::compressed_position(self)
    }

    fn input_end(&self, stored_size: u64) -> u64 {
        stored_size
    }

    fn step(&mut self, input: &[u8], out: &mut [u8]) -> Result<Step> {
        let step = self.read(input, out).map_err(zstd_error)?;
        let checkpoint = step.checkpoint.map(|c| c.offset);
        let moved = checkpoint.is_some() || step.progress != pgdt_zstd_seek::Progress::default();
        Ok(Step { produced: step.progress.produced, checkpoint, moved })
    }

    fn pallet_ended(&self) -> bool {
        false
    }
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

    /// Replace the input with the compressed bytes from `at`, up to
    /// [`INPUT_CHUNK`] of them and no further than `end`, read by `read`.
    pub(super) fn refill(
        &mut self,
        at: u64,
        end: u64,
        read: impl FnOnce(&mut [u8]) -> Result<usize>,
    ) -> Result<()> {
        let want =
            usize::try_from(INPUT_CHUNK.min(end.saturating_sub(at))).map_err(|_| short_read())?;
        self.input.resize(want, 0);
        let got = read(&mut self.input)?;
        if got < want {
            return Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "the zstd file ended before the length it was opened at",
            )));
        }
        self.input_at = at;
        Ok(())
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
    /// Decode on into `out[filled..]`, skipping the plaintext before
    /// `offset` through `scratch`, `placed` told of each checkpoint a forward
    /// pass places and its compressed offset, and failing the read where it fails; a closed pallet's
    /// decode stops at the pallet's end, compared.
    ///
    /// **A decode is fed nothing only where its bytes are all taken**: a zstd
    /// decode gathers a piece arriving short across calls, so a step given
    /// some input always moves, and one given none is asked only for
    /// plaintext a block decoded earlier, or to say the input has ended.
    pub(super) fn fill(
        &mut self,
        offset: u64,
        out: &mut [u8],
        filled: &mut usize,
        stored_size: u64,
        scratch: &mut [u8],
        mut placed: impl FnMut(&mut D, u64) -> Result<()>,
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
            let limit = self.decode.input_end(stored_size);
            let held_end = self.input_at + self.input.len() as u64;
            let held: &[u8] = if at >= self.input_at && at <= held_end {
                let from = (at - self.input_at) as usize;
                let to = (limit.max(at).min(held_end) - self.input_at) as usize;
                &self.input[from..to]
            } else {
                &[]
            };
            let reaches_end = at + held.len() as u64 >= limit;
            if held.is_empty() && !reaches_end {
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
            if let Some(at) = step.checkpoint {
                placed(&mut self.decode, at)?;
            }
            if !step.moved {
                if self.decode.pallet_ended() {
                    return Ok(Filled::PalletEnded);
                }
                if reaches_end {
                    return Ok(Filled::Ended);
                }
                if given > 0 {
                    return Err(Error::Io(std::io::Error::other(
                        "a zstd decode took none of the input it was given",
                    )));
                }
                return Ok(Filled::Needs(at));
            }
        }
    }
}
