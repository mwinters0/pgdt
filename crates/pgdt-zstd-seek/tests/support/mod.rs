//! What the index tests write files with, and the oracle they are held to.
//!
//! **The files are written by someone else's encoder**: libzstd's, through
//! the `zstd` crate, at the levels and parameters a writer chooses; a
//! skippable frame and a header naming a dictionary are framed by hand.
//! **The oracle is the plaintext**, and libzstd's whole-stream decode.

#![allow(dead_code)]

use std::num::NonZeroU64;

use pgdt_zstd_seek::{Checkpoint, Error, Forward, Index, PalletTask, Progress, Spacing};

/// A deterministic stream of bytes from `seed`.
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
}

/// Text-like plaintext whose repeats reach back across blocks: lines drawn
/// from a vocabulary, and earlier lines copied whole from up to 1 MiB back.
pub fn text(len: usize, seed: u64) -> Vec<u8> {
    const WORDS: [&str; 12] = [
        "COPY",
        "public",
        "koji",
        "build",
        "task",
        "\\N",
        "2026-07-23",
        "noarch",
        "x86_64",
        "fedora",
        "rpm",
        "\t",
    ];
    let mut rng = Rng::new(seed);
    let mut out = Vec::with_capacity(len + 256);
    while out.len() < len {
        if out.len() > 4096 && rng.below(3) == 0 {
            let back = 1 + rng.below(out.len().min(1 << 20) as u64) as usize;
            let from = out.len() - back;
            let take = (20 + rng.below(200) as usize).min(back);
            let line = out[from..from + take].to_vec();
            out.extend(line);
        } else {
            for _ in 0..1 + rng.below(8) {
                out.extend(WORDS[rng.below(WORDS.len() as u64) as usize].as_bytes());
                out.push(b' ');
            }
            out.extend(rng.next().to_string().as_bytes());
            out.push(b'\n');
        }
    }
    out.truncate(len);
    out
}

/// Plaintext no block compresses, so every block is stored raw.
pub fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut rng = Rng::new(seed);
    (0..len).map(|_| rng.next() as u8).collect()
}

/// One frame of `plaintext` streamed at `level`, as `pg_dump` writes one: no
/// content size; a checksum where `checksum` asks, and libzstd's long-range
/// matching over a 128 MiB window where `long` does.
pub fn streamed(plaintext: &[u8], level: i32, checksum: bool, long: bool) -> Vec<u8> {
    let mut encoder = zstd::stream::Encoder::new(Vec::new(), level).unwrap();
    encoder.include_checksum(checksum).unwrap();
    encoder.include_contentsize(false).unwrap();
    if long {
        encoder.long_distance_matching(true).unwrap();
        encoder.window_log(27).unwrap();
    }
    std::io::copy(&mut &plaintext[..], &mut encoder).unwrap();
    encoder.finish().unwrap()
}

/// One frame of `plaintext` compressed at once, stating its content size.
pub fn sized(plaintext: &[u8], level: i32, checksum: bool) -> Vec<u8> {
    let mut compressor = zstd::bulk::Compressor::new(level).unwrap();
    compressor.include_checksum(checksum).unwrap();
    compressor.compress(plaintext).unwrap()
}

/// A skippable frame of `len` bytes, its magic's low nibble `nibble`.
pub fn skippable(nibble: u8, len: usize) -> Vec<u8> {
    let mut out = (0x184D_2A50u32 | u32::from(nibble & 0xF)).to_le_bytes().to_vec();
    out.extend((len as u32).to_le_bytes());
    out.extend((0..len).map(|i| i as u8));
    out
}

/// libzstd's whole-stream decode of a file of zstd frames.
pub fn reference(file: &[u8]) -> Vec<u8> {
    zstd::stream::decode_all(file).unwrap()
}

/// What one forward pass made of a file.
#[derive(Debug)]
pub struct Pass {
    pub index: Index,
    /// Each checkpoint's window, the first's empty.
    pub windows: Vec<Vec<u8>>,
    /// The index as the pass answered it as each checkpoint was placed: what
    /// a pass interrupted there leaves.
    pub snapshots: Vec<Index>,
    pub plaintext: Vec<u8>,
}

/// A forward pass over `file`, fed `input` bytes and `output` bytes of room
/// a call.
pub fn pass(
    file: &[u8],
    spacing: u64,
    input: usize,
    output: usize,
) -> pgdt_zstd_seek::Result<Pass> {
    pass_spaced(file, Spacing::uniform(NonZeroU64::new(spacing).unwrap()), input, output)
}

/// [`pass`] at `spacing`'s two lengths.
pub fn pass_spaced(
    file: &[u8],
    spacing: Spacing,
    input: usize,
    output: usize,
) -> pgdt_zstd_seek::Result<Pass> {
    let forward = Forward::new(spacing);
    let snapshots = vec![forward.index()];
    run(forward, file, vec![Vec::new()], snapshots, Vec::new(), input, output)
}

/// Drive `forward` over `file` from its position to the end.
pub fn run(
    forward: Forward,
    file: &[u8],
    windows: Vec<Vec<u8>>,
    snapshots: Vec<Index>,
    plaintext: Vec<u8>,
    input: usize,
    output: usize,
) -> pgdt_zstd_seek::Result<Pass> {
    run_keeping(&|_| true, forward, file, windows, snapshots, plaintext, input, output)
}

/// [`run`], each checkpoint `keep` does not keep withdrawn as it is placed; and
/// each parcel the pass opens said by the step that opens it.
#[allow(clippy::too_many_arguments)]
pub fn run_keeping(
    keep: &dyn Fn(&Checkpoint) -> bool,
    mut forward: Forward,
    file: &[u8],
    mut windows: Vec<Vec<u8>>,
    mut snapshots: Vec<Index>,
    mut plaintext: Vec<u8>,
    input: usize,
    output: usize,
) -> pgdt_zstd_seek::Result<Pass> {
    let (mut out, mut opened) = (vec![0u8; output], Vec::new());
    let from = forward.compressed_position();
    loop {
        let at = forward.compressed_position() as usize;
        let fed = &file[at..file.len().min(at + input)];
        let step = forward.read(fed, &mut out)?;
        plaintext.extend_from_slice(&out[..step.progress.produced]);
        opened.extend(step.parcel_start);
        if let Some(checkpoint) = step.checkpoint {
            match keep(&checkpoint) {
                true => {
                    windows.push(forward.window().to_vec());
                    snapshots.push(forward.index());
                }
                false => {
                    forward.withdraw();
                    assert_eq!(Some(&forward.index()), snapshots.last());
                }
            }
        }
        if step.progress == Progress::default() && step.parcel_start.is_none() {
            assert!(fed.is_empty(), "a pass fed bytes and room took neither");
            break;
        }
    }
    let index = forward.finish()?;
    let starts = index.parcel_starts().iter().map(|start| start.offset);
    let starts: Vec<u64> = starts.filter(|start| *start > from).collect();
    assert_eq!(opened, starts, "each parcel past where the pass began");
    Ok(Pass { index, windows, snapshots, plaintext })
}

/// Every pallet of `pass` decoded alone from its checkpoint, whole and fed in
/// pieces of `piece` bytes, is the plaintext's.
pub fn check_pallets(file: &[u8], pass: &Pass, piece: usize) {
    let index = &pass.index;
    for pallet in 0..index.pallet_count() {
        let task = index.pallet(pallet).unwrap();
        let (plain, packed) = (task.plaintext_range(), task.compressed_range());
        let expected = &pass.plaintext[plain.start as usize..plain.end as usize];
        let compressed = &file[packed.start as usize..packed.end as usize];
        let mut whole = vec![0u8; expected.len()];
        task.decode(&pass.windows[pallet], compressed, &mut whole)
            .unwrap_or_else(|e| panic!("pallet {pallet}: {e}"));
        assert!(whole == expected, "pallet {pallet} decoded whole");

        let mut read = task.begin(&pass.windows[pallet]).unwrap();
        let (mut decoded, mut out) = (Vec::new(), vec![0u8; piece]);
        while !read.is_finished() {
            let at = (read.compressed_position() - packed.start) as usize;
            let fed = &compressed[at..compressed.len().min(at + piece)];
            let end = read.parcel_end();
            let step = read.read(fed, &mut out).unwrap();
            decoded.extend_from_slice(&out[..step.produced]);
            assert!(read.position() <= end, "pallet {pallet} read past a parcel's end");
        }
        assert!(decoded == expected, "pallet {pallet} decoded in pieces of {piece}");

        let (parcels, refused) = by_parcel(&task, &pass.windows[pallet], compressed);
        assert_eq!(refused, None, "pallet {pallet} decoded a parcel at a time");
        assert!(parcels.concat() == expected, "pallet {pallet} decoded a parcel at a time");
    }
}

/// `task`'s pallet, `compressed` its bytes, decoded a parcel at a time by one
/// decode, each parcel into room exactly its length and every byte after it
/// fed: each read stops at the parcel's end, reaching it checked and resting at
/// the next parcel start's compressed offset. Answers each parcel's plaintext,
/// and the refusal of the first that does not decode.
pub fn by_parcel(
    task: &PalletTask,
    window: &[u8],
    compressed: &[u8],
) -> (Vec<Vec<u8>>, Option<Error>) {
    let (starts, packed) = (task.parcel_starts(), task.compressed_range());
    let mut read = task.begin(window).unwrap();
    let mut parcels = Vec::new();
    for (k, start) in starts.iter().enumerate() {
        let end = starts.get(k + 1).map_or(task.plaintext_range().end, |s| s.plaintext);
        assert_eq!(read.parcel(), k);
        assert_eq!((read.checked(), read.parcel_end()), (start.plaintext, end), "parcel {k}");
        let mut out = vec![0u8; (end - start.plaintext) as usize];
        let mut written = 0;
        while read.parcel() == k {
            let at = (read.compressed_position() - packed.start) as usize;
            match read.read(&compressed[at..], &mut out[written..]) {
                Ok(step) => written += step.produced,
                Err(refused) => return (parcels, Some(refused)),
            }
            assert!(read.position() <= end, "parcel {k} read past its end");
        }
        assert_eq!((written, read.checked()), (out.len(), end), "parcel {k} checked once whole");
        match starts.get(k + 1) {
            Some(next) => assert_eq!(read.compressed_position(), next.offset, "parcel {k}'s rest"),
            None => assert!(read.is_finished(), "the last parcel ends the pallet"),
        }
        parcels.push(out);
    }
    (parcels, None)
}

/// A pass resumed at each checkpoint of `pass`, from the index an
/// interrupted pass answered there — read back through its parts, as a
/// caller persisting it hands it back — builds the same index and the
/// plaintext after it.
pub fn check_resumes(file: &[u8], pass: &Pass) {
    check_resumes_keeping(&|_| true, file, pass);
}

/// [`check_resumes`] of a pass withdrawing each checkpoint `keep` does not keep.
pub fn check_resumes_keeping(keep: &dyn Fn(&Checkpoint) -> bool, file: &[u8], pass: &Pass) {
    let checkpoints = pass.index.checkpoints();
    for at in 0..checkpoints.len() {
        let snapshot = &pass.snapshots[at];
        let open = checkpoints[..=at].to_vec();
        assert_eq!(snapshot.checkpoints(), &open[..], "the index answered at checkpoint {at}");
        let closed: Vec<_> = pass
            .index
            .parcel_starts()
            .iter()
            .copied()
            .filter(|s| s.offset < open[at].offset)
            .collect();
        assert_eq!(
            snapshot.parcel_starts(),
            &closed[..],
            "the parcel starts answered at checkpoint {at}"
        );
        let (frames, largest) = (snapshot.frame_count(), snapshot.largest_window());
        let index =
            Index::from_parts(snapshot.spacing(), open, closed, frames, largest, None).unwrap();
        let forward = Forward::resume(&index, &pass.windows[at]).unwrap();
        let before = checkpoints[at].plaintext as usize;
        let resumed = run_keeping(
            keep,
            forward,
            file,
            pass.windows[..=at].to_vec(),
            pass.snapshots[..=at].to_vec(),
            pass.plaintext[..before].to_vec(),
            1 << 16,
            100_000,
        )
        .unwrap();
        assert_eq!(resumed.index, pass.index, "resumed at checkpoint {at}");
        assert!(resumed.plaintext == pass.plaintext, "plaintext resumed at checkpoint {at}");
        assert!(resumed.windows == pass.windows, "windows resumed at checkpoint {at}");
    }
}
