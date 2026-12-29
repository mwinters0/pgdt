//! An archive written again with its entries under another method, each in
//! chunks a test cuts: the shapes `pg_dump` writes that no fixture holds — an
//! uncompressed, a gzip, an lz4 and a zstd entry of every schema, and an uncompressed
//! one of `INSERT` statements, a value a chunk — and one written again as a pipe
//! takes it, no place stated.

use std::io::{Read, Write};

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;

/// The byte of `archive` the last of an entry's compressed bytes is, the
/// entry's data block starting at `start`: in a gzip one, its check's.
pub fn last_stored_byte(archive: &[u8], start: u64) -> usize {
    let mut at = start as usize + 1 + 5;
    loop {
        let length = u32::from_le_bytes(archive[at + 1..at + 5].try_into().unwrap()) as usize;
        if length == 0 {
            return at - 1;
        }
        at += 5 + length;
    }
}

/// How a written archive's entries are compressed, each by the byte its header
/// states it as (`docs/design/postgres-invariants.md`, I106).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryMethod {
    None = 0,
    Gzip = 1,
    Lz4 = 2,
    Zstd = 3,
}

impl EntryMethod {
    /// `plain` as `pg_dump` writes an entry under this method: one stream, a
    /// zlib one at the default level for gzip, an lz4 frame of 64 KiB linked
    /// blocks, a zstd one streamed, neither frame stating a size or a check
    /// (I112).
    pub fn written(self, plain: Vec<u8>) -> Vec<u8> {
        match self {
            Self::None => plain,
            Self::Gzip => {
                let mut out = ZlibEncoder::new(Vec::new(), Compression::default());
                out.write_all(&plain).unwrap();
                out.finish().unwrap()
            }
            Self::Lz4 => {
                let info = lz4_flex::frame::FrameInfo::new()
                    .block_size(lz4_flex::frame::BlockSize::Max64KB)
                    .block_mode(lz4_flex::frame::BlockMode::Linked);
                let mut out = lz4_flex::frame::FrameEncoder::with_frame_info(info, Vec::new());
                out.write_all(&plain).unwrap();
                out.finish().unwrap()
            }
            Self::Zstd => zstd::stream::encode_all(&plain[..], 3).unwrap(),
        }
    }
}

/// `WriteInt`'s length (`docs/design/postgres-invariants.md`, I106).
const INTEGER: usize = 5;

/// **`archive` with its data under `to`**, each entry's bytes in chunks
/// of the length `cut` answers of what is left of them: the same table of
/// contents, its method and each data offset alone changed. `places` is where
/// each entry's data block starts, in the file's order, as the table of
/// contents states them, and the archive one `pg_dump` 13 to 19 wrote
/// uncompressed or under gzip — from 16, where `to` is lz4 or zstd, which 1.14
/// does not name.
pub fn recompressed_archive(
    archive: &[u8],
    places: &[u64],
    to: EntryMethod,
    cut: impl Fn(&[u8]) -> usize,
) -> Vec<u8> {
    let end = places.first().map_or(archive.len(), |first| *first as usize);
    let mut out = archive[..end].to_vec();
    // 1.14 states zlib's level as an integer where later ones name the method.
    let method = if archive[6] < 15 { 11..11 + INTEGER } else { 11..12 };
    let gzip = archive[method.clone()].iter().any(|byte| *byte != 0);
    match (method.len(), to) {
        (1, _) => out[method.start] = to as u8,
        (_, EntryMethod::None) => out[method].fill(0),
        // The default level, -1: a sign byte, then its magnitude.
        (_, EntryMethod::Gzip) => out[method].copy_from_slice(&[1, 1, 0, 0, 0]),
        (_, EntryMethod::Lz4 | EntryMethod::Zstd) => panic!("1.14 states no other method"),
    }
    for &place in places {
        let field = offset_field(&archive[..end], place) + 1;
        let now = (out.len() as u64).to_le_bytes();
        out[field..field + now.len()].copy_from_slice(&now);

        let mut at = place as usize;
        out.extend(&archive[at..at + 1 + INTEGER]);
        let of_objects = archive[at] == 3;
        at += 1 + INTEGER;
        loop {
            if of_objects {
                // Each object's OID, then its own run of chunks, to an OID of 0.
                let oid = &archive[at..at + INTEGER];
                out.extend(oid);
                at += INTEGER;
                if oid.iter().all(|byte| *byte == 0) {
                    break;
                }
            }
            let mut framed = Vec::new();
            while let length @ 1.. = magnitude(&archive[at..]) {
                framed.extend(&archive[at + INTEGER..at + INTEGER + length]);
                at += INTEGER + length;
            }
            at += INTEGER;
            let mut plain = Vec::new();
            match gzip {
                true => ZlibDecoder::new(&framed[..]).read_to_end(&mut plain).map(drop).unwrap(),
                false => plain = framed,
            }
            let written = to.written(plain);
            let mut rest = &written[..];
            while !rest.is_empty() {
                let (chunk, after) = rest.split_at(cut(rest).clamp(1, rest.len()));
                out.push(0);
                out.extend((chunk.len() as u32).to_le_bytes());
                out.extend(chunk);
                rest = after;
            }
            out.extend([0; INTEGER]);
            if !of_objects {
                break;
            }
        }
    }
    out
}

/// **`archive` with the entry whose data block starts at `place` holding
/// `stream`**, `chunk` bytes a chunk, stored as it is given: the archive's own
/// method's, or its rows where it has none. The entries behind it move with
/// it, `places` being as [`recompressed_archive`] takes them.
pub fn with_stream(
    archive: &[u8],
    places: &[u64],
    place: u64,
    stream: &[u8],
    chunk: usize,
) -> Vec<u8> {
    let end = places.first().map_or(archive.len(), |first| *first as usize);
    let start = place as usize + 1 + INTEGER;
    let mut out = archive[..start].to_vec();
    for chunk in stream.chunks(chunk) {
        out.push(0);
        out.extend((chunk.len() as u32).to_le_bytes());
        out.extend(chunk);
    }
    out.extend([0; INTEGER]);
    let mut rest = start;
    while let length @ 1.. = magnitude(&archive[rest..]) {
        rest += INTEGER + length;
    }
    rest += INTEGER;
    // Forward or back.
    let behind = (out.len() as u64).wrapping_sub(rest as u64);
    out.extend(&archive[rest..]);
    for &moved in places.iter().filter(|moved| **moved > place) {
        let field = offset_field(&archive[..end], moved) + 1;
        out[field..field + 8].copy_from_slice(&moved.wrapping_add(behind).to_le_bytes());
    }
    out
}

/// **`archive` as `pg_dump` writes it to a pipe**: the same bytes, the place of
/// each entry's data not set (`docs/design/postgres-invariants.md`, I110),
/// `places` as [`recompressed_archive`] takes them.
pub fn unplaced_archive(archive: &[u8], places: &[u64]) -> Vec<u8> {
    let end = places.first().map_or(archive.len(), |first| *first as usize);
    let mut out = archive.to_vec();
    for &place in places {
        let field = offset_field(&archive[..end], place);
        out[field] = 1;
        out[field + 1..field + 9].fill(0);
    }
    out
}

/// Where in `contents` the entry whose data starts at `place` says so: the byte
/// saying it is set, ahead of the offset.
fn offset_field(contents: &[u8], place: u64) -> usize {
    let set = [&[2][..], &place.to_le_bytes()].concat();
    let field = contents.windows(set.len()).position(|field| field == set);
    field.expect("each place is a data offset of the contents'")
}

/// The magnitude of the integer `framed` opens with.
fn magnitude(framed: &[u8]) -> usize {
    u32::from_le_bytes([framed[1], framed[2], framed[3], framed[4]]) as usize
}
