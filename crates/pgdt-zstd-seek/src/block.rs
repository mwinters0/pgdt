//! A block's header, and the one rewrite a resume makes: the first block after
//! a checkpoint to carry sequences, restated where it repeats a table the
//! checkpoint holds as RLE (`docs/design/decisions.md`, "D283").
//!
//! A repeat restated as RLE of the table's symbol reads the block's bitstream
//! as the repeat did (`docs/design/runtime-invariants.md`, "RT31"); every
//! block after it is fed as the frame wrote it, the tables then its own.

use crate::entropy::{Kind, LITERAL_LENGTHS, MATCH_LENGTHS, OFFSETS};
use crate::ncount;

/// A block header's length.
pub(crate) const HEADER_LEN: usize = 3;

/// A block header (RFC 8878, §3.1.1.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    last: bool,
    kind: BlockType,
    size: usize,
}

/// A block's type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlockType {
    Raw,
    Rle,
    Compressed,
}

impl Header {
    /// The header in `bytes`, `None` for the reserved type.
    pub(crate) fn parse(bytes: [u8; HEADER_LEN]) -> Option<Header> {
        let word = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0]);
        let kind = match (word >> 1) & 3 {
            0 => BlockType::Raw,
            1 => BlockType::Rle,
            2 => BlockType::Compressed,
            _ => return None,
        };
        Some(Header { last: word & 1 == 1, kind, size: (word >> 3) as usize })
    }

    /// How many bytes follow the header: an RLE block's one byte, any other's
    /// stated size.
    pub(crate) fn body_len(&self) -> usize {
        if self.kind == BlockType::Rle { 1 } else { self.size }
    }

    /// Whether the frame ends with this block.
    pub(crate) fn last(&self) -> bool {
        self.last
    }

    /// The block's type.
    pub(crate) fn kind(&self) -> BlockType {
        self.kind
    }

    /// The size the header states: a raw block's stored length and
    /// plaintext, an RLE block's plaintext, a compressed block's stored
    /// length.
    pub(crate) fn size(&self) -> usize {
        self.size
    }

    fn bytes(&self) -> [u8; HEADER_LEN] {
        let kind = match self.kind {
            BlockType::Raw => 0,
            BlockType::Rle => 1,
            BlockType::Compressed => 2,
        };
        let word = u32::from(self.last) | kind << 1 | (self.size as u32) << 3;
        let [a, b, c, _] = word.to_le_bytes();
        [a, b, c]
    }
}

/// Appends to `gathered` what it still lacks of a piece's first `need` bytes,
/// taken from `input`'s start, and answers how many it took.
///
/// **It reserves exactly what `need` asks**, never the doubling
/// `extend_from_slice` grows by, so a buffer gathering a block at a time
/// holds no more than the largest piece it gathered, the length
/// [`crate::decoder_bytes`] charges each block at.
pub(crate) fn gather(gathered: &mut Vec<u8>, input: &[u8], need: usize) -> usize {
    let lacks = need.saturating_sub(gathered.len());
    let take = lacks.min(input.len());
    gathered.reserve_exact(lacks);
    gathered.extend_from_slice(&input[..take]);
    take
}

/// Why a block cannot be restated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault {
    /// Its bytes are not a block's.
    Malformed(&'static str),
    /// Restated, it would outgrow the largest block its frame admits.
    TooLarge,
}

/// The symbol of each table — literal lengths, offsets, match lengths — the
/// checkpoint holds as RLE.
pub(crate) type RleSymbols = [Option<u8>; 3];

/// The tables in a sequences section's order, each with the bit its mode
/// starts at in the modes byte.
const TABLES: [(u32, Kind); 3] = [(6, LITERAL_LENGTHS), (4, OFFSETS), (2, MATCH_LENGTHS)];

/// Appends the block `header` and `body` make to `out`, restating each repeat
/// of a table `rle` names as that table, and says whether the block carried
/// sequences: past the first that does, nothing is restated. It reserves
/// exactly the block it appends, as [`gather`] does.
pub(crate) fn restate(
    header: Header,
    body: &[u8],
    rle: RleSymbols,
    block_max: usize,
    out: &mut Vec<u8>,
) -> Result<bool, Fault> {
    let unchanged = |out: &mut Vec<u8>| {
        out.reserve_exact(HEADER_LEN + body.len());
        out.extend_from_slice(&header.bytes());
        out.extend_from_slice(body);
    };
    if header.kind != BlockType::Compressed {
        unchanged(out);
        return Ok(false);
    }
    let sequences = literals_len(body)?;
    let count_len = match body.get(sequences).ok_or(Fault::Malformed("no sequences section"))? {
        0 => {
            unchanged(out);
            return Ok(false);
        }
        1..=127 => 1,
        255 => 3,
        _ => 2,
    };
    let modes_at = sequences + count_len;
    let modes = *body.get(modes_at).ok_or(Fault::Malformed("no symbol compression modes"))?;
    if modes & 3 != 0 {
        return Err(Fault::Malformed("the symbol compression modes' reserved bits are set"));
    }
    let mut restated = modes;
    let mut inserted: Vec<(usize, u8)> = Vec::new();
    let mut at = modes_at + 1;
    for ((shift, kind), symbol) in TABLES.into_iter().zip(rle) {
        match (modes >> shift) & 3 {
            0 => {}
            1 => at += 1,
            2 => {
                let rest =
                    body.get(at..).ok_or(Fault::Malformed("a table description past the block"))?;
                let described = ncount::measure(rest, kind.max_symbol, kind.max_log)
                    .ok_or(Fault::Malformed("a table description that does not parse"))?;
                at += described.len;
            }
            _ => {
                if let Some(symbol) = symbol {
                    restated = restated & !(3 << shift) | 1 << shift;
                    inserted.push((at, symbol));
                }
            }
        }
    }
    if at > body.len() {
        return Err(Fault::Malformed("a table description past the block"));
    }
    if inserted.is_empty() {
        unchanged(out);
        return Ok(true);
    }
    let size = body.len() + inserted.len();
    if size > block_max {
        return Err(Fault::TooLarge);
    }
    out.reserve_exact(HEADER_LEN + size);
    out.extend_from_slice(&Header { size, ..header }.bytes());
    out.extend_from_slice(&body[..modes_at]);
    out.push(restated);
    let mut from = modes_at + 1;
    for (at, symbol) in inserted {
        out.extend_from_slice(&body[from..at]);
        out.push(symbol);
        from = at;
    }
    out.extend_from_slice(&body[from..]);
    Ok(true)
}

/// The literals section's length, header included (RFC 8878, §3.1.1.3.1).
fn literals_len(body: &[u8]) -> Result<usize, Fault> {
    let short = Fault::Malformed("a literals section past the block");
    let first = *body.first().ok_or(short)?;
    let le = |len: usize| -> Result<u32, Fault> {
        let bytes = body.get(..len).ok_or(short)?;
        Ok(bytes.iter().rev().fold(0, |word, &byte| word << 8 | u32::from(byte)))
    };
    let format = (first >> 2) & 3;
    let len = match first & 3 {
        // Raw and RLE: a 5-, 12- or 20-bit regenerated size.
        kind @ (0 | 1) => {
            let (header, size) = match format {
                1 => (2, le(2)? >> 4),
                3 => (3, le(3)? >> 4),
                _ => (1, u32::from(first >> 3)),
            };
            header + if kind == 0 { size as usize } else { 1 }
        }
        // Compressed and treeless: a 10-, 14- or 18-bit compressed size.
        _ => match format {
            2 => 4 + (le(4)? >> 18) as usize,
            3 => 5 + (le(4)? >> 22) as usize + (usize::from(*body.get(4).ok_or(short)?) << 10),
            _ => 3 + ((le(3)? >> 14) & 0x3FF) as usize,
        },
    };
    if len > body.len() { Err(short) } else { Ok(len) }
}

#[cfg(test)]
mod tests;
