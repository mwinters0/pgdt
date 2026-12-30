//! A checkpoint as a zstd-format dictionary: what stock libzstd takes to seed
//! a decode with a frame's entropy, its repeat offsets and its history
//! (`docs/design/decisions.md`, "D283").
//!
//! The layout is RFC 8878, §5, read as `ZSTD_loadDEntropy` reads it: the
//! magic and an ID, the Huffman tree description, the offsets', match
//! lengths' and literal lengths' FSE descriptions in that order, the three
//! repeat offsets, and the content matches may reach into: the window before the
//! checkpoint.

use crate::entropy::{Entropy, Kind, LITERAL_LENGTHS, MATCH_LENGTHS, OFFSETS, Table};
use crate::error::{Error, Result};
use crate::ncount;

/// A zstd-format dictionary's magic.
const MAGIC: u32 = 0xEC30_A437;

/// The ID every checkpoint's dictionary states: the first outside the range
/// RFC 8878 reserves for a registrar. A frame naming no dictionary is never
/// checked against it.
const ID: u32 = 32_768;

/// A Huffman description standing for no table: two symbols of one bit. A
/// frame with no compressed literals section yet cannot reuse a table, so
/// any valid one serves.
const NO_HUFFMAN: [u8; 2] = [128, 0x10];

/// The dictionary resuming a decode at a checkpoint holding `entropy`, over
/// `history`, the window's plaintext before it. A table held as RLE is
/// written as the predefined one, which nothing reads: the first block
/// repeating it is restated (`crate::block`).
pub(crate) fn build(entropy: &Entropy, history: &[u8], window: u64) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(history.len() + 256);
    out.extend_from_slice(&MAGIC.to_le_bytes());
    out.extend_from_slice(&ID.to_le_bytes());
    match &entropy.huffman {
        Some(description) => {
            if huffman_len(description) != Some(description.len()) {
                return Err(Error::Table { table: "Huffman" });
            }
            out.extend_from_slice(description);
        }
        None => out.extend_from_slice(&NO_HUFFMAN),
    }
    table(&mut out, &entropy.offsets, OFFSETS, "offsets")?;
    table(&mut out, &entropy.match_lengths, MATCH_LENGTHS, "match-lengths")?;
    table(&mut out, &entropy.literal_lengths, LITERAL_LENGTHS, "literal-lengths")?;
    let mut reach = 0;
    // Deficiency register: `deficiency: KD232` — libzstd bounds a match by its
    // buffer and dictionary, not by the frame's declared window (a frame
    // declaring 1 KiB with a match 2000 back decodes whole), and the walker
    // records the offset it leaves, so a checkpoint after such a match, its offset
    // still one of the three, is placed and its resume refused here, a cache whose last checkpoint it is
    // read as another file's. **(c) unowned**; promoted by such a frame from a
    // real writer.
    for offset in entropy.repeat_offsets {
        if offset == 0 || u64::from(offset) > window {
            return Err(Error::RepeatOffset { offset });
        }
        out.extend_from_slice(&offset.to_le_bytes());
        reach = reach.max(offset as usize);
    }
    // libzstd holds every repeat offset to the content's length. One reaching
    // before the frame's start is one the frame never matches at, so what
    // stands there is padding.
    out.resize(out.len() + reach.saturating_sub(history.len()), 0);
    out.extend_from_slice(history);
    Ok(out)
}

/// One FSE table's description: as the frame wrote it, or the predefined
/// distribution's.
fn table(out: &mut Vec<u8>, table: &Table, kind: Kind, name: &'static str) -> Result<()> {
    match table {
        Table::Predefined | Table::Rle(_) => {
            out.extend(ncount::describe(kind.predefined, kind.predefined_log))
        }
        Table::Described(bytes) => match ncount::measure(bytes, kind.max_symbol, kind.max_log) {
            Some(read) if read.len == bytes.len() => out.extend_from_slice(bytes),
            _ => return Err(Error::Table { table: name }),
        },
    }
    Ok(())
}

/// A Huffman tree description's length, read off its header byte: the
/// compressed weights' size below 128, a count of 4-bit weights above.
pub(crate) fn huffman_len(description: &[u8]) -> Option<usize> {
    let header = usize::from(*description.first()?);
    Some(if header < 128 { 1 + header } else { 1 + (header - 127).div_ceil(2) })
}
