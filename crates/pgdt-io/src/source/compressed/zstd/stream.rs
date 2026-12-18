//! An archive entry's zstd stream, decoded by the forward pass a file's is, a
//! frame its run's floor cannot hold the decode of refused at its header.

use pgdt_core::Result;

use super::super::stream::{EntryStream, Fed, NO_CHECKPOINTS, StreamBound};
use super::{widest_window, zstd_error};

/// What a decode of a stream opening with `head` holds: what the window its
/// frame declares sizes, or where `head` is no header, what one of none does.
pub(crate) fn stream_bytes(head: &[u8]) -> u64 {
    let window = pgdt_zstd_seek::Descriptor::read(head, 0).map_or(0, |first| first.window);
    pgdt_zstd_seek::decoder_bytes(window)
}

/// A decode of one entry's stream, and what it is held to.
pub(crate) struct ZstdStream {
    forward: pgdt_zstd_seek::Forward,
    bound: Option<StreamBound>,
}

impl ZstdStream {
    /// A decode from the stream's first byte, refusing a frame whose decode
    /// `bound` cannot hold beside the one a reader is charged
    /// (`docs/design/decisions.md`, "D289", "D306").
    pub(crate) fn new(bound: Option<StreamBound>) -> Self {
        let mut forward =
            pgdt_zstd_seek::Forward::new(pgdt_zstd_seek::Spacing::uniform(NO_CHECKPOINTS));
        forward.limit_window(bound.as_ref().map(|bound| {
            let holds = bound.charged.saturating_add(bound.floor.holds());
            widest_window(0, |window| decode_bytes(bound, window) <= holds)
        }));
        Self { forward, bound }
    }
}

/// What a reader decoding a frame declaring `window` holds, all that is beside
/// the decoder counted.
fn decode_bytes(bound: &StreamBound, window: u64) -> u64 {
    pgdt_zstd_seek::decoder_bytes(window).saturating_add(bound.beside)
}

impl EntryStream for ZstdStream {
    fn position(&self) -> u64 {
        self.forward.position()
    }

    fn read(&mut self, input: &[u8], out: &mut [u8]) -> Result<Fed> {
        loop {
            let step =
                self.forward.read(input, out).map_err(|cause| match (&cause, &self.bound) {
                    (pgdt_zstd_seek::Error::WindowCeiling { window, .. }, Some(bound)) => {
                        let (at, needs) =
                            (bound.at.at(self.forward.position()), decode_bytes(bound, *window));
                        bound.floor.wider_decode_refusal(at, needs, bound.charged)
                    }
                    _ => zstd_error(cause),
                })?;
            let fed = Fed { consumed: step.progress.consumed, produced: step.progress.produced };
            if fed != Fed::default() || step.checkpoint.is_none() {
                return Ok(fed);
            }
        }
    }

    fn finish(self: Box<Self>) -> Result<()> {
        self.forward.finish().map(drop).map_err(zstd_error)
    }
}
