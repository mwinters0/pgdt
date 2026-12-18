//! A zlib stream read as its file's one member: its index the one the same
//! deflate data has in a gzip member, its Adler-32 compared whether or not
//! the pass was stopped and resumed on the way.

use super::*;
use crate::index::{PalletTask, ParcelStart};
use crate::test_support::{Pass, zlib};

/// gzip's header is ten bytes as `flate2` writes it, and zlib's two.
const HEADERS_APART: u64 = 8 * (10 - 2);

/// A pass over all of the zlib stream `file`.
fn stream(file: &[u8], spacing: u64, input: usize, out: usize) -> Result<Pass> {
    let pass = Forward::new(Framing::Zlib, self::spacing(spacing))?;
    drive(pass, file, input, out, Vec::new(), None)
}

fn check(bytes: &[u8]) -> Check {
    let mut check = Check::empty(Framing::Zlib);
    check.update(bytes);
    check
}

fn decode(pass: &Pass, task: &PalletTask, compressed: &[u8]) -> Result<Vec<u8>> {
    let range = task.plaintext_range();
    let mut out = vec![0u8; (range.end - range.start) as usize];
    task.decode(&pass.windows[task.pallet()], compressed, &mut out).map(|()| out)
}

/// **A zlib stream is indexed as the gzip member of the same deflate data
/// is**, each checkpoint its header's difference earlier with the same window,
/// each pallet's CRC-32 the same and its Adler-32 beside it, and every pallet
/// decodes alone from exactly its range: at every level, a static block
/// checkpointed inside up to the stream's last symbols, which four bytes of
/// trailer follow.
#[test]
fn a_stream_is_indexed_as_a_member_of_the_same_data_is() {
    let mut plaintext = payload(300_000, 109);
    plaintext.extend((0..60).flat_map(|i| format!("{}\n", i * 7919 % 10_007).into_bytes()));
    for (level, spacing) in LEVELS.map(|level| (level, SPACING)).into_iter().chain([(1, 100)]) {
        let file = zlib(&plaintext, level);
        let pass = stream(&file, spacing, 1 << 20, 1 << 20).unwrap();
        let member = forward(&gzip(&plaintext, level), spacing, 1 << 20, 1 << 20).unwrap();
        assert!(pass.plaintext == plaintext, "level {level}");
        assert_eq!(pass.index.framing(), Framing::Zlib);
        assert_eq!(pass.index.member_count(), 1);
        assert_eq!(pass.index.end().unwrap().compressed, file.len() as u64);
        let end = plaintext.len() as u64;
        let ends = |i: usize| member.index.checkpoints().get(i + 1).map_or(end, |c| c.plaintext);
        let expected: Vec<Checkpoint> = member
            .index
            .checkpoints()
            .iter()
            .enumerate()
            .map(|(i, c)| Checkpoint { bit: c.bit - if i == 0 { 0 } else { HEADERS_APART }, ..*c })
            .collect();
        assert_eq!(pass.index.checkpoints(), expected, "level {level}, spacing {spacing}");
        let parcels: Vec<ParcelStart> = expected
            .iter()
            .enumerate()
            .map(|(i, c)| ParcelStart {
                plaintext: c.plaintext,
                bit: c.bit,
                check: Some(check(slice(&plaintext, c.plaintext..ends(i)))),
            })
            .collect();
        assert_eq!(pass.index.parcel_starts(), parcels, "level {level}, spacing {spacing}");
        assert!(pass.windows == member.windows, "level {level}, spacing {spacing}");
        for (pallet, s) in parcels.iter().enumerate() {
            let crc = member.index.parcel_starts()[pallet].check.unwrap().crc;
            assert_eq!(s.check.unwrap().crc, crc);
            let task = pass.index.pallet(pallet).unwrap();
            let out =
                decode(&pass, &task, slice(&file, task.compressed_range())).unwrap_or_else(|e| {
                    panic!("level {level}, spacing {spacing}, pallet {pallet}: {e}")
                });
            assert!(out == slice(&plaintext, task.plaintext_range()), "level {level}, {pallet}");
        }
    }
}

/// **One index whatever the buffers**, the header and the trailer split at
/// every place a supply can split them.
#[test]
fn a_stream_s_index_is_one_whatever_the_buffers() {
    let plaintext = payload(60_000, 113);
    for level in [0, 1, 6] {
        let file = zlib(&plaintext, level);
        let reference = stream(&file, 8 * 1024, file.len(), 1 << 20).unwrap();
        for (input, out) in (1..=12).map(|n| (n, 1 << 16)).chain([(4096, 7), (file.len(), 3)]) {
            let pass = stream(&file, 8 * 1024, input, out).unwrap();
            assert_eq!(pass.index, reference.index, "level {level}, buffers {input}/{out}");
            assert!(pass.plaintext == plaintext, "level {level}, buffers {input}/{out}");
        }
    }
}

/// **A pass stopped at any checkpoint and resumed builds the uninterrupted
/// index and still compares the trailer**: the Adler-32 of what earlier passes
/// decoded comes from the pallets' alone, so a trailer damaged after the stop is
/// refused, and so is a recorded Adler-32 that is not its pallet's.
#[test]
fn a_resumed_pass_compares_the_whole_stream_s_adler() {
    let plaintext = payload(250_000, 127);
    for level in [0, 1, 6] {
        let file = zlib(&plaintext, level);
        let whole = stream(&file, 32 * 1024, 1 << 20, 1 << 20).unwrap();
        let mut damaged = file.clone();
        *damaged.last_mut().unwrap() ^= 1;
        let stored = u32::from_be_bytes(*file.last_chunk().unwrap());
        assert_eq!(Some(stored), check(&plaintext).adler, "the encoder's own");
        for stop in 1..=whole.index.checkpoints().len() {
            let pass = Forward::new(Framing::Zlib, spacing(32 * 1024)).unwrap();
            let first = drive(pass, &file, 5000, 7000, Vec::new(), Some(stop)).unwrap();
            let (last, parts) = (stop - 1, first.index.checkpoints());
            let resume = |index: &Index, file: &[u8]| {
                let pass = Forward::resume(index, &first.windows[last]).unwrap();
                drive(pass, file, 3000, 9000, Vec::new(), None)
            };
            let rest = resume(&first.index, &file).unwrap();
            assert_eq!(rest.index, whole.index, "level {level}, stopped after {stop}");
            assert!(rest.plaintext == plaintext[parts[last].plaintext as usize..]);
            assert_eq!(
                resume(&first.index, &damaged).err(),
                Some(Error::StreamCheck { stored: stored ^ 1, computed: stored }),
                "level {level}, stopped after {stop}"
            );
            if last > 0 {
                let mut starts = first.index.parcel_starts().to_vec();
                let recorded = starts[0].check.as_mut().unwrap();
                recorded.adler = recorded.adler.map(|adler| adler ^ 1);
                let (spacing, framing) = (first.index.spacing(), Framing::Zlib);
                let parts = parts.to_vec();
                let index = Index::from_parts(framing, spacing, parts, starts, 1, None).unwrap();
                assert!(matches!(resume(&index, &file), Err(Error::StreamCheck { .. })));
            }
        }
    }
}

/// **What is not one whole zlib stream is refused by what is wrong**: cut
/// anywhere, followed by anything, beginning as gzip does, or damaged; and a
/// pallet holding the stream whole compares its trailer with no check recorded.
#[test]
fn what_is_not_one_whole_stream_is_refused() {
    let plaintext = payload(40_000, 131);
    let file = zlib(&plaintext, 6);
    for cut in [0, 1, 2, 200, file.len() / 2, file.len() - 5, file.len() - 4, file.len() - 1] {
        let result = stream(&file[..cut], SPACING, 4096, 4096);
        assert_eq!(result.err(), Some(Error::Truncated { offset: cut as u64 }), "cut at {cut}");
    }
    let followed = [&file[..], &zlib(b"another", 6)].concat();
    let past = Some(Error::PastStream { offset: file.len() as u64 });
    assert_eq!(stream(&followed, SPACING, 4096, 4096).err(), past);
    let header = stream(&gzip(&plaintext, 6), SPACING, 4096, 4096).err();
    assert!(matches!(header, Some(Error::ZlibHeader { .. })), "{header:?}");
    assert_eq!(
        forward(&file, SPACING, 4096, 4096).err(),
        Some(Error::NotGzip { offset: 0 }),
        "a zlib stream is no gzip file"
    );
    let mut damaged = file.clone();
    damaged[file.len() / 2] ^= 0x10;
    assert!(stream(&damaged, SPACING, 4096, 4096).is_err(), "a bit inside the deflate data");

    let pass = stream(&file, SPACING, 4096, 4096).unwrap();
    let (spacing, end) = (pass.index.spacing(), pass.index.end());
    let unchecked = vec![ParcelStart { plaintext: 0, bit: 0, check: None }];
    let whole = vec![Checkpoint::member(0, 0)];
    let index = Index::from_parts(Framing::Zlib, spacing, whole, unchecked, 1, end).unwrap();
    let task = index.pallet(0).unwrap();
    assert!(decode(&pass, &task, &file).unwrap() == plaintext);
    let mut trailer = file;
    *trailer.last_mut().unwrap() ^= 1;
    assert!(matches!(decode(&pass, &task, &trailer), Err(Error::StreamCheck { .. })));
}

#[test]
fn an_empty_stream_is_one_pallet_of_nothing() {
    let pass = stream(&zlib(b"", 6), SPACING, 4096, 4096).unwrap();
    assert_eq!(pass.index.size(), Size::Exact(0));
    assert_eq!(pass.index.pallet_count(), 1);
    assert_eq!(pass.index.parcel_starts()[0].check, Some(check(b"")));
}
