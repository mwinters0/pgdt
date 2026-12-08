//! A zstd frame written block by block, each block's literals and sequence
//! tables in the mode the test names, recording at every block boundary what
//! the frame carries across it.
//!
//! libzstd's own encoder repeats an RLE table only in the sub-blocks
//! `ZSTD_c_targetCBlockSize` splits a block into, and leaves the state at
//! each boundary unsaid; a frame
//! written here takes every mode the format allows where the test asks, and
//! its state at each boundary is known by construction. libzstd's whole-frame
//! decode of it is the plaintext a resume is held to.

pub mod bits;
pub mod fse;
pub mod huffman;

use pgdt_zstd_seek::{Entropy, Table};

use bits::Backward;
use fse::Dist;
use huffman::Huffman;

/// What one block boundary carries.
#[derive(Debug, Clone)]
pub struct Boundary {
    /// The block's offset in the frame.
    pub at: usize,
    /// The plaintext before it.
    pub plaintext: usize,
    pub entropy: Entropy,
}

/// A literals section's mode.
pub enum Literals {
    Raw,
    Rle,
    /// A table stated in the section, and in effect after it.
    Compressed(Huffman),
    /// The table in effect.
    Treeless,
}

/// A sequence table's mode in one block.
#[derive(Clone)]
pub enum Mode {
    Predefined,
    /// One symbol, the builder's choice.
    Rle,
    Compressed(Dist),
    Repeat,
}

/// A sequence table as the encoder holds it.
#[derive(Clone)]
enum Held {
    Predefined,
    Rle(u8),
    Fse(Dist),
}

const LL_EXTRA: [(u32, u32); 20] = [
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
const ML_EXTRA: [(u32, u32); 21] = [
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

/// A code's range: its baseline and its extra bits.
fn code_range(table: usize, code: u8) -> (u32, u32) {
    let code = u32::from(code);
    match table {
        LL if code < 16 => (code, 0),
        LL => LL_EXTRA[(code - 16) as usize],
        ML if code < 32 => (code + 3, 0),
        ML => ML_EXTRA[(code - 32) as usize],
        _ => (1 << code, code),
    }
}

const LL: usize = 0;
const OF: usize = 1;
const ML: usize = 2;

fn predefined(table: usize) -> Dist {
    match table {
        LL => Dist::new(
            6,
            &[
                4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 1,
                1, 1, 1, 1, -1, -1, -1, -1,
            ],
        ),
        OF => Dist::new(
            5,
            &[
                1, 1, 1, 1, 1, 1, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1,
                -1, -1,
            ],
        ),
        _ => Dist::new(
            6,
            &[
                1, 4, 3, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
                1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1, -1, -1,
            ],
        ),
    }
}

/// One sequence: literals copied, then a match.
#[derive(Debug, Clone, Copy)]
struct Sequence {
    literals: u32,
    /// The offset value as written: 1–3 a repeat code, past 3 an offset plus 3.
    offset_value: u32,
    match_len: u32,
}

/// A xorshift generator: the frames are a function of their seed.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    pub fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len() as u64) as usize]
    }
}

/// The frame being written.
pub struct Builder {
    bytes: Vec<u8>,
    window: u64,
    produced: u64,
    tables: [Held; 3],
    huffman: Option<Huffman>,
    entropy: Entropy,
    boundaries: Vec<Boundary>,
    last_header: Option<usize>,
    pub rng: Rng,
}

impl Builder {
    /// A frame stating a window of `1 << window_log` bytes and nothing else.
    pub fn new(window_log: u32, seed: u64) -> Builder {
        let mut bytes = 0xFD2F_B528u32.to_le_bytes().to_vec();
        bytes.extend_from_slice(&[0, ((window_log - 10) << 3) as u8]);
        Builder {
            bytes,
            window: 1 << window_log,
            produced: 0,
            tables: [Held::Predefined, Held::Predefined, Held::Predefined],
            huffman: None,
            entropy: Entropy::frame_start(),
            boundaries: Vec::new(),
            last_header: None,
            rng: Rng::new(seed),
        }
    }

    pub fn window(&self) -> u64 {
        self.window
    }

    /// The largest block this frame holds, compressed or not.
    fn block_max(&self) -> u64 {
        self.window.min(128 * 1024)
    }

    fn begin_block(&mut self) {
        self.boundaries.push(Boundary {
            at: self.bytes.len(),
            plaintext: self.produced as usize,
            entropy: self.entropy.clone(),
        });
        self.last_header = Some(self.bytes.len());
    }

    fn header(&mut self, kind: u32, size: usize) {
        let [a, b, c, _] = (kind << 1 | (size as u32) << 3).to_le_bytes();
        self.bytes.extend_from_slice(&[a, b, c]);
    }

    /// A raw block of `len` random bytes.
    pub fn raw_block(&mut self, len: usize) {
        self.begin_block();
        self.header(0, len);
        for _ in 0..len {
            let byte = self.rng.next() as u8;
            self.bytes.push(byte);
        }
        self.produced += len as u64;
    }

    /// An RLE block of `len` copies of one byte.
    pub fn rle_block(&mut self, len: usize) {
        self.begin_block();
        self.header(1, len);
        let byte = self.rng.next() as u8;
        self.bytes.push(byte);
        self.produced += len as u64;
    }

    /// A compressed block whose literals section is `literals`'s and whose
    /// `count` sequences, if any, are coded under `modes` — literal lengths,
    /// offsets, match lengths.
    pub fn compressed_block(&mut self, literals: Literals, count: usize, modes: [Mode; 3]) {
        assert!(count < 128);
        self.begin_block();
        // Each table as this block codes under it.
        let mut stated: [Option<Vec<u8>>; 3] = [None, None, None];
        let mut mode_bits = 0u8;
        let mut tables = self.tables.clone();
        let rle_choices: [&[u8]; 3] =
            [&[0, 1, 2, 3, 5, 8, 13], &[0, 1, 2, 3, 4], &[0, 1, 4, 9, 20, 31, 33, 36]];
        for (t, mode) in modes.iter().enumerate() {
            let (bits, held) = match mode {
                Mode::Predefined => (0, Held::Predefined),
                Mode::Rle => {
                    let symbol = self.rng.pick(rle_choices[t]);
                    stated[t] = Some(vec![symbol]);
                    (1, Held::Rle(symbol))
                }
                Mode::Compressed(dist) => {
                    stated[t] = Some(dist.describe());
                    (2, Held::Fse(dist.clone()))
                }
                Mode::Repeat => (3, tables[t].clone()),
            };
            mode_bits |= bits << (6 - 2 * t);
            tables[t] = held;
        }
        let sequences = if count == 0 { Vec::new() } else { self.sequences(count, &tables) };
        // The literals: those the sequences copy, and a tail.
        let copied: u32 = sequences.iter().map(|s| s.literals).sum();
        let total = copied as usize + 1 + self.rng.below(40) as usize;
        let alphabet: Vec<u8> = match &literals {
            Literals::Compressed(table) => table.symbols(),
            Literals::Treeless => {
                self.huffman.as_ref().expect("a treeless section with no table").symbols()
            }
            Literals::Raw => (0..=255).collect(),
            Literals::Rle => vec![self.rng.next() as u8],
        };
        let bytes: Vec<u8> = (0..total).map(|_| self.rng.pick(&alphabet)).collect();
        let mut body = self.literals_section(literals, &bytes);
        // The sequences section.
        if count == 0 {
            body.push(0);
        } else {
            body.push(count as u8);
            body.push(mode_bits);
            for description in stated.iter().flatten() {
                body.extend_from_slice(description);
            }
            body.extend(Self::bitstream(&sequences, &tables));
        }
        assert!(body.len() as u64 <= self.block_max(), "a block of {} bytes", body.len());
        self.header(2, body.len());
        self.bytes.extend(body);
        // What the frame now carries.
        self.produced +=
            total as u64 + sequences.iter().map(|s| u64::from(s.match_len)).sum::<u64>();
        // A section with no sequences states no modes, so changes no table.
        if count > 0 {
            for (t, held) in tables.iter().enumerate() {
                let table = match held {
                    Held::Predefined => Table::Predefined,
                    Held::Rle(symbol) => Table::Rle(*symbol),
                    Held::Fse(dist) => Table::Described(dist.describe()),
                };
                match t {
                    LL => self.entropy.literal_lengths = table,
                    OF => self.entropy.offsets = table,
                    _ => self.entropy.match_lengths = table,
                }
            }
            self.tables = tables;
        }
    }

    fn literals_section(&mut self, literals: Literals, bytes: &[u8]) -> Vec<u8> {
        let n = bytes.len() as u32;
        let le24 = |word: u32| word.to_le_bytes()[..3].to_vec();
        match literals {
            Literals::Raw => {
                let mut out = le24(3 << 2 | n << 4);
                out.extend_from_slice(bytes);
                out
            }
            Literals::Rle => {
                let mut out = le24(1 | 3 << 2 | n << 4);
                out.push(bytes[0]);
                out
            }
            Literals::Compressed(table) => {
                let stream = table.encode(bytes);
                let size = table.description().len() + stream.len();
                assert!(n < 1024 && size < 1024);
                let mut out = le24(2 | n << 4 | (size as u32) << 14);
                out.extend_from_slice(table.description());
                out.extend(stream);
                self.entropy.huffman = Some(table.description().to_vec());
                self.huffman = Some(table);
                out
            }
            Literals::Treeless => {
                let stream = self.huffman.as_ref().unwrap().encode(bytes);
                assert!(n < 1024 && stream.len() < 1024);
                let mut out = le24(3 | n << 4 | (stream.len() as u32) << 14);
                out.extend(stream);
                out
            }
        }
    }

    /// `count` sequences each table can code, every match inside what the
    /// frame has written and its window, the repeat offsets moved as each is
    /// decoded.
    fn sequences(&mut self, count: usize, tables: &[Held; 3]) -> Vec<Sequence> {
        let codes: Vec<Vec<u8>> = tables
            .iter()
            .enumerate()
            .map(|(t, held)| match held {
                Held::Predefined => predefined(t).symbols(),
                Held::Rle(symbol) => vec![*symbol],
                Held::Fse(dist) => dist.symbols(),
            })
            .collect();
        let mut out = Vec::with_capacity(count);
        let mut produced = self.produced;
        let mut literals = 0u32;
        // Each sequence's share of the block, past room for its literals' tail.
        let share = (self.block_max() - 1024) / count as u64;
        for _ in 0..count {
            let mut chosen = None;
            for _ in 0..10_000 {
                let value = |rng: &mut Rng, t: usize| {
                    let (base, extra) = code_range(t, rng.pick(&codes[t]));
                    base + (rng.next() as u32 & ((1u64 << extra) - 1) as u32)
                };
                let lit = value(&mut self.rng, LL);
                let offset_value = value(&mut self.rng, OF);
                let match_len = value(&mut self.rng, ML);
                if literals + lit > 900 || u64::from(lit + match_len) > share {
                    continue;
                }
                let Some((offset, reps)) = apply(self.entropy.repeat_offsets, offset_value, lit)
                else {
                    continue;
                };
                if u64::from(offset) > (produced + u64::from(lit)).min(self.window) {
                    continue;
                }
                chosen = Some((Sequence { literals: lit, offset_value, match_len }, reps));
                break;
            }
            let (sequence, reps) = chosen.expect("no sequence the tables can code fits");
            self.entropy.repeat_offsets = reps;
            produced += u64::from(sequence.literals + sequence.match_len);
            literals += sequence.literals;
            out.push(sequence);
        }
        out
    }

    /// The sequences' bitstream (RFC 8878, §3.1.1.3.2.2): the initial states,
    /// then each sequence's extra bits — offset, match length, literal length
    /// — and the state updates leading to the next — literal length, match
    /// length, offset.
    fn bitstream(sequences: &[Sequence], tables: &[Held; 3]) -> Vec<u8> {
        let fields: Vec<[(u8, u64, u32); 3]> = sequences
            .iter()
            .map(|s| {
                let of_code = 31 - s.offset_value.leading_zeros();
                let split = |t: usize, value: u32| {
                    let code = (0..=52u8)
                        .find(|&c| {
                            let (base, extra) = code_range(t, c);
                            base <= value && u64::from(value) < u64::from(base) + (1u64 << extra)
                        })
                        .unwrap();
                    let (base, extra) = code_range(t, code);
                    (code, u64::from(value - base), extra)
                };
                [
                    split(LL, s.literals),
                    (of_code as u8, u64::from(s.offset_value - (1 << of_code)), of_code),
                    split(ML, s.match_len),
                ]
            })
            .collect();
        // Each FSE table's initial state, its log, and the steps after each sequence.
        type States = Option<(u32, u32, Vec<(u64, u32)>)>;
        let states: Vec<States> = (0..3)
            .map(|t| {
                let dist = match &tables[t] {
                    Held::Rle(_) => return None,
                    Held::Predefined => predefined(t),
                    Held::Fse(dist) => dist.clone(),
                };
                let table = dist.table();
                let symbols: Vec<u8> = fields.iter().map(|f| f[t].0).collect();
                let (init, steps) = table.encode(&symbols);
                Some((init, table.log, steps))
            })
            .collect();
        let mut stream = Backward::default();
        for (init, log, _) in states.iter().flatten() {
            stream.read_next(u64::from(*init), *log);
        }
        for (i, f) in fields.iter().enumerate() {
            for t in [OF, ML, LL] {
                stream.read_next(f[t].1, f[t].2);
            }
            if i + 1 < fields.len() {
                for t in [LL, ML, OF] {
                    if let Some((_, _, steps)) = &states[t] {
                        stream.read_next(steps[i].0, steps[i].1);
                    }
                }
            }
        }
        stream.finish()
    }

    /// The frame, its last block marked last, and every boundary in it.
    pub fn finish(mut self) -> (Vec<u8>, Vec<Boundary>) {
        let at = self.last_header.expect("a frame with no block");
        self.bytes[at] |= 1;
        (self.bytes, self.boundaries)
    }
}

/// The offset `offset_value` names after `literals` literals, and the repeat
/// offsets after it (RFC 8878, §3.1.1.5); `None` where it names none.
fn apply(reps: [u32; 3], offset_value: u32, literals: u32) -> Option<(u32, [u32; 3])> {
    let [r0, r1, r2] = reps;
    if offset_value > 3 {
        let offset = offset_value - 3;
        return Some((offset, [offset, r0, r1]));
    }
    let code = if literals == 0 { offset_value + 1 } else { offset_value };
    match code {
        1 => Some((r0, reps)),
        2 => Some((r1, [r1, r0, r2])),
        3 => Some((r2, [r2, r0, r1])),
        _ => (r0 > 1).then(|| (r0 - 1, [r0 - 1, r0, r1])),
    }
}
