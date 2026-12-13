//! An archive written again with its entries uncompressed, each in chunks a
//! test cuts: the shapes `pg_dump` writes that no fixture holds — an
//! uncompressed entry of every schema, and of `INSERT` statements, a value a
//! chunk.

use std::io::Read;

use flate2::read::ZlibDecoder;

/// `WriteInt`'s length (`docs/design/postgres-invariants.md`, I106).
const INTEGER: usize = 5;

/// **`archive` with its data uncompressed**, each entry's plaintext in chunks
/// of the length `cut` answers of what is left of it: the same table of
/// contents, its method and each data offset alone changed. `places` is where
/// each entry's data block starts, in the file's order, as the table of
/// contents states them, and the archive one `pg_dump` 13 to 18 wrote
/// uncompressed or under gzip.
pub fn uncompressed_archive(
    archive: &[u8],
    places: &[u64],
    cut: impl Fn(&[u8]) -> usize,
) -> Vec<u8> {
    let end = places.first().map_or(archive.len(), |first| *first as usize);
    let mut out = archive[..end].to_vec();
    // 1.14 states zlib's level as an integer where later ones name the method.
    let method = if archive[6] < 15 { 11..11 + INTEGER } else { 11..12 };
    let gzip = archive[method.clone()].iter().any(|byte| *byte != 0);
    out[method].fill(0);
    for &place in places {
        let was = [&[2][..], &place.to_le_bytes()].concat();
        let field = archive[..end].windows(was.len()).position(|field| field == was);
        let field = field.expect("each place is a data offset of the contents'") + 1;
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
            let mut rest = &plain[..];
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

/// The magnitude of the integer `framed` opens with.
fn magnitude(framed: &[u8]) -> usize {
    u32::from_le_bytes([framed[1], framed[2], framed[3], framed[4]]) as usize
}
