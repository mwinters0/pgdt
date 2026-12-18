//! A seek table's entries as the seekable format lays them out: per frame, its
//! compressed length, its plaintext length and, where the table carries them,
//! the low 32 bits of its plaintext's XXH64, each little-endian
//! (`docs/design/runtime-invariants.md`, "RT35"). A pallet read from a seek
//! table carries its frames' entries as its window, so the table and a decode
//! read them alike.

/// The length of one entry: two lengths, and a checksum where `checksums`.
pub(crate) fn entry_len(checksums: bool) -> usize {
    if checksums { 12 } else { 8 }
}

/// One frame's entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) compressed: u64,
    pub(crate) plaintext: u64,
    pub(crate) checksum: Option<u32>,
}

/// The entries `bytes` hold, a whole number of them.
pub(crate) fn parse(bytes: &[u8], checksums: bool) -> impl Iterator<Item = Entry> + '_ {
    bytes.chunks_exact(entry_len(checksums)).map(move |entry| {
        let field = |at: usize| u32::from_le_bytes(entry[at..at + 4].try_into().expect("four"));
        Entry {
            compressed: u64::from(field(0)),
            plaintext: u64::from(field(4)),
            checksum: checksums.then(|| field(8)),
        }
    })
}

/// What a frame's entry lists as its checksum: the low half of the XXH64,
/// seed zero, of its plaintext.
pub(crate) fn checksum(hash: u64) -> u32 {
    hash as u32
}
