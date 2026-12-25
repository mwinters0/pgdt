//! A seekable-format file's index, read from its seek table, held to the
//! plaintext, to libzstd's whole-stream decode and to the index a forward
//! pass over the same file places between frames.
//!
//! **The files are `zeekstd`'s**, with and without each frame's own checksum.
//! It writes no per-frame checksum in its table, so a table carrying them,
//! and one listing skippable frames, is rewritten by hand over its frames.

mod support;

use std::hash::Hasher;
use std::num::NonZeroU64;

use pgdt_zstd_seek::{
    Error, FOOTER_LEN, Footer, Forward, Index, Progress, SeekTable, Spacing, Start,
};
use support::{pass, reference, skippable, streamed, text};

/// What a seekable file is made of: a frame, its plaintext's length and
/// that plaintext's checksum, or a skippable frame.
#[derive(Clone)]
enum Piece {
    Frame(Vec<u8>, u32, u32),
    Skippable(Vec<u8>),
}

impl Piece {
    fn bytes(&self) -> &[u8] {
        match self {
            Piece::Frame(bytes, ..) | Piece::Skippable(bytes) => bytes,
        }
    }
}

/// `plaintext` as `zeekstd` writes it: frames of `frame_len` bytes of
/// plaintext, each declaring a 1 KiB window, carrying its own checksum where
/// `checksum` asks.
fn zeekstd_file(plaintext: &[u8], frame_len: u32, checksum: bool) -> Vec<u8> {
    let mut cctx = zstd_safe_7::CCtx::create();
    cctx.set_parameter(zstd_safe_7::CParameter::WindowLog(10)).unwrap();
    let mut out = Vec::new();
    let mut encoder = zeekstd::EncodeOptions::with_cctx(cctx)
        .checksum_flag(checksum)
        .compression_level(3)
        .frame_size_policy(zeekstd::FrameSizePolicy::Uncompressed(frame_len))
        .into_encoder(&mut out)
        .unwrap();
    let mut at = 0;
    while at < plaintext.len() {
        at += encoder.compress(&plaintext[at..]).unwrap();
    }
    encoder.finish().unwrap();
    out
}

/// The frames of `file`, a `zeekstd` file of `plaintext`, as its own seek
/// table reader lists them.
fn pieces(file: &[u8], plaintext: &[u8]) -> Vec<Piece> {
    let table = zeekstd::SeekTable::from_seekable(&mut zeekstd::BytesWrapper::new(file)).unwrap();
    (0..table.num_frames())
        .map(|i| {
            let packed = table.frame_start_comp(i).unwrap() as usize
                ..table.frame_end_comp(i).unwrap() as usize;
            let plain = table.frame_start_decomp(i).unwrap() as usize
                ..table.frame_end_decomp(i).unwrap() as usize;
            let (bytes, plain) = (file[packed].to_vec(), &plaintext[plain]);
            Piece::Frame(bytes, plain.len() as u32, xxh64_low(plain))
        })
        .collect()
}

fn xxh64_low(plaintext: &[u8]) -> u32 {
    let mut hash = twox_hash::XxHash64::with_seed(0);
    hash.write(plaintext);
    hash.finish() as u32
}

/// `pieces` and the seek table listing them, each entry's checksum where
/// `checksums` asks.
fn assemble(pieces: &[Piece], checksums: bool) -> Vec<u8> {
    let mut file: Vec<u8> = pieces.iter().flat_map(|p| p.bytes().to_vec()).collect();
    let mut entries = Vec::new();
    for piece in pieces {
        let (plaintext, checksum) = match piece {
            Piece::Frame(_, len, checksum) => (*len, *checksum),
            Piece::Skippable(_) => (0, xxh64_low(&[])),
        };
        entries.extend((piece.bytes().len() as u32).to_le_bytes());
        entries.extend(plaintext.to_le_bytes());
        if checksums {
            entries.extend(checksum.to_le_bytes());
        }
    }
    file.extend(0x184D_2A5Eu32.to_le_bytes());
    file.extend(((entries.len() + FOOTER_LEN) as u32).to_le_bytes());
    file.extend(entries);
    file.extend((pieces.len() as u32).to_le_bytes());
    file.push(if checksums { 0x80 } else { 0 });
    file.extend(0x8F92_EAB1u32.to_le_bytes());
    file
}

/// `file`'s seek table and the index read from it at `base`, each frame's
/// head read where the table says.
fn read(file: &[u8], base: u64) -> pgdt_zstd_seek::Result<(SeekTable, Index)> {
    let len = file.len() as u64;
    let footer = file[file.len() - FOOTER_LEN..].try_into().unwrap();
    let footer = Footer::read(footer, len)?.expect("a seekable file");
    let range = footer.table_range();
    let table = SeekTable::read(footer, &file[range.start as usize..range.end as usize])?;
    let heads = (0..table.entry_count()).map(|entry| {
        let head = table.head(entry).unwrap();
        &file[head.start as usize..head.end as usize]
    });
    let index = table.index(NonZeroU64::new(base).unwrap(), heads)?;
    Ok((table, index))
}

/// Every pallet of `index` decoded alone, whole and fed `piece` bytes at a
/// time, is the plaintext's.
fn check_pallets(file: &[u8], table: &SeekTable, index: &Index, plaintext: &[u8], piece: usize) {
    for pallet in 0..index.pallet_count() {
        let task = index.pallet(pallet).unwrap();
        let window = table.window(&task.checkpoint()).unwrap();
        let (plain, packed) = (task.plaintext_range(), task.compressed_range());
        let expected = &plaintext[plain.start as usize..plain.end as usize];
        let compressed = &file[packed.start as usize..packed.end as usize];
        let mut whole = vec![0u8; expected.len()];
        task.decode(window, compressed, &mut whole)
            .unwrap_or_else(|e| panic!("pallet {pallet}: {e}"));
        assert!(whole == expected, "pallet {pallet} decoded whole");

        let mut read = task.begin(window).unwrap();
        let (mut decoded, mut out) = (Vec::new(), vec![0u8; piece]);
        while !read.is_finished() {
            let at = (read.compressed_position() - packed.start) as usize;
            let fed = &compressed[at..compressed.len().min(at + piece)];
            let step = read.read(fed, &mut out).unwrap();
            decoded.extend_from_slice(&out[..step.produced]);
        }
        assert!(decoded == expected, "pallet {pallet} decoded in pieces of {piece}");
    }
}

/// Pallet `pallet` of `index` decoded whole, as `check_pallets` does, for its
/// refusal.
fn decode_pallet(
    file: &[u8],
    table: &SeekTable,
    index: &Index,
    pallet: usize,
) -> Result<(), Error> {
    let task = index.pallet(pallet).unwrap();
    let packed = task.compressed_range();
    let mut out = vec![0u8; (task.plaintext_range().end - task.plaintext_range().start) as usize];
    let window = table.window(&task.checkpoint()).unwrap();
    task.decode(window, &file[packed.start as usize..packed.end as usize], &mut out)
}

/// The checkpoints a forward pass places over `file` at `spacing`, every one
/// between frames: what a seek table's index places where each multiple of
/// the spacing falls on a frame's start or in its last block, as it does for
/// frames of a length the spacing is a multiple of. Elsewhere a pass places one inside the frame
/// a multiple falls in, and the table's index at the next frame's start.
fn pass_frames(file: &[u8], spacing: u64) -> Vec<(u64, u64)> {
    let whole = pass(file, spacing, 1 << 16, 1 << 16).unwrap();
    assert!(whole.index.checkpoints().iter().all(|c| c.start == Start::Frame));
    whole.index.checkpoints().iter().map(|c| (c.offset, c.plaintext)).collect()
}

/// `zeekstd`'s files, with and without each frame's own checksum, and the
/// same frames under a table carrying checksums: the index read from the
/// table is the one a pass places, every pallet decodes alone, and the file is
/// what libzstd decodes it to.
#[test]
fn a_seek_table_s_index_is_a_pass_s_and_every_pallet_decodes_alone() {
    let plaintext = text(1_200_000, 7);
    for checksum in [false, true] {
        let file = zeekstd_file(&plaintext, 50_000, checksum);
        let rewritten = assemble(&pieces(&file, &plaintext), true);
        for (file, checksums) in [(file, false), (rewritten, true)] {
            assert!(reference(&file) == plaintext);
            let (table, index) = read(&file, 100_000).unwrap();
            assert_eq!(table.entry_count(), 24);
            assert_eq!(index.spacing().checkpoint.get(), 100_000);
            assert_eq!((index.frame_count(), index.largest_window()), (24, Some(1024)));
            let end = index.end().unwrap();
            assert_eq!(
                (end.plaintext, end.compressed),
                (plaintext.len() as u64, file.len() as u64)
            );
            assert!(
                index.checkpoints().iter().all(
                    |c| matches!(c.start, Start::Seekable { checksums: listed, .. } if listed == checksums)
                ),
                "frame checksum {checksum}, table checksums {checksums}"
            );
            let placed: Vec<_> =
                index.checkpoints().iter().map(|c| (c.offset, c.plaintext)).collect();
            assert_eq!(placed, pass_frames(&file, 100_000));
            assert_eq!(index.pallet_count(), 12);
            check_pallets(&file, &table, &index, &plaintext, 4_099);
        }
    }
}

/// Skippable frames the table lists — at the file's start, between frames
/// and after the last — begin the pallet of the frame after them, or end the
/// last, as a pass places them; each is held to its entry. Where a multiple
/// of the spacing falls inside a frame, the pallet begins at the next frame.
#[test]
fn skippable_frames_the_table_lists_sit_as_a_pass_places_them() {
    let plaintext = text(600_000, 8);
    let frames = pieces(&zeekstd_file(&plaintext, 50_000, false), &plaintext);
    let mut listed = vec![Piece::Skippable(skippable(0, 30))];
    for (i, frame) in frames.into_iter().enumerate() {
        if i % 4 == 3 {
            listed.push(Piece::Skippable(skippable(3, i * 7)));
        }
        listed.push(frame);
    }
    listed.push(Piece::Skippable(skippable(9, 11)));
    for checksums in [false, true] {
        let file = assemble(&listed, checksums);
        assert!(reference(&file) == plaintext);
        let (table, index) = read(&file, 100_000).unwrap();
        assert_eq!((table.entry_count(), index.frame_count()), (12 + 3 + 2, 12));
        let placed: Vec<_> = index.checkpoints().iter().map(|c| (c.offset, c.plaintext)).collect();
        assert_eq!(placed, pass_frames(&file, 100_000));
        check_pallets(&file, &table, &index, &plaintext, 1 << 20);
    }
    let file = assemble(&listed, false);
    let (_, index) = read(&file, 120_000).unwrap();
    let placed: Vec<_> = index.checkpoints().iter().map(|c| c.plaintext).collect();
    assert_eq!(placed, [0, 150_000, 250_000, 400_000, 500_000]);
    assert!(
        pass(&file, 120_000, 1 << 16, 1 << 16).unwrap().index.checkpoints()[1].plaintext < 150_000
    );
}

/// A frame its entry contradicts is refused by the decode reading it: its
/// checksum, or its plaintext's length.
#[test]
fn a_frame_contradicting_its_entry_is_refused_by_its_decode() {
    let plaintext = text(400_000, 9);
    let frames = pieces(&zeekstd_file(&plaintext, 50_000, false), &plaintext);
    let at = |pieces: &[Piece], i: usize| pieces[..i].iter().map(|p| p.bytes().len() as u64).sum();

    let mut checksum = frames.clone();
    let Piece::Frame(_, _, sum) = &mut checksum[5] else { unreachable!() };
    *sum ^= 1;
    let file = assemble(&checksum, true);
    let (table, index) = read(&file, 1).unwrap();
    assert!(decode_pallet(&file, &table, &index, 4).is_ok());
    assert!(matches!(
        decode_pallet(&file, &table, &index, 5),
        Err(Error::FrameCheck { offset, .. }) if offset == at(&checksum, 5)
    ));

    let mut length = frames.clone();
    if let Piece::Frame(_, len, _) = &mut length[2] {
        *len += 1;
    }
    if let Piece::Frame(_, len, _) = &mut length[3] {
        *len -= 1;
    }
    let file = assemble(&length, false);
    let (table, index) = read(&file, 1 << 30).unwrap();
    assert_eq!(index.pallet_count(), 1);
    assert!(matches!(
        decode_pallet(&file, &table, &index, 0),
        Err(Error::IndexMismatch {
            reason: "a frame of other lengths than its seek table lists",
            ..
        })
    ));
}

/// `forward` held to `table` and driven over `file` to its end: the plaintext
/// it decoded, and why it set the table aside where it did — or its refusal,
/// with the plaintext decoded before it.
fn held(
    file: &[u8],
    table: &SeekTable,
    mut forward: Forward,
) -> (Vec<u8>, Result<Option<Error>, Error>) {
    forward.check_against(table);
    let (mut plaintext, mut out) = (Vec::new(), vec![0u8; 1 << 16]);
    loop {
        let at = forward.compressed_position() as usize;
        let fed = &file[at..file.len().min(at + 5_003)];
        let step = match forward.read(fed, &mut out) {
            Ok(step) => step,
            Err(e) => return (plaintext, Err(e)),
        };
        plaintext.extend_from_slice(&out[..step.progress.produced]);
        if step.progress == Progress::default() && step.parcel_start.is_none() {
            break;
        }
    }
    let set_aside = forward.set_aside().cloned();
    (plaintext, forward.finish().map(|_| set_aside))
}

/// The pieces' compressed offset of piece `i`.
fn offset_of(pieces: &[Piece], i: usize) -> u64 {
    pieces[..i].iter().map(|p| p.bytes().len() as u64).sum()
}

/// **A pass held to its file's table checks each frame against its entry's
/// checksum as it ends**: one that holds reads through, the table kept and
/// the index the one an unheld pass builds; a frame failing its checksum is
/// refused at its end, every frame before it handed out. A table carrying no
/// checksum holds the pass to its lengths alone.
#[test]
fn a_pass_held_to_its_table_refuses_a_frame_failing_its_checksum() {
    let plaintext = text(400_000, 11);
    let frames = pieces(&zeekstd_file(&plaintext, 50_000, false), &plaintext);
    for checksums in [false, true] {
        let file = assemble(&frames, checksums);
        let (table, _) = read(&file, 1).unwrap();
        let (decoded, ended) =
            held(&file, &table, Forward::new(Spacing::uniform(NonZeroU64::new(70_000).unwrap())));
        assert_eq!(ended, Ok(None), "{checksums}");
        assert!(decoded == plaintext, "{checksums}");
    }

    let mut flipped = frames.clone();
    let Piece::Frame(_, _, sum) = &mut flipped[5] else { unreachable!() };
    *sum ^= 1;
    let file = assemble(&flipped, true);
    let (table, _) = read(&file, 1).unwrap();
    let (decoded, ended) =
        held(&file, &table, Forward::new(Spacing::uniform(NonZeroU64::new(70_000).unwrap())));
    assert!(
        matches!(ended, Err(Error::FrameCheck { offset, .. }) if offset == offset_of(&flipped, 5))
    );
    assert!(decoded.len() >= 250_000 && decoded[..] == plaintext[..decoded.len()]);
    assert!(pass(&file, 70_000, 1 << 16, 1 << 16).is_ok(), "an unheld pass checks nothing");
}

/// **A table whose places or lengths a pass contradicts is set aside**, the
/// pass reading on unchecked to the plaintext: a frame's plaintext length
/// taking a byte from its neighbour's, the table still ending where its frames
/// do, and a later
/// frame's checksum, which the table set aside no longer applies; a skippable
/// frame of another length than listed; and a frame the table does not list.
#[test]
fn a_pass_sets_aside_a_table_it_contradicts_and_reads_on() {
    let plaintext = text(400_000, 12);
    let frames = pieces(&zeekstd_file(&plaintext, 50_000, false), &plaintext);
    let mismatch = |reason| Ok(Some(Error::IndexMismatch { plaintext: 0, reason }));
    let at_zero = |ended: Result<Option<Error>, Error>| match ended {
        Ok(Some(Error::IndexMismatch { reason, .. })) => mismatch(reason),
        other => other,
    };

    let mut lengths = frames.clone();
    if let Piece::Frame(_, len, _) = &mut lengths[2] {
        *len += 1;
    }
    if let Piece::Frame(_, len, _) = &mut lengths[3] {
        *len -= 1;
    }
    let Piece::Frame(_, _, sum) = &mut lengths[6] else { unreachable!() };
    *sum ^= 1;
    let file = assemble(&lengths, true);
    let (table, _) = read(&file, 1).unwrap();
    let (decoded, ended) =
        held(&file, &table, Forward::new(Spacing::uniform(NonZeroU64::new(70_000).unwrap())));
    assert_eq!(at_zero(ended), mismatch("a frame of other lengths than its seek table lists"));
    assert!(decoded == plaintext);

    let mut skipped = frames.clone();
    skipped.insert(4, Piece::Skippable(skippable(2, 40)));
    let file = assemble(&skipped, true);
    let (table, _) = read(&file, 1).unwrap();
    let mut short = skipped.clone();
    short[4] = Piece::Skippable(skippable(2, 30));
    let shorter = assemble(&short, true);
    let (decoded, ended) =
        held(&shorter, &table, Forward::new(Spacing::uniform(NonZeroU64::new(70_000).unwrap())));
    assert_eq!(at_zero(ended), mismatch("a skippable frame its seek table lists otherwise"));
    assert!(decoded == plaintext);

    let (table, _) = read(&assemble(&frames[..7], true), 1).unwrap();
    let file = assemble(&frames, true);
    let (decoded, ended) =
        held(&file, &table, Forward::new(Spacing::uniform(NonZeroU64::new(70_000).unwrap())));
    assert!(matches!(at_zero(ended), Ok(Some(Error::IndexMismatch { .. }))));
    assert!(decoded == plaintext);
}

/// **A resumed pass held to its table checks every frame after the one it
/// resumed inside**, that frame's plaintext before the checkpoint being an
/// earlier pass's: a checksum flipped there passes, one flipped on a later
/// frame is refused; a pass resumed at a frame's start checks that frame.
#[test]
fn a_resumed_pass_held_to_its_table_checks_the_frames_after_its_checkpoint() {
    let plaintext = text(400_000, 13);
    let frames = pieces(&zeekstd_file(&plaintext, 50_000, false), &plaintext);
    let frame_of = |plain: u64| (plain / 50_000) as usize;
    let flip = |frame: usize| {
        let mut flipped = frames.clone();
        let Piece::Frame(_, _, sum) = &mut flipped[frame] else { unreachable!() };
        *sum ^= 1;
        (assemble(&flipped, true), offset_of(&flipped, frame))
    };
    // Resumed at the second checkpoint of a pass at `spacing`, over `file`:
    // that checkpoint, and how the pass ended.
    let resumed = |spacing: u64, file: &[u8]| {
        let whole = pass(&assemble(&frames, true), spacing, 1 << 16, 1 << 16).unwrap();
        let checkpoint = whole.index.checkpoints()[1];
        let (table, _) = read(file, 1).unwrap();
        let forward = Forward::resume(&whole.snapshots[1], &whole.windows[1]).unwrap();
        let (decoded, ended) = held(file, &table, forward);
        if ended.is_ok() {
            assert!(decoded[..] == plaintext[checkpoint.plaintext as usize..]);
        }
        (checkpoint, ended)
    };

    let (inside, _) = resumed(70_000, &assemble(&frames, true));
    assert!(matches!(inside.start, Start::Block { .. }), "{inside:?}");
    let (_, ended) = resumed(70_000, &flip(frame_of(inside.plaintext)).0);
    assert_eq!(ended, Ok(None));
    let (file, at) = flip(frame_of(inside.plaintext) + 1);
    let (_, ended) = resumed(70_000, &file);
    assert!(matches!(ended, Err(Error::FrameCheck { offset, .. }) if offset == at));

    let (between, _) = resumed(100_000, &assemble(&frames, true));
    assert_eq!((between.start, between.plaintext), (Start::Frame, 100_000));
    let (file, at) = flip(frame_of(between.plaintext));
    let (_, ended) = resumed(100_000, &file);
    assert!(matches!(ended, Err(Error::FrameCheck { offset, .. }) if offset == at));
}

/// A file ending in anything but the seekable magic is no seekable file,
/// `pg_dump`'s streamed frame among them; one ending in it whose table does
/// not reach back to the file's start is refused.
#[test]
fn only_a_footer_names_a_seekable_file() {
    let plaintext = text(100_000, 10);
    for file in [streamed(&plaintext, 3, true, false), streamed(&plaintext, 3, false, false)] {
        let footer = file[file.len() - FOOTER_LEN..].try_into().unwrap();
        assert_eq!(Footer::read(footer, file.len() as u64), Ok(None));
    }
    let mut file = zeekstd_file(&plaintext, 50_000, false);
    file.insert(0, 0);
    assert_eq!(
        read(&file, 1).map(|_| ()),
        Err(Error::SeekTable { reason: "its frames end elsewhere than it begins" })
    );
}
