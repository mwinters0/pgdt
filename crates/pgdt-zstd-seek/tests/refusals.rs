//! What a pass and a pallet decode refuse, each by the error that names it,
//! and the boundaries a checkpoint is never placed at: where a resume's
//! restated RLE table would outgrow its block, or nothing settles the table.

mod support;

use std::num::NonZeroU64;

use pgdt_zstd_seek::{
    Checkpoint, Descriptor, Entropy, Error, Forward, Index, Resume, Spacing, Start, Table,
    WINDOW_MAX,
};
use support::{
    Pass, by_parcel, check_pallets, check_resumes, pass, reference, run, run_keeping, sized,
    streamed, text,
};

/// A frame header naming dictionary `id` in four bytes, its window 1 KiB.
fn naming(id: u32) -> Vec<u8> {
    let mut bytes = pgdt_zstd_seek::FRAME_MAGIC.to_le_bytes().to_vec();
    bytes.extend([0b0000_0011, 0]);
    bytes.extend(id.to_le_bytes());
    bytes
}

/// A frame naming a dictionary is refused by its ID, at open of its header
/// and where a pass reaches it after another frame.
#[test]
fn a_frame_naming_a_dictionary_is_refused() {
    let mut file = naming(0xBEEF);
    file.extend([1, 0, 0]);
    assert_eq!(Descriptor::read(&file, 0), Err(Error::Dictionary { offset: 0, id: 0xBEEF }));
    assert_eq!(
        pass(&file, 1000, file.len(), 4096).err(),
        Some(Error::Dictionary { offset: 0, id: 0xBEEF })
    );
    let mut later = streamed(&text(10_000, 1), 3, false, false);
    let at = later.len() as u64;
    later.extend(&file);
    assert_eq!(
        pass(&later, 1000, later.len(), 4096).err(),
        Some(Error::Dictionary { offset: at, id: 0xBEEF })
    );
}

/// A frame declaring a window past [`WINDOW_MAX`] is refused from its header,
/// whether a window descriptor states it or a single segment's content size
/// does, at open of the header and where a pass reaches it after another
/// frame; the largest window a descriptor states at it is read
/// (`docs/design/decisions.md`, "D288").
#[test]
fn a_window_past_the_largest_libzstd_decodes_is_refused_from_its_header() {
    let header = |descriptor: &[u8]| {
        let mut bytes = pgdt_zstd_seek::FRAME_MAGIC.to_le_bytes().to_vec();
        bytes.extend(descriptor);
        bytes.extend([1, 0, 0]);
        bytes
    };
    // Exponent 21, a log of 31: mantissa zero is `WINDOW_MAX`, one past it.
    let largest = header(&[0, 21 << 3]);
    assert!(matches!(Descriptor::read(&largest, 0), Ok(Descriptor { window: WINDOW_MAX, .. })));
    let past = header(&[0, 21 << 3 | 1]);
    let single_segment = header(&[&[0b1110_0000][..], &(WINDOW_MAX + 1).to_le_bytes()].concat());
    for file in [past, single_segment] {
        let refused =
            Some(Error::Header { offset: 0, reason: "a window past the largest libzstd decodes" });
        assert_eq!(Descriptor::read(&file, 0).err(), refused);
        assert_eq!(pass(&file, 1000, file.len(), 4096).err(), refused);
        let mut later = streamed(&text(10_000, 6), 3, false, false);
        let at = later.len() as u64;
        later.extend(&file);
        assert!(
            matches!(pass(&later, 1000, later.len(), 4096).err(), Some(Error::Header { offset, .. }) if offset == at)
        );
    }
}

/// **A pass refuses a frame declaring a window past its ceiling at that
/// frame's header**, a narrow frame before it read whole and checkpointed: the
/// window a caller charged for the frames before sets where a wider one stops
/// the pass. A ceiling at the wide frame's window, and none, read the file
/// (`docs/design/decisions.md`, "D289").
#[test]
fn a_frame_wider_than_the_passs_ceiling_is_refused_at_its_header() {
    let plaintext = text(300_000, 7);
    let mut file = streamed(&plaintext[..100_000], 3, false, false);
    let at = file.len() as u64;
    file.extend(streamed(&plaintext[100_000..], 3, false, true));
    let narrow = Descriptor::read(&file, 0).unwrap().window;
    let wide = Descriptor::read(&file[at as usize..], at).unwrap().window;
    assert!(wide > narrow, "a long frame declares the wider window");
    let limited = |ceiling| {
        let mut forward = pgdt_zstd_seek::Forward::new(Spacing::uniform(
            std::num::NonZeroU64::new(50_000).unwrap(),
        ));
        forward.limit_window(ceiling);
        let snapshots = vec![forward.index()];
        run(forward, &file, vec![Vec::new()], snapshots, Vec::new(), 4096, 4096)
    };
    assert_eq!(
        limited(Some(wide - 1)).err(),
        Some(Error::WindowCeiling { offset: at, window: wide, ceiling: wide - 1 })
    );
    for ceiling in [Some(wide), None] {
        let read = limited(ceiling).unwrap();
        assert_eq!(read.plaintext, reference(&file), "{ceiling:?}");
    }
}

/// **A pallet decode refuses a frame declaring a window wider than its index's
/// largest as the index's contradiction**, at that frame's header, the frame
/// before it decoded: the largest is the window the decode is charged
/// (`docs/design/decisions.md`, "D287"). The index stating the wide window
/// reads the pallet.
#[test]
fn a_frame_wider_than_its_indexs_largest_is_refused_at_its_header() {
    let plaintext = text(300_000, 8);
    let mut file = streamed(&plaintext[..100_000], 3, false, false);
    let at = file.len();
    file.extend(streamed(&plaintext[100_000..], 3, false, true));
    let narrow = Descriptor::read(&file, 0).unwrap().window;
    let wide = Descriptor::read(&file[at..], at as u64).unwrap().window;
    assert!(wide > narrow, "a long frame declares the wider window");
    let whole = pass(&file, 1 << 30, file.len(), 4096).unwrap();
    let index = &whole.index;
    assert_eq!((index.pallet_count(), index.largest_window()), (1, Some(wide)));
    let stating = |largest| {
        let (spacing, checkpoints) = (index.spacing(), index.checkpoints().to_vec());
        pgdt_zstd_seek::Index::from_parts(
            spacing,
            checkpoints,
            index.parcel_starts().to_vec(),
            index.frame_count(),
            Some(largest),
            index.end(),
        )
        .unwrap()
    };
    let decode = |index: pgdt_zstd_seek::Index, piece: usize| {
        let mut read = index.pallet(0).unwrap().begin(&[]).unwrap();
        let (mut decoded, mut out) = (Vec::new(), vec![0u8; piece]);
        while !read.is_finished() {
            let at = read.compressed_position() as usize;
            let step = read.read(&file[at..file.len().min(at + piece)], &mut out)?;
            decoded.extend_from_slice(&out[..step.produced]);
        }
        Ok::<_, Error>(decoded)
    };
    for piece in [4096, 1 << 20] {
        let refused = decode(stating(wide - 1), piece).err();
        assert_eq!(
            refused,
            Some(Error::IndexMismatch {
                plaintext: 100_000,
                reason: "a frame declares a window wider than the index's largest",
            }),
            "{piece}"
        );
        assert_eq!(decode(stating(wide), piece).unwrap(), plaintext, "{piece}");
    }
}

/// A file that is not zstd, one carrying bytes after its last frame, and
/// one ending inside a frame or holding none are refused, each where it
/// goes wrong.
#[test]
fn what_is_not_a_whole_zstd_file_is_refused() {
    assert_eq!(pass(b"COPY public.t", 1000, 64, 4096).err(), Some(Error::NotZstd { offset: 0 }));
    let file = streamed(&text(200_000, 2), 3, false, false);
    let mut trailed = file.clone();
    trailed.extend(b"tail");
    assert_eq!(
        pass(&trailed, 1000, trailed.len(), 4096).err(),
        Some(Error::NotZstd { offset: file.len() as u64 })
    );
    let cut = &file[..file.len() - 10];
    assert!(matches!(pass(cut, 1000, cut.len(), 4096).err(), Some(Error::Truncated { .. })));
    assert_eq!(pass(&[], 1000, 1, 4096).err(), Some(Error::Truncated { offset: 0 }));
}

/// A frame's checksum or stated size its plaintext contradicts fails the
/// pass that reads the frame from its header.
#[test]
fn a_frame_s_own_checks_are_compared() {
    let mut checked = streamed(&text(100_000, 3), 3, true, false);
    let last = checked.len() - 1;
    checked[last] ^= 1;
    assert!(matches!(pass(&checked, 1000, checked.len(), 4096).err(), Some(Error::Block { .. })));
    let mut file = sized(&text(5_000, 4), 3, false);
    assert!(matches!(Descriptor::read(&file, 0), Ok(Descriptor { content_size: Some(5_000), .. })));
    // Two bytes behind the magic and the descriptor, 256 less than the size.
    let stated = u16::from_le_bytes([file[5], file[6]]) + 1;
    file[5..7].copy_from_slice(&stated.to_le_bytes());
    let refused = pass(&file, 1000, file.len(), 4096).err();
    assert!(matches!(refused, Some(Error::Block { .. })), "libzstd's own: {refused:?}");
    // Its one block no longer the last, an empty one behind it, where libzstd
    // compares nothing (RT33).
    file[7] &= !1;
    file.extend([1, 0, 0]);
    let refused = pass(&file, 1000, file.len(), 4096).err();
    let ours =
        Some(Error::ContentSize { offset: file.len() as u64, stated: 5_001, decoded: 5_000 });
    assert_eq!(refused, ours);
}

/// A pallet whose stored bytes changed after its pass fails its CRC-32: a
/// stored block decodes to whatever it holds, so only the index's check sees
/// it.
#[test]
fn a_pallet_changed_since_its_pass_fails_its_check() {
    let plaintext: Vec<u8> = support::noise(400_000, 5);
    let file = streamed(&plaintext, 3, false, false);
    let whole = pass(&file, 100_000, file.len(), 1 << 20).unwrap();
    let task = whole.index.pallet(2).unwrap();
    let range = task.compressed_range();
    let mut changed = file[range.start as usize..range.end as usize].to_vec();
    changed[200] ^= 0x40;
    let mut out = vec![0u8; (task.plaintext_range().end - task.plaintext_range().start) as usize];
    let refused = task.decode(&whole.windows[2], &changed, &mut out).err();
    assert!(
        matches!(refused, Some(Error::PalletCheck { plaintext, .. }) if plaintext == task.plaintext_range().start)
    );
    let short = &whole.windows[2][..whole.windows[2].len() - 1];
    assert!(matches!(task.begin(short).err(), Some(Error::WindowLength { .. })));
}

/// A pass over `file` at a spacing of 100,000, keeping a checkpoint at its
/// start and none before plaintext 300,000: its first pallet holds parcel starts.
fn in_parcels(file: &[u8]) -> Pass {
    let keep = |c: &Checkpoint| c.plaintext == 0 || c.plaintext >= 300_000;
    let begun = Forward::new(Spacing::uniform(NonZeroU64::new(100_000).unwrap()));
    let snapshots = vec![begun.index()];
    run_keeping(&keep, begun, file, vec![Vec::new()], snapshots, Vec::new(), 1 << 16, 1 << 16)
        .unwrap()
}

/// **Each parcel of a pallet is checked as it ends**: a byte changed in a
/// parcel after a parcel start is refused there — decoded a parcel at a time,
/// the parcels before it handed out checked and it never — and a pallet of
/// several parcels decodes as the file's whole pass did.
#[test]
fn a_parcel_changed_since_its_pass_fails_its_own_check() {
    let file = streamed(&support::noise(400_000, 5), 3, false, false);
    let kept = in_parcels(&file);
    check_pallets(&file, &kept, 7_000);
    let task = kept.index.pallet(0).unwrap();
    let start = *task.parcel_starts().get(1).expect("a parcel start inside the first pallet");
    let range = task.compressed_range();
    let mut changed = file[range.start as usize..range.end as usize].to_vec();
    changed[(start.offset - range.start) as usize + 200] ^= 0x40;
    let mut out = vec![0u8; (task.plaintext_range().end - task.plaintext_range().start) as usize];
    let refused = task.decode(&[], &changed, &mut out).err();
    assert!(
        matches!(refused, Some(Error::PalletCheck { plaintext, .. }) if plaintext == start.plaintext),
        "{refused:?}"
    );
    let (parcels, refused) = by_parcel(&task, &[], &changed);
    assert!(parcels.concat() == kept.plaintext[..start.plaintext as usize], "the parcels before");
    assert!(
        matches!(refused, Some(Error::PalletCheck { plaintext, .. }) if plaintext == start.plaintext),
        "{refused:?}"
    );
}

/// A pallet that does not meet a parcel start where its index places it is
/// refused, as one that ends elsewhere is.
#[test]
fn a_parcel_start_the_decode_does_not_meet_is_refused() {
    let file = streamed(&support::noise(400_000, 5), 3, false, false);
    let kept = in_parcels(&file);
    let index = &kept.index;
    let mut parcel_starts = index.parcel_starts().to_vec();
    parcel_starts[1].offset += 1;
    let moved = Index::from_parts(
        index.spacing(),
        index.checkpoints().to_vec(),
        parcel_starts,
        index.frame_count(),
        index.largest_window(),
        index.end(),
    )
    .unwrap();
    let task = moved.pallet(0).unwrap();
    let range = task.compressed_range();
    let mut out = vec![0u8; (task.plaintext_range().end - task.plaintext_range().start) as usize];
    let refused = task.decode(&[], &file[range.start as usize..range.end as usize], &mut out);
    assert!(matches!(refused, Err(Error::IndexMismatch { .. })), "{refused:?}");
}

/// A frame of 1 KiB window: a block of three RLE tables, a stored block, a
/// block of `literals` raw literals repeating all three tables, and a last
/// stored block. Restated, the third is three bytes longer.
fn holding_rle(literals: usize) -> (Vec<u8>, Vec<u8>) {
    let mut file = pgdt_zstd_seek::FRAME_MAGIC.to_le_bytes().to_vec();
    file.extend([0, 0]);
    let block = |file: &mut Vec<u8>, kind: u32, body: &[u8], size: usize, last: bool| {
        let [a, b, c, _] = (u32::from(last) | kind << 1 | (size as u32) << 3).to_le_bytes();
        file.extend([a, b, c]);
        file.extend(body);
    };
    let mut plaintext = b"abcdefghijjjj".to_vec();
    // Ten raw literals, then one sequence under RLE tables: ten literals, a
    // new offset of one, a three-byte match.
    let mut first = vec![10 << 3];
    first.extend(b"abcdefghij");
    first.extend([1, 0x54, 10, 2, 0, 0b0000_0100]);
    block(&mut file, 2, &first, first.len(), false);
    let stored: Vec<u8> = (0..100u8).collect();
    block(&mut file, 0, &stored, stored.len(), false);
    plaintext.extend(&stored);
    // Repeating every table: the same codes, the offset's extra bits zero.
    let raw: Vec<u8> = (0..literals).map(|i| b'a' + (i % 26) as u8).collect();
    let mut third = vec![(literals as u8 & 0xF) << 4 | 1 << 2, (literals >> 4) as u8];
    third.extend(&raw);
    third.extend([1, 0xFC, 0b0000_0100]);
    block(&mut file, 2, &third, third.len(), false);
    plaintext.extend(&raw[..10]);
    plaintext.extend([raw[9]; 3]);
    plaintext.extend(&raw[10..]);
    let tail = b"the end".to_vec();
    block(&mut file, 0, &tail, tail.len(), true);
    plaintext.extend(&tail);
    (file, plaintext)
}

/// A boundary whose state holds an RLE table is a checkpoint only where the
/// block after it settles its resume: one carrying sequences that fits its
/// frame's largest block restated, or the frame's last. Where the
/// restatement would outgrow it — the third block is 1 KiB exactly — that
/// boundary and the one before it are passed over, and every pallet still
/// decodes.
#[test]
fn no_checkpoint_is_placed_where_its_resume_would_be_refused() {
    for (literals, refused) in [(1019, true), (1000, false)] {
        let (file, plaintext) = holding_rle(literals);
        assert!(reference(&file) == plaintext, "libzstd reads the frame");
        let whole = pass(&file, 1, file.len(), 4096).unwrap();
        assert!(whole.plaintext == plaintext);
        let checkpoints = whole.index.checkpoints();
        let holding = checkpoints.iter().filter(|c| matches!(c.start, Start::Block { .. })).count();
        // The stored block's boundary is never settled by the block after it
        // carrying no sequences; the third's is, unless it is refused; the
        // last's always is.
        assert_eq!(holding, if refused { 1 } else { 2 }, "{literals} literals");
        // What the pass passed over, a resume there refuses.
        let entropy = Entropy {
            huffman: None,
            literal_lengths: Table::Rle(10),
            offsets: Table::Rle(2),
            match_lengths: Table::Rle(0),
            repeat_offsets: [1, 1, 4],
        };
        let third = 6 + 3 + 17 + 3 + 100;
        let mut resume = Resume::new(1024, &entropy, &plaintext[..113]).unwrap();
        let read = resume.read(&file[third..], &mut vec![0u8; 4096]);
        assert_eq!(read.is_err(), refused, "{read:?}");
        for (c, window) in checkpoints.iter().zip(&whole.windows).skip(1) {
            let entropy = c.entropy(window).unwrap();
            assert_eq!(entropy.offsets, Table::Rle(2));
        }
        check_pallets(&file, &whole, 7);
        check_resumes(&file, &whole);
    }
}

/// A single-segment frame's window is its content size, here smaller than
/// the repeat offsets every frame starts with: a checkpoint inside it
/// resumes as though it declared the least window a descriptor states.
#[test]
fn a_frame_smaller_than_any_window_resumes_inside() {
    let mut file = pgdt_zstd_seek::FRAME_MAGIC.to_le_bytes().to_vec();
    file.extend([0b0010_0000, 6]);
    file.extend([3 << 3, 0, 0]);
    file.extend(b"abc");
    file.extend([1 | 3 << 3, 0, 0]);
    file.extend(b"def");
    let descriptor = Descriptor::read(&file, 0).unwrap();
    assert_eq!((descriptor.window, descriptor.content_size), (6, Some(6)));
    let whole = pass(&file, 1, file.len(), 4096).unwrap();
    assert_eq!(whole.plaintext, b"abcdef");
    let inside = whole.index.checkpoints()[1];
    assert!(matches!(inside.start, Start::Block { history: 3, .. }), "{inside:?}");
    check_pallets(&file, &whole, 1);
    check_resumes(&file, &whole);
}
