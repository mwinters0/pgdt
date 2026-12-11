//! What decodes a frame's blocks: libzstd fed the frame from its header, or a
//! [`Resume`] entered at a checkpoint inside it.

use zstd_safe::{DCtx, DParameter, InBuffer, OutBuffer, ResetDirective};

use crate::entropy::Entropy;
use crate::error::{Error, Result};
use crate::frame::{Descriptor, WINDOW_LOG_MAX};
use crate::resume::Resume;

pub(super) enum Decoder {
    /// Fed the frame's own header, so libzstd compares its checksum, and its
    /// content size but beside an empty last block; `hint` is its last answer, zero once the frame has ended.
    Whole { context: DCtx<'static>, hint: usize },
    /// Entered inside the frame, its checksum unread.
    Resumed(Resume),
}

/// A context decoding any window this crate reads: the charge a caller
/// places on a decode is its, made before the frame is read.
pub(super) fn context() -> DCtx<'static> {
    let mut context = DCtx::create();
    context
        .set_parameter(DParameter::WindowLogMax(WINDOW_LOG_MAX))
        .expect("libzstd decodes the largest window a 64-bit target admits");
    context
}

impl Decoder {
    /// A decode of the frame whose header `header` holds, at `at`.
    pub(super) fn whole(mut context: DCtx<'static>, header: &[u8], at: u64) -> Result<Decoder> {
        let refused = |code| Error::Header { offset: at, reason: zstd_safe::get_error_name(code) };
        context.reset(ResetDirective::SessionOnly).map_err(refused)?;
        let mut input = InBuffer::around(header);
        let mut output = OutBuffer::around(&mut [][..]);
        let hint = context.decompress_stream(&mut output, &mut input).map_err(refused)?;
        if input.pos() != header.len() {
            return Err(Error::Header { offset: at, reason: "libzstd reads it as longer" });
        }
        Ok(Decoder::Whole { context, hint })
    }

    /// A decode entered inside a frame of `descriptor` at a block boundary
    /// carrying `entropy`, after `history`.
    pub(super) fn resumed(
        descriptor: &Descriptor,
        entropy: &Entropy,
        history: &[u8],
    ) -> Result<Decoder> {
        Ok(Decoder::Resumed(Resume::new(descriptor.resume_window(), entropy, history)?))
    }

    /// Feeds `input`, the rest of the block at `at`, writing what it decodes
    /// into `out`: what was taken and what written.
    pub(super) fn feed(&mut self, input: &[u8], out: &mut [u8], at: u64) -> Result<(usize, usize)> {
        match self {
            Decoder::Whole { context, hint } => {
                let mut input = InBuffer::around(input);
                let mut output = OutBuffer::around(out);
                *hint = context.decompress_stream(&mut output, &mut input).map_err(|code| {
                    Error::Block { offset: at, reason: zstd_safe::get_error_name(code) }
                })?;
                Ok((input.pos(), output.pos()))
            }
            Decoder::Resumed(resume) => {
                let progress = resume.read(input, out).map_err(|e| match e {
                    Error::Zstd { message } => Error::Block { offset: at, reason: message },
                    Error::Block { reason, .. } => Error::Block { offset: at, reason },
                    Error::Restated { .. } => Error::Restated { offset: at },
                    other => other,
                })?;
                Ok((progress.consumed, progress.produced))
            }
        }
    }

    /// The frame has ended at `offset`, `checksum` the bytes after its last
    /// block: libzstd compares them where it read the frame from its header,
    /// and its context is handed back for the next.
    pub(super) fn finish(self, checksum: &[u8], offset: u64) -> Result<Option<DCtx<'static>>> {
        let Decoder::Whole { mut context, mut hint } = self else {
            return Ok(None);
        };
        let refused = |code| Error::Block { offset, reason: zstd_safe::get_error_name(code) };
        if hint != 0 {
            let mut input = InBuffer::around(checksum);
            let mut output = OutBuffer::around(&mut [][..]);
            hint = context.decompress_stream(&mut output, &mut input).map_err(refused)?;
            if input.pos() != checksum.len() {
                hint = 1;
            }
        }
        if hint != 0 {
            return Err(Error::Block { offset, reason: "libzstd reads the frame as going on" });
        }
        Ok(Some(context))
    }
}
