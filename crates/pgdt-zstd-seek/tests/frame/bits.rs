//! The two bit orders a zstd frame writes: forward, for a table description,
//! and backward, for a Huffman or sequences bitstream (RFC 8878, §4.1).

/// A little-endian bit writer: the first bit written is the first byte's
/// lowest.
#[derive(Default)]
pub struct Forward {
    bytes: Vec<u8>,
    held: u64,
    count: u32,
}

impl Forward {
    pub fn put(&mut self, value: u64, bits: u32) {
        assert!(bits == 64 || value < 1 << bits, "{value} in {bits} bits");
        self.held |= value << self.count;
        self.count += bits;
        while self.count >= 8 {
            self.bytes.push(self.held as u8);
            self.held >>= 8;
            self.count -= 8;
        }
    }

    pub fn finish(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.bytes.push(self.held as u8);
        }
        self.bytes
    }
}

/// A bitstream its decoder reads from its end: each field is pushed in the
/// order the decoder reads it, and written in the reverse, behind a closing
/// `1` bit.
#[derive(Default)]
pub struct Backward {
    fields: Vec<(u64, u32)>,
}

impl Backward {
    /// The next field the decoder reads, `bits` wide.
    pub fn read_next(&mut self, value: u64, bits: u32) {
        if bits > 0 {
            self.fields.push((value, bits));
        }
    }

    pub fn finish(self) -> Vec<u8> {
        let mut out = Forward::default();
        for &(value, bits) in self.fields.iter().rev() {
            out.put(value, bits);
        }
        out.put(1, 1);
        out.finish()
    }
}
