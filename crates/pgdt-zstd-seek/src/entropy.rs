//! What a zstd frame carries across a block boundary besides its window: the
//! Huffman table a `Treeless` literals section reuses, the three sequence
//! tables `Repeat_Mode` reuses, and the three repeat offsets (RFC 8878,
//! §3.1.1.3 and §3.1.1.5).

/// The state a frame's decode carries across a block boundary, besides the
/// window: what a resume there needs and libzstd cannot be asked for.
///
/// Each table is held as the frame wrote it — a description's bytes are
/// copied, never re-derived — so the walker that fills one decides only which
/// description is in effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entropy {
    /// The tree description of the last literals section that stated one, as
    /// the frame wrote it from its header byte on; `None` before any has.
    pub huffman: Option<Vec<u8>>,
    /// The literal-lengths table in effect.
    pub literal_lengths: Table,
    /// The offsets table in effect.
    pub offsets: Table,
    /// The match-lengths table in effect.
    pub match_lengths: Table,
    /// The three repeat offsets, most recent first.
    pub repeat_offsets: [u32; 3],
}

impl Entropy {
    /// The state at a frame's start: no tables, and the repeat offsets the
    /// format starts every frame with.
    pub fn frame_start() -> Self {
        Entropy {
            huffman: None,
            literal_lengths: Table::Predefined,
            offsets: Table::Predefined,
            match_lengths: Table::Predefined,
            repeat_offsets: REPEAT_OFFSETS_AT_START,
        }
    }
}

impl Default for Entropy {
    fn default() -> Self {
        Entropy::frame_start()
    }
}

/// The repeat offsets every frame starts with.
pub const REPEAT_OFFSETS_AT_START: [u32; 3] = [1, 4, 8];

/// One of a frame's three sequence tables, as the last sequences section to
/// define it did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Table {
    /// The format's predefined distribution, or no table yet: a frame that
    /// repeats a table before defining one is malformed, so either serves.
    Predefined,
    /// One symbol, every sequence's, read with no bits.
    Rle(u8),
    /// An FSE table, by its description's bytes as the frame wrote them.
    Described(Vec<u8>),
}

/// What each sequence table's kind fixes: its predefined distribution, and
/// the bounds libzstd holds a description of it to.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Kind {
    pub(crate) predefined: &'static [i16],
    pub(crate) predefined_log: u32,
    pub(crate) max_symbol: usize,
    pub(crate) max_log: u32,
}

/// The literal-lengths table's kind (`LL_defaultNorm`, `MaxLL`, `LLFSELog`).
pub(crate) const LITERAL_LENGTHS: Kind = Kind {
    predefined: &[
        4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 1, 1, 1,
        1, 1, -1, -1, -1, -1,
    ],
    predefined_log: 6,
    max_symbol: 35,
    max_log: 9,
};

/// The offsets table's kind (`OF_defaultNorm`, `MaxOff`, `OffFSELog`).
pub(crate) const OFFSETS: Kind = Kind {
    predefined: &[
        1, 1, 1, 1, 1, 1, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1,
    ],
    predefined_log: 5,
    max_symbol: 31,
    max_log: 8,
};

/// The match-lengths table's kind (`ML_defaultNorm`, `MaxML`, `MLFSELog`).
pub(crate) const MATCH_LENGTHS: Kind = Kind {
    predefined: &[
        1, 4, 3, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
        1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1, -1, -1,
    ],
    predefined_log: 6,
    max_symbol: 52,
    max_log: 9,
};
