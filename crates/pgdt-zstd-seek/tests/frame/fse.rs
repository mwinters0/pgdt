//! FSE as RFC 8878, §4.1 lays it out, written from the specification rather
//! than from the crate: a distribution's description, its decoding table, and
//! the states a run of symbols is encoded through.

use super::bits::Forward;

/// A normalized distribution: each symbol's probability out of
/// `1 << log`, `-1` for "less than one".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dist {
    pub log: u32,
    pub norm: Vec<i16>,
}

impl Dist {
    /// The distribution, checked to be one.
    pub fn new(log: u32, norm: &[i16]) -> Dist {
        let total: i32 = norm.iter().map(|&p| i32::from(p).abs()).sum();
        assert_eq!(total, 1 << log, "not a distribution");
        Dist { log, norm: norm.to_vec() }
    }

    /// The symbols the distribution gives a state to.
    pub fn symbols(&self) -> Vec<u8> {
        (0..self.norm.len()).filter(|&s| self.norm[s] != 0).map(|s| s as u8).collect()
    }

    /// The description (§4.1.1): the accuracy log less five in four bits, then
    /// each probability plus one in a field as wide as what remains needs,
    /// small values a bit narrower, and after a zero a two-bit count of the
    /// zeros following it.
    pub fn describe(&self) -> Vec<u8> {
        let mut out = Forward::default();
        out.put(u64::from(self.log - 5), 4);
        let mut remaining = (1i32 << self.log) + 1;
        let mut symbol = 0;
        while remaining > 1 {
            let bits = 32 - (remaining as u32).leading_zeros();
            let threshold = 1i32 << (bits - 1);
            let small = 2 * threshold - 1 - remaining;
            let value = i32::from(self.norm[symbol]) + 1;
            if value < small {
                out.put(value as u64, bits - 1);
            } else if value < threshold {
                out.put(value as u64, bits);
            } else {
                out.put((value + small) as u64, bits);
            }
            remaining -= i32::from(self.norm[symbol]).abs();
            symbol += 1;
            if value == 1 {
                let mut zeros = 0;
                while self.norm[symbol + zeros] == 0 {
                    zeros += 1;
                }
                symbol += zeros;
                while zeros >= 3 {
                    out.put(3, 2);
                    zeros -= 3;
                }
                out.put(zeros as u64, 2);
            }
        }
        out.finish()
    }

    /// The decoding table (§4.1.1, "From normalized distribution to decoding
    /// tables").
    pub fn table(&self) -> Decoding {
        let size = 1usize << self.log;
        let mut symbol = vec![0u8; size];
        let mut high = size - 1;
        let mut next: Vec<u32> = vec![0; self.norm.len()];
        for (s, &p) in self.norm.iter().enumerate() {
            if p == -1 {
                symbol[high] = s as u8;
                high -= 1;
                next[s] = 1;
            } else {
                next[s] = p as u32;
            }
        }
        let step = (size >> 1) + (size >> 3) + 3;
        let mut position = 0;
        for (s, &p) in self.norm.iter().enumerate() {
            for _ in 0..p.max(0) {
                symbol[position] = s as u8;
                position = (position + step) & (size - 1);
                while position > high {
                    position = (position + step) & (size - 1);
                }
            }
        }
        assert_eq!(position, 0, "the spread did not return to its start");
        let mut bits = vec![0u32; size];
        let mut baseline = vec![0u32; size];
        for state in 0..size {
            let s = usize::from(symbol[state]);
            let n = next[s];
            next[s] += 1;
            bits[state] = self.log - (31 - n.leading_zeros());
            baseline[state] = (n << bits[state]) - size as u32;
        }
        Decoding { log: self.log, symbol, bits, baseline }
    }
}

/// A decoding table: each state's symbol, and the bits read and baseline
/// added to reach the next state.
pub struct Decoding {
    pub log: u32,
    symbol: Vec<u8>,
    bits: Vec<u32>,
    baseline: Vec<u32>,
}

impl Decoding {
    /// The states a decoder passes through to read `symbols` in order: the
    /// state it starts in, and the bits it reads after each symbol but the
    /// last to reach the next. Found backward from the last symbol, each
    /// state's range of next states covering the one after it.
    pub fn encode(&self, symbols: &[u8]) -> (u32, Vec<(u64, u32)>) {
        let last = *symbols.last().unwrap();
        let mut state = self.symbol.iter().position(|&s| s == last).unwrap() as u32;
        let mut steps = Vec::with_capacity(symbols.len());
        for &symbol in symbols.iter().rev().skip(1) {
            let from = (0..self.symbol.len())
                .find(|&u| {
                    self.symbol[u] == symbol
                        && self.baseline[u] <= state
                        && state < self.baseline[u] + (1 << self.bits[u])
                })
                .unwrap();
            steps.push((u64::from(state - self.baseline[from]), self.bits[from]));
            state = from as u32;
        }
        steps.reverse();
        (state, steps)
    }
}
