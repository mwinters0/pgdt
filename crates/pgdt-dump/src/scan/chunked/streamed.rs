//! **A row a read loop reads through without holding it**: what its end
//! needs of the bytes that went by, and the fields they held, handed to its
//! reader's fold as they pass where it folds them
//! (`docs/design/decisions.md`, "D138").

use super::line::CarriedLine;
use crate::scan::EndingScan;
use crate::scan::RowEnding;
use pgdt_core::internal::delimiters;

/// **What a reader folds a streamed row's fields into**, as its bytes go by
/// ([`ChunkCarry`](super::ChunkCarry)): each run of a field's bytes in order, its index
/// beside it, a delimiter never among them — scanning, no decoding. The
/// carry strips the row's line ending as a [`Row`](crate::scan::Row)'s `raw`
/// strips it, so a fold sees the bytes a held row's fields hold.
pub trait FieldFold: Send {
    /// Whether field `field` is wanted whole: the carry then holds it and
    /// hands it over once, as its last bytes.
    fn holds(&self, field: usize) -> bool;
    /// A streamed row begins, its first byte at file offset `offset`, ahead
    /// of any of its fields' bytes.
    fn begin_row(&mut self, offset: u64);
    /// The next `bytes` of field `field`, `ends` where they are its last.
    fn fold(&mut self, field: usize, bytes: &[u8], ends: bool);
    /// The row ends, `fields` wide, its last field's end folded already.
    fn end_row(&mut self, fields: usize);
}

/// A row a read loop reads through without holding ([`ChunkCarry`](super::ChunkCarry)): what
/// its end needs of the bytes that went by, and how many fields they held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamedLine {
    /// The row's bytes so far, an LF that ends it included.
    pub(super) len: u64,
    /// How the bytes before its LF end.
    ending: EndingScan,
    /// Whether an LF has ended it, rather than the file's end or nothing yet.
    terminated: bool,
    /// The fields its bytes so far hold: one past its delimiters, as
    /// `pgdt_core::split_fields` counts them, so a reader holding the row to
    /// its header's width needs none of its bytes.
    fields: usize,
    /// Whether the bytes folded so far stop short of a CR no backslash
    /// escapes, the last byte read: the row's own if more follow it, and
    /// stripped if the row ends there, as a held row's is.
    pub(super) cr: bool,
}

impl Default for StreamedLine {
    fn default() -> Self {
        Self { len: 0, ending: EndingScan::default(), terminated: false, fields: 1, cr: false }
    }
}

impl StreamedLine {
    /// The row's bytes, its LF included where one ended it.
    pub fn bytes(&self) -> u64 {
        self.len
    }

    /// How the row ends, as `RowEnding::of` reads its bytes before the LF.
    pub fn ending(&self) -> RowEnding {
        self.ending.ending()
    }

    /// Whether an LF ended the row: `false` only for one the file's end did.
    pub fn terminated(&self) -> bool {
        self.terminated
    }

    /// The row's fields, as `pgdt_core::split_fields` counts its line's: a
    /// raw tab is a delimiter wherever it lies, and neither a CR nor an LF
    /// is one.
    pub fn fields(&self) -> usize {
        self.fields
    }

    /// Fold in the row's next bytes, `bytes` of a chunk up to and including
    /// the LF ending it where `terminated`, handing its fields' to `fold`.
    pub(super) fn read<'f>(
        &mut self,
        bytes: &[u8],
        terminated: bool,
        fold: Option<&mut (dyn FieldFold + 'f)>,
        field: &mut CarriedLine,
    ) {
        let before = if terminated { &bytes[..bytes.len() - 1] } else { bytes };
        match fold {
            Some(fold) => self.fold(before, fold, field),
            None => self.fields += delimiters(before),
        }
        self.ending.feed(before);
        self.len += bytes.len() as u64;
        self.terminated = terminated;
    }

    /// Hand `before`'s fields to `fold`, a CR ending them held back until
    /// the next byte says whether it ends the row.
    fn fold(&mut self, before: &[u8], fold: &mut dyn FieldFold, field: &mut CarriedLine) {
        if before.is_empty() {
            return;
        }
        if std::mem::take(&mut self.cr) {
            self.fold_run(b"\r", fold, field);
        }
        let run = match before.split_last() {
            Some((b'\r', head)) if !self.ending.escapes(head) => {
                self.cr = true;
                head
            }
            _ => before,
        };
        self.fold_run(run, fold, field);
    }

    /// Hand `run`'s fields to `fold`, counting its delimiters.
    fn fold_run(&mut self, run: &[u8], fold: &mut dyn FieldFold, field: &mut CarriedLine) {
        let mut start = 0;
        for tab in memchr::memchr_iter(b'\t', run) {
            self.fold_field(&run[start..tab], true, fold, field);
            self.fields += 1;
            start = tab + 1;
        }
        self.fold_field(&run[start..], false, fold, field);
    }

    /// Hand `fold` the next `bytes` of the row's current field, holding a
    /// field it holds whole until `ends`.
    fn fold_field(
        &self,
        bytes: &[u8],
        ends: bool,
        fold: &mut dyn FieldFold,
        field: &mut CarriedLine,
    ) {
        let index = self.fields - 1;
        if fold.holds(index) {
            field.extend(bytes);
            if ends {
                fold.fold(index, field.bytes(), true);
                field.clear();
            }
        } else if ends || !bytes.is_empty() {
            fold.fold(index, bytes, ends);
        }
    }

    /// End the row for `fold`: a CR held back is its ending, stripped.
    pub(super) fn end<'f>(
        &mut self,
        fold: Option<&mut (dyn FieldFold + 'f)>,
        field: &mut CarriedLine,
    ) {
        if let Some(fold) = fold {
            self.cr = false;
            self.fold_field(&[], true, fold, field);
            fold.end_row(self.fields);
        }
    }
}
