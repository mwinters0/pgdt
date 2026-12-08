//! The walker: what one block changes of the state its frame carries across
//! a block boundary, and how much plaintext it decodes to, read from its
//! bytes beside libzstd's decode of them (`docs/design/decisions.md`,
//! "D286").
//!
//! **It decides where a checkpoint lies and what it carries, never what a
//! plaintext byte is.** No literal is decoded: a literals section is read to
//! its Huffman description and its regenerated size, a sequences section to
//! its tables and through its bitstream for the lengths and the repeat
//! offsets. Every table is kept as the bytes the frame wrote, so what the
//! walk hands a resume is the frame's own description of it.

mod sequences;

use crate::block::{self, BlockType};
use crate::dictionary::huffman_len;
use crate::entropy::{Entropy, Kind, LITERAL_LENGTHS, MATCH_LENGTHS, OFFSETS, Table};
use crate::ncount;

use sequences::DTable;

pub(crate) use block::Fault;

/// What one block is, to a walk of its frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Walked {
    /// The plaintext the block decodes to.
    pub(crate) plaintext: u64,
    /// Whether it carries sequences: the first after a checkpoint that does
    /// is the block a resume there restates.
    pub(crate) sequences: bool,
    /// Its length were each repeat of a table the state before it held as
    /// RLE restated, as a resume at the boundary before it restates it.
    pub(crate) restated: usize,
}

/// What a walk keeps between blocks so as not to allocate per block.
#[derive(Debug, Default)]
pub(crate) struct Scratch {
    norm: Vec<i16>,
    tables: [DTable; 3],
}

/// The tables in a sequences section's order, each with the bit its mode
/// starts at in the modes byte.
const TABLES: [(u32, Kind); 3] = [(6, LITERAL_LENGTHS), (4, OFFSETS), (2, MATCH_LENGTHS)];

/// Walks the block `header` and `body` make, moving `entropy` from the state
/// before it to the state after.
pub(crate) fn walk(
    header: block::Header,
    body: &[u8],
    entropy: &mut Entropy,
    scratch: &mut Scratch,
) -> Result<Walked, Fault> {
    let kind = header.kind();
    if kind != BlockType::Compressed {
        let plaintext = header.size() as u64;
        return Ok(Walked { plaintext, sequences: false, restated: body.len() });
    }
    let literals = literals(body, entropy)?;
    let section = &body[literals.len..];
    let first = *section.first().ok_or(Fault::Malformed("no sequences section"))?;
    let (count, count_len) = match first {
        0 => {
            if section.len() != 1 {
                return Err(Fault::Malformed("bytes after a sequences section of none"));
            }
            let plaintext = literals.regenerated;
            return Ok(Walked { plaintext, sequences: false, restated: body.len() });
        }
        1..=127 => (usize::from(first), 1),
        255 => {
            let bytes =
                section.get(1..3).ok_or(Fault::Malformed("a sequence count past the block"))?;
            (usize::from(u16::from_le_bytes([bytes[0], bytes[1]])) + 0x7F00, 3)
        }
        _ => {
            let low = *section.get(1).ok_or(Fault::Malformed("a sequence count past the block"))?;
            ((usize::from(first) - 128) << 8 | usize::from(low), 2)
        }
    };
    let modes = *section.get(count_len).ok_or(Fault::Malformed("no symbol compression modes"))?;
    if modes & 3 != 0 {
        return Err(Fault::Malformed("the symbol compression modes' reserved bits are set"));
    }
    let mut at = count_len + 1;
    let mut restated = body.len();
    for (t, (shift, kind)) in TABLES.into_iter().enumerate() {
        let held = match t {
            0 => &mut entropy.literal_lengths,
            1 => &mut entropy.offsets,
            _ => &mut entropy.match_lengths,
        };
        match (modes >> shift) & 3 {
            0 => *held = Table::Predefined,
            1 => {
                let symbol =
                    *section.get(at).ok_or(Fault::Malformed("an RLE symbol past the block"))?;
                if usize::from(symbol) > kind.max_symbol {
                    return Err(Fault::Malformed("an RLE symbol past its table"));
                }
                at += 1;
                *held = Table::Rle(symbol);
            }
            2 => {
                let rest = section
                    .get(at..)
                    .ok_or(Fault::Malformed("a table description past the block"))?;
                let described = ncount::measure(rest, kind.max_symbol, kind.max_log)
                    .ok_or(Fault::Malformed("a table description that does not parse"))?;
                *held = Table::Described(rest[..described.len].to_vec());
                at += described.len;
            }
            _ => {
                if matches!(held, Table::Rle(_)) {
                    restated += 1;
                }
            }
        }
        build(held, kind, &mut scratch.norm, &mut scratch.tables[t])?;
    }
    let stream = section.get(at..).ok_or(Fault::Malformed("a table description past the block"))?;
    let [ll, of, ml] = &scratch.tables;
    let sums = sequences::decode(stream, count, [ll, of, ml], &mut entropy.repeat_offsets)?;
    if sums.literals > literals.regenerated {
        return Err(Fault::Malformed("sequences copying more literals than the section holds"));
    }
    Ok(Walked { plaintext: literals.regenerated + sums.matches, sequences: true, restated })
}

/// The decoding table of `table`, one of `kind`'s.
fn build(table: &Table, kind: Kind, norm: &mut Vec<i16>, out: &mut DTable) -> Result<(), Fault> {
    match table {
        Table::Predefined => out.build(kind.predefined, kind.predefined_log),
        Table::Rle(symbol) => out.rle(*symbol),
        Table::Described(bytes) => {
            let read = ncount::read(bytes, kind.max_symbol, kind.max_log, norm)
                .ok_or(Fault::Malformed("a table description that does not parse"))?;
            out.build(norm, read.accuracy_log);
        }
    }
    Ok(())
}

/// A literals section, as far as a walk reads it.
struct Literals {
    /// Its length, header included.
    len: usize,
    /// The literals it decodes to.
    regenerated: u64,
}

/// Reads the literals section `body` opens with (RFC 8878, §3.1.1.3.1),
/// taking its Huffman description into `entropy` where it states one.
fn literals(body: &[u8], entropy: &mut Entropy) -> Result<Literals, Fault> {
    let short = Fault::Malformed("a literals section past the block");
    let first = *body.first().ok_or(short)?;
    let le = |len: usize| -> Result<u64, Fault> {
        let bytes = body.get(..len).ok_or(short)?;
        Ok(bytes.iter().rev().fold(0, |word, &byte| word << 8 | u64::from(byte)))
    };
    let format = (first >> 2) & 3;
    let kind = first & 3;
    let (len, regenerated) = if kind < 2 {
        // Raw and RLE: a 5-, 12- or 20-bit regenerated size.
        let (header, size) = match format {
            1 => (2, le(2)? >> 4),
            3 => (3, le(3)? >> 4),
            _ => (1, u64::from(first >> 3)),
        };
        (header + if kind == 0 { size as usize } else { 1 }, size)
    } else {
        // Compressed and treeless: 10-, 14- or 18-bit sizes.
        let (header, size, stored) = match format {
            2 => (4, (le(4)? >> 4) & 0x3FFF, le(4)? >> 18),
            3 => (5, (le(5)? >> 4) & 0x3FFFF, le(5)? >> 22),
            _ => (3, (le(3)? >> 4) & 0x3FF, (le(3)? >> 14) & 0x3FF),
        };
        let len = header + stored as usize;
        if kind == 2 {
            let description = body.get(header..len).ok_or(short)?;
            let described = huffman_len(description)
                .filter(|&n| n <= description.len())
                .ok_or(Fault::Malformed("a Huffman description past its section"))?;
            entropy.huffman = Some(description[..described].to_vec());
        } else if entropy.huffman.is_none() {
            return Err(Fault::Malformed("a treeless literals section with no table before it"));
        }
        (len, size)
    };
    if len > body.len() {
        return Err(short);
    }
    Ok(Literals { len, regenerated })
}

#[cfg(test)]
mod tests;
