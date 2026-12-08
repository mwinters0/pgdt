//! What a checkpoint inside a frame carries besides its offsets, as the
//! bytes its caller keeps for it: the frame's [`Entropy`] in this crate's
//! encoding, then the history (`docs/design/decisions.md`, "D286").
//!
//! The encoding is the repeat offsets, then the Huffman description and the
//! three sequence tables — literal lengths, offsets, match lengths — each a
//! tag and the frame's own bytes, so a table is carried exactly as the frame
//! described it.

use crate::entropy::{Entropy, Table};

/// The shortest encoding: three offsets, no Huffman table, three predefined
/// tables.
pub(crate) const ENTROPY_MIN: usize = 12 + 1 + 3;

/// The longest: a Huffman description of 128 bytes and three tables of 255.
pub(crate) const ENTROPY_MAX: usize = 12 + 1 + 128 + 3 * (2 + 255);

const PREDEFINED: u8 = 0;
const RLE: u8 = 1;
const DESCRIBED: u8 = 2;

/// Appends `entropy`'s encoding to `out`, answering its length.
pub(crate) fn encode(entropy: &Entropy, out: &mut Vec<u8>) -> usize {
    let start = out.len();
    for offset in entropy.repeat_offsets {
        out.extend_from_slice(&offset.to_le_bytes());
    }
    let huffman = entropy.huffman.as_deref().unwrap_or(&[]);
    out.push(u8::try_from(huffman.len()).expect("a Huffman description is at most 128 bytes"));
    out.extend_from_slice(huffman);
    for table in [&entropy.literal_lengths, &entropy.offsets, &entropy.match_lengths] {
        match table {
            Table::Predefined => out.push(PREDEFINED),
            Table::Rle(symbol) => out.extend_from_slice(&[RLE, *symbol]),
            Table::Described(bytes) => {
                out.push(DESCRIBED);
                out.push(u8::try_from(bytes.len()).expect("a table description under 256 bytes"));
                out.extend_from_slice(bytes);
            }
        }
    }
    out.len() - start
}

/// The entropy `bytes` encode, all of them; `None` where they are not one
/// [`encode`] writes.
pub(crate) fn decode(bytes: &[u8]) -> Option<Entropy> {
    let mut at = 0usize;
    let mut take = |n: usize| {
        let field = bytes.get(at..at + n)?;
        at += n;
        Some(field)
    };
    let mut repeat_offsets = [0u32; 3];
    for offset in &mut repeat_offsets {
        *offset = u32::from_le_bytes(take(4)?.try_into().ok()?);
    }
    let len = usize::from(take(1)?[0]);
    let huffman = if len > 0 { Some(take(len)?.to_vec()) } else { None };
    let mut tables = Vec::with_capacity(3);
    for _ in 0..3 {
        tables.push(match take(1)?[0] {
            PREDEFINED => Table::Predefined,
            RLE => Table::Rle(take(1)?[0]),
            DESCRIBED => {
                let len = usize::from(take(1)?[0]);
                Table::Described(take(len)?.to_vec())
            }
            _ => return None,
        });
    }
    if at != bytes.len() {
        return None;
    }
    let [literal_lengths, offsets, match_lengths]: [Table; 3] = tables.try_into().ok()?;
    Some(Entropy { huffman, literal_lengths, offsets, match_lengths, repeat_offsets })
}

#[cfg(test)]
mod tests;
