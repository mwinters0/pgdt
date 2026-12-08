//! An FSE table description: a normalized distribution as a frame and a
//! dictionary both write one (RFC 8878, §4.1.1), measured where a frame holds
//! one and written where a resume needs one the frame never wrote.

/// The smallest accuracy log a description states.
const MIN_ACCURACY_LOG: u32 = 5;

/// What a description reads as: its length in bytes, its accuracy log and its
/// largest symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Described {
    pub(crate) len: usize,
    pub(crate) accuracy_log: u32,
    pub(crate) max_symbol: usize,
}

/// Reads the description at the start of `bytes` as libzstd's
/// `FSE_readNCount` does, for a table of at most `max_symbol + 1` symbols and
/// an accuracy log of at most `max_log`; `None` where it is not one.
pub(crate) fn measure(bytes: &[u8], max_symbol: usize, max_log: u32) -> Option<Described> {
    read(bytes, max_symbol, max_log, &mut Vec::new())
}

/// [`measure`], each symbol's probability written to `norm` as [`describe`]
/// takes it.
pub(crate) fn read(
    bytes: &[u8],
    max_symbol: usize,
    max_log: u32,
    norm: &mut Vec<i16>,
) -> Option<Described> {
    norm.clear();
    let mut bits = Bits { bytes, at: 0 };
    let accuracy_log = bits.take(4)? + MIN_ACCURACY_LOG;
    if accuracy_log > max_log {
        return None;
    }
    let mut threshold = 1u32 << accuracy_log;
    let mut remaining = threshold + 1;
    let mut nb_bits = accuracy_log + 1;
    let mut symbol = 0usize;
    let mut previous_zero = false;
    while remaining > 1 {
        if previous_zero {
            loop {
                let repeat = bits.take(2)? as usize;
                symbol += repeat;
                if repeat != 3 {
                    break;
                }
            }
        }
        if symbol > max_symbol {
            return None;
        }
        norm.resize(symbol, 0);
        let max = 2 * threshold - 1 - remaining;
        let low = bits.peek(nb_bits - 1)?;
        let value = if low < max {
            bits.at += nb_bits as usize - 1;
            low
        } else {
            let full = bits.peek(nb_bits)?;
            bits.at += nb_bits as usize;
            if full >= threshold { full - max } else { full }
        };
        // `value` is the probability plus one, a "less than one" stated as 0.
        let weight = if value == 0 { 1 } else { value - 1 };
        if weight >= remaining {
            return None;
        }
        norm.push(if value == 0 { -1 } else { weight as i16 });
        remaining -= weight;
        previous_zero = value == 1;
        symbol += 1;
        while remaining < threshold {
            nb_bits -= 1;
            threshold >>= 1;
        }
    }
    Some(Described { len: bits.at.div_ceil(8), accuracy_log, max_symbol: symbol - 1 })
}

/// Writes `norm` — each symbol's probability out of `1 << accuracy_log`, `-1`
/// for "less than one" — as libzstd's `FSE_writeNCount` does. `norm` must be a
/// distribution: its probabilities, each `-1` counting one, summing to the
/// table's size.
pub(crate) fn describe(norm: &[i16], accuracy_log: u32) -> Vec<u8> {
    let mut out = Writer::default();
    out.put(accuracy_log - MIN_ACCURACY_LOG, 4);
    let table_size = 1i32 << accuracy_log;
    let mut remaining = table_size + 1;
    let mut threshold = table_size;
    let mut nb_bits = accuracy_log + 1;
    let mut symbol = 0usize;
    let mut previous_zero = false;
    while symbol < norm.len() && remaining > 1 {
        if previous_zero {
            let mut start = symbol;
            while norm[symbol] == 0 {
                symbol += 1;
            }
            while symbol >= start + 3 {
                start += 3;
                out.put(3, 2);
            }
            out.put((symbol - start) as u32, 2);
        }
        let probability = i32::from(norm[symbol]);
        symbol += 1;
        let max = 2 * threshold - 1 - remaining;
        remaining -= probability.abs();
        let mut value = probability + 1;
        if value >= threshold {
            value += max;
        }
        out.put(value as u32, nb_bits - u32::from(value < max));
        previous_zero = value == 1;
        while remaining < threshold {
            nb_bits -= 1;
            threshold >>= 1;
        }
    }
    assert_eq!(remaining, 1, "not a distribution over 1 << {accuracy_log}");
    out.finish()
}

/// A little-endian bit reader over a description.
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn peek(&self, count: u32) -> Option<u32> {
        let mut value = 0u32;
        for i in 0..count as usize {
            let bit = self.at + i;
            let byte = *self.bytes.get(bit / 8)?;
            value |= u32::from((byte >> (bit % 8)) & 1) << i;
        }
        Some(value)
    }

    fn take(&mut self, count: u32) -> Option<u32> {
        let value = self.peek(count)?;
        self.at += count as usize;
        Some(value)
    }
}

/// A little-endian bit writer.
#[derive(Default)]
struct Writer {
    bytes: Vec<u8>,
    held: u64,
    count: u32,
}

impl Writer {
    fn put(&mut self, value: u32, bits: u32) {
        self.held |= u64::from(value) << self.count;
        self.count += bits;
        while self.count >= 8 {
            self.bytes.push(self.held as u8);
            self.held >>= 8;
            self.count -= 8;
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.bytes.push(self.held as u8);
        }
        self.bytes
    }
}

#[cfg(test)]
mod tests;
