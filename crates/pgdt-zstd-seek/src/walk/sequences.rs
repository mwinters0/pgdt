//! A sequences section's bitstream decoded for its lengths and offsets alone
//! (RFC 8878, §3.1.1.3.2): the FSE tables it is coded under, built from
//! their distributions, and the backward bitstream read as libzstd reads it.
//! No literal is copied and no match made.

use crate::walk::Fault;

/// One FSE decoding table: each state's symbol, and how the next state is
/// read from it.
#[derive(Debug, Default)]
pub(crate) struct DTable {
    log: u32,
    cells: Vec<Cell>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Cell {
    symbol: u8,
    bits: u8,
    baseline: u16,
}

impl DTable {
    /// The table of the distribution `norm` over `1 << log` states, built as
    /// `ZSTD_buildFSETable` builds it: each "less than one" symbol a state of
    /// its own at the table's end, the rest spread by the format's step.
    pub(crate) fn build(&mut self, norm: &[i16], log: u32) {
        let size = 1usize << log;
        self.log = log;
        self.cells.clear();
        self.cells.resize(size, Cell::default());
        let mut next: Vec<u32> = Vec::with_capacity(norm.len());
        let mut high = size - 1;
        for (symbol, &p) in norm.iter().enumerate() {
            if p == -1 {
                self.cells[high].symbol = symbol as u8;
                high = high.wrapping_sub(1);
                next.push(1);
            } else {
                next.push(p.max(0) as u32);
            }
        }
        let step = (size >> 1) + (size >> 3) + 3;
        let mask = size - 1;
        let mut position = 0usize;
        for (symbol, &p) in norm.iter().enumerate() {
            for _ in 0..p.max(0) {
                self.cells[position].symbol = symbol as u8;
                position = (position + step) & mask;
                while position > high {
                    position = (position + step) & mask;
                }
            }
        }
        for cell in &mut self.cells {
            let state = next[usize::from(cell.symbol)];
            next[usize::from(cell.symbol)] += 1;
            let bits = log - (31 - state.leading_zeros());
            cell.bits = bits as u8;
            cell.baseline = ((state << bits) - size as u32) as u16;
        }
    }

    /// The table of an RLE mode: one state, `symbol`'s, read with no bits.
    pub(crate) fn rle(&mut self, symbol: u8) {
        self.log = 0;
        self.cells.clear();
        self.cells.push(Cell { symbol, bits: 0, baseline: 0 });
    }
}

/// The literal-length codes' baselines and extra bits (RFC 8878,
/// §3.1.1.3.2.1.1).
const LITERAL_LENGTHS: [(u32, u8); 36] = [
    (0, 0),
    (1, 0),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 0),
    (11, 0),
    (12, 0),
    (13, 0),
    (14, 0),
    (15, 0),
    (16, 1),
    (18, 1),
    (20, 1),
    (22, 1),
    (24, 2),
    (28, 2),
    (32, 3),
    (40, 3),
    (48, 4),
    (64, 6),
    (128, 7),
    (256, 8),
    (512, 9),
    (1024, 10),
    (2048, 11),
    (4096, 12),
    (8192, 13),
    (16384, 14),
    (32768, 15),
    (65536, 16),
];

/// The match-length codes' baselines and extra bits past the 32 that are
/// their own value plus three.
const MATCH_LENGTHS: [(u32, u8); 21] = [
    (35, 1),
    (37, 1),
    (39, 1),
    (41, 1),
    (43, 2),
    (47, 2),
    (51, 3),
    (59, 3),
    (67, 4),
    (83, 4),
    (99, 5),
    (131, 7),
    (259, 8),
    (515, 9),
    (1027, 10),
    (2051, 11),
    (4099, 12),
    (8195, 13),
    (16387, 14),
    (32771, 15),
    (65539, 16),
];

/// What a section's sequences add up to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sums {
    /// The literals the sequences copy.
    pub(crate) literals: u64,
    /// The bytes their matches write.
    pub(crate) matches: u64,
}

/// The `count` sequences `stream` codes under the literal-length, offset and
/// match-length tables, the repeat offsets moved as each is decoded.
pub(crate) fn decode(
    stream: &[u8],
    count: usize,
    [ll, of, ml]: [&DTable; 3],
    repeats: &mut [u32; 3],
) -> Result<Sums, Fault> {
    let mut bits = Backward::new(stream)?;
    let mut ll_state = bits.read(ll.log)? as usize;
    let mut of_state = bits.read(of.log)? as usize;
    let mut ml_state = bits.read(ml.log)? as usize;
    let mut sums = Sums { literals: 0, matches: 0 };
    for i in 0..count {
        let (ll_cell, of_cell, ml_cell) =
            (ll.cells[ll_state], of.cells[of_state], ml.cells[ml_state]);
        let of_code = u32::from(of_cell.symbol);
        if of_code > 31 {
            return Err(Fault::Malformed("an offset code past 31"));
        }
        let offset_value = (1u64 << of_code) + bits.read(of_code)?;
        let ml_code = usize::from(ml_cell.symbol);
        let match_len = if ml_code < 32 {
            ml_code as u64 + 3
        } else {
            let (base, extra) = *MATCH_LENGTHS
                .get(ml_code - 32)
                .ok_or(Fault::Malformed("a match-length code past 52"))?;
            u64::from(base) + bits.read(u32::from(extra))?
        };
        let (base, extra) = *LITERAL_LENGTHS
            .get(usize::from(ll_cell.symbol))
            .ok_or(Fault::Malformed("a literal-length code past 35"))?;
        let literals = u64::from(base) + bits.read(u32::from(extra))?;
        repeat(repeats, offset_value, literals == 0)?;
        sums.literals += literals;
        sums.matches += match_len;
        if i + 1 < count {
            ll_state = usize::from(ll_cell.baseline) + bits.read(u32::from(ll_cell.bits))? as usize;
            ml_state = usize::from(ml_cell.baseline) + bits.read(u32::from(ml_cell.bits))? as usize;
            of_state = usize::from(of_cell.baseline) + bits.read(u32::from(of_cell.bits))? as usize;
        }
    }
    if bits.at != 0 {
        return Err(Fault::Malformed("a sequences bitstream not read to its end"));
    }
    Ok(sums)
}

/// The repeat offsets after a sequence whose offset value is `value`, after
/// literals or after none (RFC 8878, §3.1.1.5).
fn repeat(repeats: &mut [u32; 3], value: u64, no_literals: bool) -> Result<(), Fault> {
    let [r0, r1, r2] = *repeats;
    if value > 3 {
        let offset =
            u32::try_from(value - 3).map_err(|_| Fault::Malformed("an offset past 4 GiB"))?;
        *repeats = [offset, r0, r1];
        return Ok(());
    }
    *repeats = match value as u32 + u32::from(no_literals) {
        1 => [r0, r1, r2],
        2 => [r1, r0, r2],
        3 => [r2, r0, r1],
        _ if r0 > 1 => [r0 - 1, r0, r1],
        _ => return Err(Fault::Malformed("a repeat offset of zero")),
    };
    Ok(())
}

/// A bitstream read from its end: its last byte's highest set bit closes it,
/// and each field is the bits just below the last one read.
struct Backward<'a> {
    bytes: &'a [u8],
    /// Bits not yet read, counted from the stream's first.
    at: u64,
}

impl Backward<'_> {
    fn new(bytes: &[u8]) -> Result<Backward<'_>, Fault> {
        let last = *bytes.last().ok_or(Fault::Malformed("an empty sequences bitstream"))?;
        if last == 0 {
            return Err(Fault::Malformed("a sequences bitstream with no closing bit"));
        }
        let at = (bytes.len() as u64 - 1) * 8 + u64::from(7 - last.leading_zeros());
        Ok(Backward { bytes, at })
    }

    /// The next `count` bits, `count` at most 32.
    fn read(&mut self, count: u32) -> Result<u64, Fault> {
        if count == 0 {
            return Ok(0);
        }
        self.at = self
            .at
            .checked_sub(u64::from(count))
            .ok_or(Fault::Malformed("a sequences bitstream read past its start"))?;
        let byte = (self.at / 8) as usize;
        let mut word = [0u8; 8];
        let end = (byte + 8).min(self.bytes.len());
        word[..end - byte].copy_from_slice(&self.bytes[byte..end]);
        let word = u64::from_le_bytes(word) >> (self.at % 8);
        Ok(word & ((1u64 << count) - 1))
    }
}

#[cfg(test)]
mod tests;
