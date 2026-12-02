//! A hand-rolled PCG32 and the byte synthesizer built on it.
//!
//! Hand-rolled because `rand` does not guarantee a stable output stream across
//! versions, and a fixture that changes under `cargo update` is a fixture the
//! differential harness cannot reproduce a failure from.

/// PCG-XSH-RR 64/32, the reference variant, transcribed from the algorithm
/// rather than from any crate.
pub struct Pcg32 {
    state: u64,
    inc: u64,
}

const MULT: u64 = 6_364_136_223_846_793_005;

impl Pcg32 {
    pub fn new(seed: u64) -> Self {
        let mut r = Pcg32 { state: 0, inc: (seed << 1) | 1 };
        r.next_u32();
        r.state = r.state.wrapping_add(seed);
        r.next_u32();
        r
    }

    pub fn next_u32(&mut self) -> u32 {
        let old = self.state;
        self.state = old.wrapping_mul(MULT).wrapping_add(self.inc);
        let xorshifted = (((old >> 18) ^ old) >> 27) as u32;
        let rot = (old >> 59) as u32;
        xorshifted.rotate_right(rot)
    }

    /// Uniform in `0..bound`, by rejection, so the stream does not depend on
    /// the machine's word size or on floating point.
    pub fn below(&mut self, bound: u32) -> u32 {
        assert!(bound > 0);
        let threshold = (bound.wrapping_neg()) % bound;
        loop {
            let r = self.next_u32();
            if r >= threshold {
                return r % bound;
            }
        }
    }
}

/// The vocabulary the text runs are assembled from. Fixed here rather than read
/// from the system: a fixture built out of whatever `/usr/share` holds differs
/// per machine, and a differential failure over one is unreproducible.
pub(crate) const WORDS: &[&str] = &[
    "block",
    "stream",
    "footer",
    "index",
    "header",
    "offset",
    "padding",
    "check",
    "filter",
    "dictionary",
    "compressed",
    "uncompressed",
    "decoder",
    "encoder",
    "seek",
    "table",
    "byte",
    "range",
    "buffer",
    "chain",
    "record",
    "size",
    "flags",
    "magic",
    "crc",
    "sha",
    "delta",
    "lzma",
    "position",
    "boundary",
    "walk",
    "parse",
    "verify",
    "corpus",
    "fixture",
    "oracle",
    "harness",
    "slice",
    "phase",
    "roadmap",
];

/// Synthesize `len` bytes that compress like real data.
///
/// Seeded random alone compresses about 1:1 and exercises no match finding, so
/// the output alternates incompressible runs with prose assembled from
/// `WORDS`. Both are a pure function of `seed` and `len`.
pub fn synth(seed: u64, len: usize) -> Vec<u8> {
    let mut rng = Pcg32::new(seed);
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        // Roughly a third of the bytes are incompressible.
        let random_run = 32 + rng.below(480) as usize;
        for _ in 0..random_run {
            if out.len() >= len {
                break;
            }
            out.push((rng.next_u32() >> 24) as u8);
        }
        let text_run = 200 + rng.below(1400) as usize;
        let target = (out.len() + text_run).min(len);
        let mut since_newline = 0usize;
        while out.len() < target {
            let w = WORDS[rng.below(WORDS.len() as u32) as usize];
            out.extend_from_slice(w.as_bytes());
            since_newline += w.len() + 1;
            if since_newline > 60 {
                out.push(b'\n');
                since_newline = 0;
            } else {
                out.push(b' ');
            }
        }
    }
    out.truncate(len);
    out
}

/// Synthesize `len` bytes that nothing can compress.
///
/// The counterpart to [`synth`], and the reason it exists is structural: LZMA2
/// falls back to a **stored** chunk whenever compressing one would not pay, so a
/// block built out of these bytes is copied verbatim into the payload. A bit
/// flipped inside a stored chunk changes the block's output and leaves the
/// framing exactly as the encoder wrote it — which is the only way to damage a
/// payload so that the integrity check, and nothing before it, is what notices.
pub fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut rng = Pcg32::new(seed);
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        out.extend_from_slice(&rng.next_u32().to_le_bytes());
    }
    out.truncate(len);
    out
}
