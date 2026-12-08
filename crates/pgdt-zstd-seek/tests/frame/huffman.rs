//! A Huffman literals table as RFC 8878, §4.2 lays it out: weights, the
//! prefix codes they assign, and the tree description in its direct form.

use super::bits::Backward;

/// A literals table by each symbol's weight.
#[derive(Debug, Clone)]
pub struct Huffman {
    /// Each symbol's code and its length in bits, zero for a symbol absent.
    codes: Vec<(u64, u32)>,
    description: Vec<u8>,
}

impl Huffman {
    /// The table giving each `(symbol, weight)` its weight and every other
    /// symbol none. The largest symbol's weight is the one the others imply,
    /// so it is written by no weight of its own; it is checked here.
    pub fn new(weights: &[(u8, u8)]) -> Huffman {
        let last = usize::from(weights.iter().map(|&(s, _)| s).max().unwrap());
        assert!(last <= 128, "the direct form states at most 128 weights");
        let mut weight = vec![0u8; last + 1];
        for &(s, w) in weights {
            weight[usize::from(s)] = w;
        }
        let total: u32 = weight.iter().filter(|&&w| w > 0).map(|&w| 1 << (w - 1)).sum();
        assert!(total.is_power_of_two(), "weights summing to {total}");
        let max_bits = total.trailing_zeros();
        let mut order: Vec<usize> = (0..=last).filter(|&s| weight[s] > 0).collect();
        order.sort_by_key(|&s| (weight[s], s));
        let mut codes = vec![(0u64, 0u32); last + 1];
        let (mut code, mut length) = (0u64, 0u32);
        for (i, &s) in order.iter().enumerate() {
            let bits = max_bits + 1 - u32::from(weight[s]);
            if i > 0 {
                code = (code + 1) >> (length - bits);
            }
            length = bits;
            codes[s] = (code, bits);
        }
        let mut description = vec![127 + last as u8];
        for pair in weight[..last].chunks(2) {
            description.push(pair[0] << 4 | pair.get(1).copied().unwrap_or(0));
        }
        Huffman { codes, description }
    }

    /// The tree description, its header byte first.
    pub fn description(&self) -> &[u8] {
        &self.description
    }

    /// The symbols the table codes.
    pub fn symbols(&self) -> Vec<u8> {
        (0..self.codes.len()).filter(|&s| self.codes[s].1 > 0).map(|s| s as u8).collect()
    }

    /// `literals` as one stream, the first literal read first.
    pub fn encode(&self, literals: &[u8]) -> Vec<u8> {
        let mut stream = Backward::default();
        for &literal in literals {
            let (code, bits) = self.codes[usize::from(literal)];
            assert!(bits > 0, "{literal} is not in the table");
            stream.read_next(code, bits);
        }
        stream.finish()
    }
}
