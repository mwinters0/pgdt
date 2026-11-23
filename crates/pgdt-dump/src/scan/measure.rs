//! **A line, or what an `INSERT` run holds at a line's end, as the scanner
//! measures it**: where it starts in the file and its length, a block's
//! longest kept in its record (`docs/design/decisions.md`, "D140").

use pgdt_model::LongestLine;

/// **A data line, or what a run holds at a line's end, where the scanner
/// found it**: its absolute file offset and its length, its line ending
/// included — what a block's record keeps as a [`LongestLine`], relative to
/// the block's first data byte (`docs/design/decisions.md`, "D140").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScannedLine {
    /// Absolute file offset of the line's first byte.
    pub offset: u64,
    /// The line's bytes, its line ending included.
    pub len: u64,
}

impl ScannedLine {
    /// The longer of `earlier` and `later`, which follows it in the file, and
    /// `earlier` where they are as long — so a block's pieces folded in file
    /// order answer what one serial read of the block answers, which measures
    /// each row as this folds it.
    pub fn fold(earlier: Option<Self>, later: Option<Self>) -> Option<Self> {
        match (earlier, later) {
            (Some(earlier), Some(later)) if later.len <= earlier.len => Some(earlier),
            (earlier, None) => earlier,
            (_, later) => later,
        }
    }

    /// This line as the record of the block whose data starts at
    /// `data_offset` keeps it.
    pub fn in_block(self, data_offset: u64) -> LongestLine {
        debug_assert!(self.offset >= data_offset, "a data line starts in its block's data");
        LongestLine { offset: self.offset - data_offset, len: self.len }
    }
}
