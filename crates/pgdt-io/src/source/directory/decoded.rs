//! **A directory archive's compressed file read in order**, decoded from its
//! first byte as `pg_restore` reads one (`docs/design/decisions.md`, "D313"):
//! what `toc.dat` and a listing of large objects are read through where they
//! are compressed, neither being an entry's rows.

use std::io::Read;

use pgdt_core::{Error, Result};

use crate::source::compressed::{EntryCodec, EntryStream, HeldIn};

/// How many of the file's bytes are read at a time.
const INPUT: usize = 64 * 1024;

/// **The plaintext of the file `file` reads, compressed by `codec`**, as a
/// [`Read`]: a read failing with what its codec says, carried in the
/// [`std::io::Error`] as [`Error::into_io`] carries one, and the file ending
/// inside its stream failing the read that meets its end.
pub(super) struct Decoded<R> {
    file: R,
    /// The decode, until it has met the stream's end.
    stream: Option<Box<dyn EntryStream>>,
    /// The file's bytes not yet taken, past the first `taken`.
    input: Vec<u8>,
    taken: usize,
    /// Whether the file has ended.
    ended: bool,
}

impl<R: Read> Decoded<R> {
    pub(super) fn new(file: R, codec: EntryCodec) -> Result<Self> {
        let stream = Some(codec.begin(None, HeldIn::File)?);
        Ok(Self { file, stream, input: Vec::new(), taken: 0, ended: false })
    }
}

impl<R: Read> Read for Decoded<R> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        loop {
            let Some(stream) = self.stream.as_mut() else { return Ok(0) };
            let fed = stream.read(&self.input[self.taken..], out).map_err(Error::into_io)?;
            self.taken += fed.consumed;
            if fed.produced > 0 {
                return Ok(fed.produced);
            }
            if fed.consumed > 0 {
                continue;
            }
            // It needs more than it holds.
            if self.ended {
                let stream = self.stream.take().expect("a decode to finish");
                stream.finish().map_err(Error::into_io)?;
                return Ok(0);
            }
            self.input.drain(..self.taken);
            self.taken = 0;
            let held = self.input.len();
            self.input.resize(held + INPUT, 0);
            let read = self.file.read(&mut self.input[held..]);
            self.input.truncate(held + read.as_ref().map_or(0, |read| *read));
            self.ended = read? == 0;
        }
    }
}
