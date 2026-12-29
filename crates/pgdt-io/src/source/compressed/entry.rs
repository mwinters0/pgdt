//! The first pass over an archive's entry, by its codec: begun over the
//! entry's stream with nothing known of it, what a reader running one is
//! charged, and which of its refusals is the stream ending inside itself
//! (`docs/design/decisions.md`, "D333").

use std::sync::Arc;

use pgdt_core::{Error, Result};

use super::first_pass::{Feed, Named};
use super::index::{RECOGNITION_BYTES, Skippable};
use super::zstd::{FrameHead, ZSTD_HEADER_MAX};
use super::{EntryCodec, GzipFirstPass, HeldIn, Lz4FirstPass, ZlibFirstPass, ZstdFirstPass};
use super::{deflate, lz4, zstd};
use crate::source::ByteRangeSource;
use crate::source::holdings::{EntryCharge, Holdings};
use crate::source::positioned::Positioned;

/// How many of a stream's first bytes its first frame's header is read from.
const HEAD: usize =
    if ZSTD_HEADER_MAX > RECOGNITION_BYTES { ZSTD_HEADER_MAX } else { RECOGNITION_BYTES };

/// A zstd stream's first bytes, its first frame's header behind any skippable
/// frames.
struct Head {
    leading: Vec<u8>,
    behind: Vec<u8>,
    behind_at: u64,
}

impl Head {
    fn read(stream: &dyn Positioned) -> Result<Head> {
        let mut leading = vec![0; HEAD];
        let read = stream.read_at(0, &mut leading)?;
        leading.truncate(read);
        let end = stream.size()?.unwrap_or(u64::MAX);
        let (behind_at, behind) =
            Skippable::read_behind(&leading, end, |at, head| stream.read_at(at, head))?;
        Ok(Head { leading, behind, behind_at })
    }

    /// Where the first frame begins: at the first byte where nothing
    /// skippable leads, whatever those bytes are, their header's refusal
    /// saying it.
    fn frame(&self) -> FrameHead<'_> {
        let behind = if self.behind.is_empty() { &self.leading } else { &self.behind };
        FrameHead { leading: &self.leading, behind, behind_at: self.behind_at }
    }
}

impl EntryCodec {
    /// **A first pass over the entry whose `stream` is held in `held`**, which
    /// says how a gzip one is framed ([`HeldIn`]), called `named` and built over
    /// `owner`, its windows kept where the dump says, a zstd one's frames
    /// charged a decode of `decoder` bytes, any other's its codec's constant.
    ///
    /// **It is told no length**, meeting the stream's end, but for a gzip
    /// file's, which is cut into the reaches its tasks decode ahead
    /// (`docs/design/decisions.md`, "D331").
    ///
    /// # Errors
    ///
    /// The stream's where its first bytes do not read, and a zstd header's
    /// refusal.
    pub(crate) fn first_pass(
        self,
        held: HeldIn,
        named: Named,
        stream: Arc<dyn Positioned>,
        owner: &Holdings,
        decoder: u64,
    ) -> Result<Arc<dyn ByteRangeSource>> {
        let store = owner.dump().windows();
        let feed = |stream| Feed::Pulled { stream, owner: owner.clone() };
        Ok(match self {
            Self::Gzip => match held {
                HeldIn::Chunks => {
                    Arc::new(ZlibFirstPass::fresh(named, feed(stream), None, &store)?)
                }
                HeldIn::File => {
                    let stored = stream.size()?.expect("a gzip file states its length");
                    Arc::new(GzipFirstPass::fresh(named, feed(stream), stored, &store)?)
                }
            },
            Self::Lz4 => Arc::new(Lz4FirstPass::fresh(named, feed(stream), None, &store)),
            Self::Zstd => {
                let head = Head::read(&*stream)?;
                let feed = feed(stream);
                Arc::new(ZstdFirstPass::of_entry(named, feed, head.frame(), decoder, &store)?)
            }
        })
    }

    /// **What a reader running a first pass over an entry holds**, `stream`
    /// the first of an archive's under this codec, each held in `held`, and
    /// `longest` how many bytes the longest is stored in: zstd's by the window
    /// its first frame declares, and the least where there is no `stream` or it
    /// does not read, the read of its rows saying why; and a gzip file's by
    /// whether any is long enough that a task decodes ahead of the frontier.
    pub(crate) fn pass_charge(
        self,
        held: HeldIn,
        stream: Option<&dyn Positioned>,
        longest: u64,
    ) -> EntryCharge {
        let sizing = match self {
            Self::Gzip => match held {
                HeldIn::Chunks => deflate::serial_sizing(),
                HeldIn::File => deflate::pass_sizing(longest),
            },
            Self::Lz4 => lz4::pass_sizing(),
            Self::Zstd => {
                let window = |stream| Ok(Head::read(stream)?.frame().descriptor()?.window);
                let read = stream.map(window).and_then(Result::ok);
                zstd::pass_sizing(read.unwrap_or(0))
            }
        };
        match sizing.each() {
            Some(each) => EntryCharge::tasking(sizing.pass_bytes, each, sizing.decoder_bytes),
            None => EntryCharge::passing(sizing.pass_bytes, sizing.decoder_bytes),
        }
    }

    /// **How many reaches a first pass over a file of its own**, `stored` bytes
    /// long, is cut into: one but for a gzip file, the only pass with tasks
    /// ahead of its frontier. What a dump is told of each such entry
    /// ([`OpenedDump::expect_passes`](crate::OpenedDump::expect_passes)).
    pub fn pass_reaches(self, stored: u64) -> u64 {
        match self {
            Self::Gzip => deflate::pass_sizing(stored).reaches,
            Self::Lz4 | Self::Zstd => 1,
        }
    }
}

/// Whether `error` is a codec's stream ending inside itself, or before it
/// began.
pub(crate) fn ends_inside(error: &Error) -> bool {
    deflate::ends_inside(error) || lz4::ends_inside(error) || zstd::ends_inside(error)
}

#[cfg(test)]
mod tests;
