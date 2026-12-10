//! A frame's decode resumed at one of its block boundaries, by stock libzstd
//! seeded with a dictionary the checkpoint becomes
//! (`docs/design/decisions.md`, "D283").

use zstd_safe::{DCtx, DParameter, InBuffer, OutBuffer};

use crate::block::{self, Fault, HEADER_LEN, RleSymbols};
use crate::entropy::{Entropy, Table};
use crate::error::{self, Error, Result};
use crate::{dictionary, frame};

/// The largest window log libzstd decodes unasked (`ZSTD_WINDOWLOG_LIMIT_DEFAULT`).
const WINDOW_LOG_UNASKED: u32 = 27;

/// A decode resumed at a block boundary: fed the frame's bytes from the
/// boundary's block on, it writes the plaintext the uninterrupted decode
/// wrote from there.
///
/// It is given what the frame carries across the boundary — the frame's
/// window, the [`Entropy`] in effect, and the plaintext before it — and
/// nothing else, so it decodes on whatever thread and over whatever transport
/// its caller has. It is fed no further than the frame's last block: what
/// follows a frame, its checksum included, is not a block.
pub struct Resume {
    dctx: DCtx<'static>,
    /// Bytes owed to libzstd before the caller's: the frame header the resume
    /// opens with, then each block a watch has gathered.
    staged: Vec<u8>,
    staged_at: usize,
    /// Present until the first block carrying sequences has been staged,
    /// where the checkpoint holds a table as RLE.
    watch: Option<Watch>,
    /// Bytes taken from the caller.
    fed: u64,
    /// Whether libzstd's last step filled the room it was given, so may hold
    /// plaintext it has not written: libzstd refuses a run of steps that
    /// neither take nor write, so a step with no input is made only then.
    owed: bool,
}

/// The blocks a resume gathers whole until one carries sequences, restating
/// it (`crate::block`).
struct Watch {
    rle: RleSymbols,
    block: Vec<u8>,
    block_max: usize,
    /// Where the block being gathered starts, counted from the checkpoint.
    block_at: u64,
}

/// What one [`Resume::read`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    /// Bytes of input taken.
    pub consumed: usize,
    /// Bytes of plaintext written.
    pub produced: usize,
}

impl Resume {
    /// A resume at a block boundary of a frame whose window is `window`
    /// bytes, where the frame's decode held `entropy`, after `history`: the
    /// plaintext before the boundary, of which the window's worth at its end
    /// is kept and any more ignored.
    pub fn new(window: u64, entropy: &Entropy, history: &[u8]) -> Result<Resume> {
        let header = frame::Header::declaring(window)?;
        let start =
            usize::try_from(window).map_or(0, |window| history.len().saturating_sub(window));
        let dictionary = dictionary::build(entropy, &history[start..], window)?;
        let mut dctx = DCtx::create();
        if header.window_log > WINDOW_LOG_UNASKED {
            dctx.set_parameter(DParameter::WindowLogMax(header.window_log)).map_err(error::zstd)?;
        }
        dctx.load_dictionary(&dictionary).map_err(error::zstd)?;
        let rle =
            [&entropy.literal_lengths, &entropy.offsets, &entropy.match_lengths].map(|table| {
                match table {
                    Table::Rle(symbol) => Some(*symbol),
                    Table::Predefined | Table::Described(_) => None,
                }
            });
        let watch = rle.iter().any(Option::is_some).then(|| Watch {
            rle,
            block: Vec::new(),
            block_max: header.block_max(),
            block_at: 0,
        });
        Ok(Resume { dctx, staged: header.bytes.to_vec(), staged_at: 0, watch, fed: 0, owed: false })
    }

    /// Takes what it can of `input`, the frame's next bytes, and writes what
    /// plaintext it can into `out`. A read taking and writing nothing has
    /// nothing more to write until it is given more input or more room.
    pub fn read(&mut self, input: &[u8], out: &mut [u8]) -> Result<Progress> {
        let mut progress = Progress::default();
        loop {
            if self.staged_at < self.staged.len() {
                let (taken, written) =
                    self.decode(StagedOr::Staged, &mut out[progress.produced..])?;
                self.staged_at += taken;
                progress.produced += written;
                if self.staged_at < self.staged.len() {
                    return Ok(progress);
                }
                self.staged.clear();
                self.staged_at = 0;
            }
            let rest = &input[progress.consumed..];
            let Some(watch) = &mut self.watch else {
                if rest.is_empty() && !self.owed {
                    return Ok(progress);
                }
                let (taken, written) =
                    self.decode(StagedOr::Input(rest), &mut out[progress.produced..])?;
                progress.consumed += taken;
                progress.produced += written;
                self.fed += taken as u64;
                return Ok(progress);
            };
            let taken = watch.gather(rest)?;
            progress.consumed += taken;
            self.fed += taken as u64;
            let Some(header) =
                watch.header().filter(|header| watch.block.len() == HEADER_LEN + header.body_len())
            else {
                // Every byte of input is taken; what libzstd holds is still owed.
                if self.owed {
                    let (_, written) =
                        self.decode(StagedOr::Input(&[]), &mut out[progress.produced..])?;
                    progress.produced += written;
                }
                return Ok(progress);
            };
            let settled = block::restate(
                header,
                &watch.block[HEADER_LEN..],
                watch.rle,
                watch.block_max,
                &mut self.staged,
            )
            .map_err(|fault| match fault {
                Fault::Malformed(reason) => Error::Block { offset: watch.block_at, reason },
                Fault::TooLarge => Error::Restated { offset: watch.block_at },
            })?;
            if settled || header.last() {
                self.watch = None;
            } else {
                watch.block.clear();
                watch.block_at = self.fed;
            }
        }
    }
}

impl Watch {
    /// Takes what the block being gathered still lacks of `input`. A block
    /// stating more than its frame admits is refused before its body is
    /// gathered, so none held outgrows the frame's largest.
    fn gather(&mut self, input: &[u8]) -> Result<usize> {
        let mut taken = block::gather(&mut self.block, input, HEADER_LEN);
        if self.block.len() < HEADER_LEN {
            return Ok(taken);
        }
        let header = self
            .header()
            .ok_or(Error::Block { offset: self.block_at, reason: "the reserved block type" })?;
        if header.size() > self.block_max {
            return Err(Error::Block {
                offset: self.block_at,
                reason: "a block past its frame's largest",
            });
        }
        taken += block::gather(&mut self.block, &input[taken..], HEADER_LEN + header.body_len());
        Ok(taken)
    }

    fn header(&self) -> Option<block::Header> {
        block::Header::parse(self.block.get(..HEADER_LEN)?.try_into().ok()?)
    }
}

/// What one step of the decode is fed.
enum StagedOr<'a> {
    Staged,
    Input(&'a [u8]),
}

impl Resume {
    /// One step of libzstd's streaming decode.
    fn decode(&mut self, from: StagedOr<'_>, out: &mut [u8]) -> Result<(usize, usize)> {
        let input = match from {
            StagedOr::Staged => &self.staged[self.staged_at..],
            StagedOr::Input(input) => input,
        };
        let room = out.len();
        let mut input = InBuffer::around(input);
        let mut output = OutBuffer::around(out);
        self.dctx.decompress_stream(&mut output, &mut input).map_err(error::zstd)?;
        if room > 0 {
            self.owed = output.pos() == room;
        }
        Ok((input.pos(), output.pos()))
    }
}
