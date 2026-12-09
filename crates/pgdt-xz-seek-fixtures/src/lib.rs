//! Builds `pgdt-xz-seek`'s differential fixture corpus.
//!
//! [`ensure_corpus`] is the entry point: it is idempotent, safe to call
//! from several processes at once, and is called both by this crate's binary
//! and by the test harness on first use, so `cargo test` needs no separate
//! step.
//!
//! Two properties are load-bearing, and both come from
//! `docs/design/decisions.md`, "D276":
//!
//! * **The inputs are synthesized, never read from the system.**
//! * **The bytes are a function of this crate's source and of the system
//!   `xz`.** The stamp file records both — the source's fingerprint and the
//!   first line of `xz --version` — so a corpus built by a different `xz` is
//!   rebuilt rather than trusted.

#![forbid(unsafe_code)]

/// The CRC32 the container writes over its headers.
///
/// Public because a test that damages a fixture *in memory* — patching a filter
/// id into a block header, say — has to repair the header's own CRC32 or it is
/// testing the CRC32 rather than what it patched. The generator's own uses are
/// the stream flags it rewrites for `reserved-check.xz`, and the index and
/// footer it rebuilds for `index-span-overflow.xz`.
pub mod crc32;
mod rng;

/// The bench corpus the measurement regime takes its figures over. Built by
/// its own subcommand into a staging directory the caller names, and reached by
/// nothing in `cargo test` — see the module docs for why each of those is a
/// separation rather than an omission.
pub mod bench;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub use rng::{noise, synth};

/// The generator's own source, hashed into the stamp, so any edit at all
/// rebuilds (`docs/design/decisions.md`, "D276").
const SOURCES: &[&str] =
    &[include_str!("lib.rs"), include_str!("rng.rs"), include_str!("crc32.rs")];

/// FNV-1a over `SOURCES`. Not a cryptographic claim: the input is this
/// crate's own source, and the only adversary is a forgetful edit.
pub fn generator_fingerprint() -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for s in SOURCES {
        for b in s.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

/// One generated file.
pub struct Fixture {
    /// File name inside [`corpus_dir`].
    pub name: &'static str,
    /// What this fixture is in the corpus to exercise. An `R<n>` names a
    /// requirement of `docs/design/historical/xz-seek-initial.md`, as a string.
    pub exercises: &'static str,
    /// `xz -t` accepts the file. Damaged fixtures do not; the reserved-check
    /// fixture does, with a warning and exit status 2.
    pub intact: bool,
}

/// The corpus.
pub const FIXTURES: &[Fixture] = &[
    Fixture {
        name: "one-block.xz",
        exercises: "the non-seekable path; decode-from-zero correctness",
        intact: true,
    },
    Fixture {
        name: "many-blocks.xz",
        exercises: "block-granular seeking, and the index-in-one-read path",
        intact: true,
    },
    Fixture {
        name: "bulk-blocks.xz",
        exercises: "256 blocks of 64 KiB, which is enough of them that a bulk \
                    range read's workers overlap in time",
        intact: true,
    },
    Fixture {
        name: "many-streams.xz",
        exercises: "the footer walk, and cross-stream offset arithmetic",
        intact: true,
    },
    Fixture {
        name: "many-streams-uneven.xz",
        exercises: "that the table is built from each stream's own index",
        intact: true,
    },
    Fixture {
        name: "stream-padding.xz",
        exercises: "the padding xz permits between streams; the smallest intact \
                    non-empty fixture, so the exhaustive sweep runs here",
        intact: true,
    },
    Fixture {
        name: "check-none.xz",
        exercises: "R6's `none` case, and the seek-away escape having nothing to complete",
        intact: true,
    },
    Fixture { name: "check-crc32.xz", exercises: "CRC32 verification", intact: true },
    Fixture {
        name: "check-crc64.xz",
        exercises: "CRC64 verification, over the same plaintext as the other three",
        intact: true,
    },
    Fixture { name: "check-sha256.xz", exercises: "SHA-256 verification", intact: true },
    Fixture {
        name: "filter-x86.xz",
        exercises: "a BCJ filter ahead of LZMA2 in the chain",
        intact: true,
    },
    Fixture {
        name: "filter-delta.xz",
        exercises: "the delta filter, whose properties are one byte of distance",
        intact: true,
    },
    Fixture {
        name: "large-dict.xz",
        exercises: "R5's memory limit: a 64 MiB declared dictionary over a 100 KB input",
        intact: true,
    },
    Fixture {
        name: "truncated-block.xz",
        exercises: "R7's truncation, cut two fifths of the way to the index",
        intact: false,
    },
    Fixture {
        name: "truncated-index.xz",
        exercises: "R7's truncation, cut inside the index",
        intact: false,
    },
    Fixture {
        name: "truncated-footer.xz",
        exercises: "R7's truncation, cut inside the stream footer — the first read the walk makes",
        intact: false,
    },
    Fixture {
        name: "not-xz.bin",
        exercises: "`NotXz` against `Truncated`: a tail failure in a file that never claimed to be xz",
        intact: false,
    },
    Fixture {
        name: "corrupt-payload-check.xz",
        exercises: "R7's check failure — a bit flipped inside a stored LZMA2 chunk, so the \
                    block runs to its declared length with wrong bytes and only the check \
                    can catch it",
        intact: false,
    },
    Fixture {
        name: "corrupt-payload-derail.xz",
        exercises: "`BlockDataError` — the same base, flipped inside a range-coded chunk \
                    instead, so the payload never becomes a complete block",
        intact: false,
    },
    Fixture {
        name: "corrupt-index.xz",
        exercises: "a bad index caught by its own CRC32, before it produces wrong offsets",
        intact: false,
    },
    Fixture {
        name: "corrupt-footer.xz",
        exercises: "the handoff's own recipe for that row — a flipped byte in the stream \
                    footer, which fails at the very first read the walk makes",
        intact: false,
    },
    Fixture {
        name: "header-declared-sizes.xz",
        exercises: "the `cu` branch of the block header parse, which only the threaded encoder writes",
        intact: true,
    },
    Fixture {
        name: "empty-stream.xz",
        exercises: "a 32-byte file: one stream, zero blocks",
        intact: true,
    },
    Fixture {
        name: "mixed-checks.xz",
        exercises: "the per-stream check lookup, CRC64 then CRC32 in one file",
        intact: true,
    },
    Fixture {
        name: "trailing-padding.xz",
        exercises: "a backward walk that must not read end-of-file padding as a footer",
        intact: true,
    },
    Fixture {
        name: "reserved-check.xz",
        exercises: "`UnsupportedCheck`, which xz cannot produce; byte-patched, both CRC32s repaired",
        intact: true,
    },
    Fixture {
        name: "mixed-dict-streams.xz",
        exercises: "two streams declaring different LZMA2 dictionaries, so a first block's \
                    dictionary bounds a stream and not a file",
        intact: true,
    },
    Fixture {
        name: "mixed-dict-blocks.xz",
        exercises: "one stream whose second block declares a larger dictionary than its \
                    first — the shape a per-stream bound understates",
        intact: true,
    },
    Fixture {
        name: "corrupt-block-header.xz",
        exercises: "a first block header whose own CRC32 fails, over an index that still \
                    walks — the one file on which a stream's dictionary is not known",
        intact: false,
    },
    Fixture {
        name: "index-span-overflow.xz",
        exercises: "an index whose records sum into the last twelve bytes of the address \
                    space, so deriving the stream's start from it overflows",
        intact: false,
    },
];

/// `generated/`, inside this package's own directory, so the package extracts
/// as it stands. Gitignored.
pub fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("generated")
}

/// The path of one fixture, whether or not it has been generated.
pub fn path(name: &str) -> PathBuf {
    corpus_dir().join(name)
}

/// Build the corpus if it is absent or stale, and return its directory.
///
/// Idempotent, and safe against other processes doing the same thing: every
/// file is written to a uniquely named temporary and renamed into place, and
/// the stamp is renamed last.
///
/// **Stale files are not pruned.** This rebuilds what [`FIXTURES`] names and
/// removes nothing else, so a tree that built the corpus before a rename keeps
/// a file no test reads. Nothing iterates the directory, so it misleads a
/// person rather than a run; delete it, or the whole directory, by hand.
pub fn ensure_corpus() -> io::Result<PathBuf> {
    // xz: XZ6 — `xz` compresses deterministically, so a corpus regenerated from
    // the same source and the same `xz` is the same bytes.
    let dir = corpus_dir();
    let stamp = current_stamp()?;
    if is_current(&dir, &stamp) {
        return Ok(dir);
    }
    fs::create_dir_all(&dir)?;
    build_into(&dir)?;
    write_atomic(&dir, ".stamp", stamp.as_bytes())?;
    Ok(dir)
}

fn is_current(dir: &Path, stamp: &str) -> bool {
    match fs::read_to_string(dir.join(".stamp")) {
        Ok(found) if found == stamp => {}
        _ => return false,
    }
    FIXTURES.iter().all(|f| dir.join(f.name).exists())
}

/// The stamp's `fixtures-gen` tag is the package's name before it moved here,
/// kept: renaming it would rebuild every corpus for nothing.
fn current_stamp() -> io::Result<String> {
    let out = Command::new("xz").arg("--version").output()?;
    if !out.status.success() {
        return Err(io::Error::other("`xz --version` failed"));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let first = text.lines().next().unwrap_or("").trim();
    Ok(format!("fixtures-gen {:016x}\n{first}\n", generator_fingerprint()))
}

// ---------------------------------------------------------------------------
// Recipes
// ---------------------------------------------------------------------------

/// Write every fixture into `dir`, unconditionally and with no stamp.
///
/// Public so a test can build a second copy somewhere else and diff it against
/// the corpus, which is what checks that the recipes are deterministic — the
/// one property the whole differential harness rests on.
pub fn build_into(dir: &Path) -> io::Result<()> {
    // 1..6 — the shapes.
    let one_block = xz(dir, &["-3", "-T1"], &synth(1, 512 * 1024))?;
    write_atomic(dir, "one-block.xz", &one_block)?;

    let many_blocks =
        xz(dir, &["-3", "-T1", "--block-size=65536"], &synth(2, MANY_BLOCKS_UNCOMPRESSED))?;
    write_atomic(dir, "many-blocks.xz", &many_blocks)?;

    // The bulk path's fixture: 256 blocks, which is what makes a worker pool's
    // blocks overlap in time rather than merely exist. `many-blocks.xz` has the
    // same block size and cannot — sixteen blocks is fewer than the cores this
    // is meant to saturate.
    //
    // **The 64 KiB dictionary is what keeps it affordable**, and it is the same
    // argument `stream-padding.xz`'s recipe makes: `-3` declares 4 MiB whatever
    // the input is, and every block a reader restarts allocates one. Sized to
    // the block, the dictionary can still match across a whole block and costs
    // a 64th of the zeroing — which is paid on every restart, of which a
    // 256-block fixture invites a great many.
    //
    // **The dictionary equalling the block size is now load-bearing for a
    // second reason.** `tests/footprint.rs` measures a live decode's resident
    // set, and RSS counts only the pages a decoder touched, so it needs a
    // fixture whose whole dictionary one block fills, and reads this one. Raising the dictionary here leaves every differential green and
    // makes that measurement meaningless; see `docs/design/decisions.md`,
    // "D273" and "D278".
    let bulk_blocks = xz(
        dir,
        &["-T1", "--block-size=65536", "--lzma2=preset=3,dict=64KiB"],
        &synth(23, BULK_BLOCKS_UNCOMPRESSED),
    )?;
    write_atomic(dir, "bulk-blocks.xz", &bulk_blocks)?;

    let mut many_streams = Vec::new();
    for seed in 3..6u64 {
        many_streams.extend_from_slice(&xz(
            dir,
            &["-3", "-T1", "--block-size=65536"],
            &synth(seed, 192 * 1024),
        )?);
    }
    write_atomic(dir, "many-streams.xz", &many_streams)?;

    let mut uneven = Vec::new();
    uneven.extend_from_slice(&xz(
        dir,
        &["-3", "-T1", "--block-size=32768"],
        &synth(6, 256 * 1024),
    )?);
    uneven.extend_from_slice(&xz(dir, &["-3", "-T1"], &synth(7, 192 * 1024))?);
    uneven.extend_from_slice(&xz(
        dir,
        &["-3", "-T1", "--block-size=131072"],
        &synth(8, 320 * 1024),
    )?);
    write_atomic(dir, "many-streams-uneven.xz", &uneven)?;

    // The smallest intact non-empty fixture, and deliberately so: two streams of 512
    // uncompressed bytes in two blocks each, which is 1024 bytes and therefore
    // an exhaustive `(offset, len)` sweep of half a million pairs.
    //
    // **The 4 KiB dictionary is what makes that sweep affordable.** `-3` declares
    // 4 MiB whatever the input size, and every block a reader restarts allocates
    // one — so the exhaustive sweep, which restarts hundreds of thousands of
    // times, would spend its whole runtime zeroing dictionaries for a file of a
    // thousand bytes. 4 KiB is LZMA2's floor and larger than the file.
    let block = format!("--block-size={SMALLEST_BLOCK}");
    let smallest = &["-T1", &block, "--lzma2=preset=3,dict=4KiB"];
    let mut padded = xz(dir, smallest, &synth(9, 512))?;
    padded.extend_from_slice(&[0u8; 4]);
    padded.extend_from_slice(&xz(dir, smallest, &synth(10, 512))?);
    write_atomic(dir, "stream-padding.xz", &padded)?;

    // 7..10 — every check type over one plaintext, so the four differ in
    // nothing but the check.
    let check_input = synth(11, 128 * 1024);
    for (name, arg) in [
        ("check-none.xz", "--check=none"),
        ("check-crc32.xz", "--check=crc32"),
        ("check-crc64.xz", "--check=crc64"),
        ("check-sha256.xz", "--check=sha256"),
    ] {
        let bytes = xz(dir, &["-3", "-T1", "--block-size=32768", arg], &check_input)?;
        write_atomic(dir, name, &bytes)?;
    }

    // 11..12 — filter chains beyond bare LZMA2.
    let x86 = xz(
        dir,
        &["-T1", "--x86", "--lzma2=preset=3", "--block-size=65536"],
        &synth(12, 256 * 1024),
    )?;
    write_atomic(dir, "filter-x86.xz", &x86)?;
    let delta = xz(
        dir,
        &["-T1", "--delta=dist=4", "--lzma2=preset=3", "--block-size=65536"],
        &synth(13, 256 * 1024),
    )?;
    write_atomic(dir, "filter-delta.xz", &delta)?;

    // 13 — `-9` declares a 64 MiB dictionary whatever the input size, so the
    // memory limit's fixture costs 100 KB rather than 64 MiB.
    // xz: XZ3 — `-9` declares 64 MiB over any input, and no preset declares more.
    let large_dict = xz(dir, &["-9", "-T1"], &synth(14, 100_000))?;
    write_atomic(dir, "large-dict.xz", &large_dict)?;

    // 14..17 — damage, at offsets derived from the file's own structure rather
    // than hardcoded, so a recipe change above cannot silently move a cut off
    // the feature it was aimed at; the block cut is a fraction of the way to
    // the index, which the payloads all but fill.
    let index_at = index_start(&many_blocks);
    write_atomic(dir, "truncated-block.xz", &many_blocks[..index_at * 2 / 5])?;
    write_atomic(
        dir,
        "truncated-index.xz",
        &many_blocks[..index_at + (many_blocks.len() - 12 - index_at) / 2],
    )?;
    write_atomic(dir, "truncated-footer.xz", &many_blocks[..many_blocks.len() - 6])?;

    let mut not_xz = synth(15, 64 * 1024);
    not_xz[..6].copy_from_slice(b"NOTXZ\n");
    write_atomic(dir, "not-xz.bin", &not_xz)?;

    // 18..19 — two flipped bits inside one base file's block payloads. The pair
    // differs in nothing but the flip point, and the flip point is what decides
    // which error the file lands on.
    //
    // The base's two blocks are built to make each verdict structural rather
    // than found by experiment. Its first block is [`noise`], which LZMA2 cannot
    // compress and therefore stores verbatim: a bit flipped inside a stored
    // chunk changes the block's bytes and touches no framing, so the block still
    // decodes to its declared length and the integrity check is the only thing
    // that can notice. Its second is [`synth`], which LZMA2 range-codes: a bit
    // flipped there leaves the range decoder unable to finish the chunk — the
    // format requires its code word to reach zero — so the payload never becomes
    // a complete block.
    // xz: XZ13 — a stored chunk is the plaintext verbatim, and a coded chunk must
    // end on a zero code word.
    let mut corrupt_input = noise(21, CORRUPT_BASE_BLOCK);
    corrupt_input.extend_from_slice(&synth(22, CORRUPT_BASE_BLOCK));
    let corrupt_base = xz(dir, &["-3", "-T1", "--block-size=65536"], &corrupt_input)?;

    let mut corrupt_check = corrupt_base.clone();
    corrupt_check[stored_chunk_byte(&corrupt_base)] ^= 0x01;
    write_atomic(dir, "corrupt-payload-check.xz", &corrupt_check)?;

    let mut corrupt_derail = corrupt_base.clone();
    corrupt_derail[coded_chunk_byte(&corrupt_base)] ^= 0x01;
    write_atomic(dir, "corrupt-payload-derail.xz", &corrupt_derail)?;

    let mut corrupt_index = many_blocks.clone();
    corrupt_index[index_at + 6] ^= 0x01;
    write_atomic(dir, "corrupt-index.xz", &corrupt_index)?;

    // The two land at different points in the walk, which is why the row gets
    // both: the index's own CRC32 catches the first, while the second makes the
    // very first read the walk performs — the stream footer — fail its CRC32,
    // so the index is never located at all.
    let mut corrupt_footer = many_blocks.clone();
    let n = corrupt_footer.len();
    corrupt_footer[n - 8] ^= 0x01;
    write_atomic(dir, "corrupt-footer.xz", &corrupt_footer)?;

    // 22..26 — the five branches nothing above reaches.
    //
    // The threaded encoder declares both sizes in each block header and the
    // single-threaded one does not (XZ4), so `-T4` is what makes this the `cu`
    // fixture. The real corpus file declares neither, so without it the
    // declared-size branch of the header parse would ship unexercised.
    // xz: XZ4 — `-T4` declares both sizes in every block header, `-T1` neither.
    let declared = xz(dir, &["-1", "-T4", "--block-size=1MiB"], &synth(16, 4 << 20))?;
    write_atomic(dir, "header-declared-sizes.xz", &declared)?;

    let empty = xz(dir, &["-T1"], b"")?;
    write_atomic(dir, "empty-stream.xz", &empty)?;

    let mut mixed =
        xz(dir, &["-3", "-T1", "--block-size=32768", "--check=crc64"], &synth(17, 128 * 1024))?;
    mixed.extend_from_slice(&xz(
        dir,
        &["-3", "-T1", "--block-size=32768", "--check=crc32"],
        &synth(18, 128 * 1024),
    )?);
    write_atomic(dir, "mixed-checks.xz", &mixed)?;

    let mut trailing = xz(dir, &["-3", "-T1", "--block-size=16384"], &synth(19, 64 * 1024))?;
    trailing.extend_from_slice(&[0u8; 8]);
    write_atomic(dir, "trailing-padding.xz", &trailing)?;

    let reserved = patch_check_id(
        &xz(dir, &["-3", "-T1", "--block-size=16384", "--check=crc64"], &synth(20, 64 * 1024))?,
        RESERVED_CHECK_ID,
    );
    write_atomic(dir, "reserved-check.xz", &reserved)?;

    // 27..28 — the two files whose filter chain is not the same everywhere.
    //
    // Every other fixture but `corrupt-block-header.xz`, which is the second of
    // these with one bit flipped, declares one chain across every block it has,
    // so the dictionary a block header carries has never varied *within* a file
    // in either direction. Both of these vary it, on the two axes the format
    // allows, and each is one `xz` invocation away from an ordinary file.
    //
    // Across streams: `cat` of a 64 KiB-dictionary stream and a 1 MiB one,
    // which is what makes a first block's dictionary a **stream's** fact rather
    // than a file's — the shape the koji multistream download has 31,150 of.
    let mut dict_streams = xz(
        dir,
        &["-T1", "--block-size=65536", "--lzma2=preset=3,dict=64KiB"],
        &synth(24, 128 * 1024),
    )?;
    dict_streams.extend_from_slice(&xz(
        dir,
        &["-T1", "--block-size=65536", "--lzma2=preset=3,dict=1MiB"],
        &synth(25, 128 * 1024),
    )?);
    write_atomic(dir, "mixed-dict-streams.xz", &dict_streams)?;

    // Within one stream: `--block-list` naming two different `--filtersN=`
    // chains makes `xz` call `lzma_filters_update()` between the blocks (XZ23),
    // so block 1 declares 64 KiB and block 2 declares 1 MiB in one stream that
    // `xz -dc` round-trips. `1:64KiB` sizes the first block and `2:0` gives the
    // second the rest of the input, so the block sizes follow the input length.
    // xz: XZ23 — a stream's blocks share one chain unless the producer changes
    // it, and `xz` can, given two `--filtersN=` chains.
    let dict_blocks = xz(
        dir,
        &[
            "-T1",
            "--filters1=lzma2:preset=3,dict=64KiB",
            "--filters2=lzma2:preset=3,dict=1MiB",
            "--block-list=1:64KiB,2:0",
        ],
        &synth(26, MIXED_DICT_BLOCKS_UNCOMPRESSED),
    )?;
    write_atomic(dir, "mixed-dict-blocks.xz", &dict_blocks)?;

    // 29 — the file on which a stream's first block header cannot be read at
    // all, while its index is untouched and the walk succeeds. The base is
    // `mixed-dict-blocks.xz`, so the stream whose dictionary is unknown is one
    // whose *second* block declares 1 MiB: charging the unreadable header zero
    // would understate a stream the reader really does allocate for.
    //
    // The flip lands in the block header's own trailing CRC32, which is the
    // narrowest damage that makes the header unparseable: every other byte of
    // the file, the index's records and both stream CRC32s included, is exactly
    // what `xz` wrote, so nothing but the header parse can notice.
    // xz: XZ25 — `xz --list -vv` reads every block header, so it cannot list this
    // file, which the walk reads.
    let mut corrupt_header = dict_blocks.clone();
    corrupt_header[first_block_header_crc(&dict_blocks)] ^= 0x01;
    write_atomic(dir, "corrupt-block-header.xz", &corrupt_header)?;

    // 30 — the index a backward walk cannot derive a stream start from, because
    // the subtraction that would do it runs off the bottom of the address
    // space. The base is a two-block stream built with the smallest recipe
    // there is: the file is the arithmetic and nothing else, so it costs a few
    // hundred bytes.
    let overflow_base = xz(dir, smallest, &synth(27, 2 * SMALLEST_BLOCK))?;
    write_atomic(dir, "index-span-overflow.xz", &index_span_overflow(&overflow_base))?;

    Ok(())
}

/// `mixed-dict-blocks.xz`'s first block, and the whole file: a 64 KiB block
/// under the small dictionary and 128 KiB under the large one.
///
/// The first is the `--block-list` entry's own size and is what makes the split
/// land where the fixture needs it; the second is three of them, so a test
/// reading a decode's length against either does not have to re-derive what the
/// recipe fixed.
pub const MIXED_DICT_BLOCKS_FIRST: usize = 64 * 1024;
pub const MIXED_DICT_BLOCKS_UNCOMPRESSED: usize = 3 * MIXED_DICT_BLOCKS_FIRST;

/// The block size of the corpus's smallest recipe, which `stream-padding.xz`
/// and `index-span-overflow.xz` share.
///
/// Named rather than written twice because the second of those puts the number
/// in its own crafted index: the records claim the real uncompressed sizes and
/// craft only the unpadded ones, and a recipe change that moved the block size
/// would otherwise leave that claim quietly false.
pub const SMALLEST_BLOCK: usize = 256;

/// The uncompressed size of one `many-blocks.xz` block, and of the whole file.
pub const MANY_BLOCKS_BLOCK: usize = 64 * 1024;
pub const MANY_BLOCKS_UNCOMPRESSED: usize = 16 * MANY_BLOCKS_BLOCK;

/// The block size of `bulk-blocks.xz`, its block count, and the whole file's
/// uncompressed size. Named because the range property reads its ranges off
/// them rather than off a table, so a recipe change moves the ranges with it.
pub const BULK_BLOCKS_BLOCK: usize = 64 * 1024;
pub const BULK_BLOCKS_COUNT: usize = 256;
pub const BULK_BLOCKS_UNCOMPRESSED: usize = BULK_BLOCKS_COUNT * BULK_BLOCKS_BLOCK;

/// The uncompressed size of each block of the corrupt-payload pair's base, and
/// of the whole base file. Named because the corpus tests read a decode's length
/// against them.
pub const CORRUPT_BASE_BLOCK: usize = 64 * 1024;
pub const CORRUPT_BASE_UNCOMPRESSED: usize = 2 * CORRUPT_BASE_BLOCK;

/// A byte inside the first block's **stored** LZMA2 chunk.
///
/// The first block is [`noise`], so LZMA2 stores it verbatim: control byte,
/// two size bytes, then the data. Flipping a byte of that data changes what the
/// block decodes to and changes nothing else — the chunk's declared size is
/// still consumed exactly and there is no range coder to derail — so the block
/// reaches its full declared length with wrong bytes in it and the integrity
/// check is the only thing that can catch it.
///
/// **Derived from the file rather than searched for**, which is the whole point:
/// the previous flip point was found by experiment in a range-coded chunk, and a
/// coincidence is what it would have taken to make it a check failure. LZMA2
/// requires the range decoder's code word to be zero at the end of a chunk, so a
/// flip in coded data lands on a data error with probability 1 − 2⁻³².
fn stored_chunk_byte(base: &[u8]) -> usize {
    // xz: XZ13 — an incompressible chunk is stored, so a flip in it reaches only
    // the output and the check.
    first_payload(base) + 3 + 1024
}

/// A byte in the middle of the second block's **range-coded** LZMA2 chunk.
///
/// The second block is [`synth`], which LZMA2 compresses, and the midpoint
/// between the first block's stored data and the file's index is inside its
/// payload by a wide margin. The flip leaves the range decoder unable to finish,
/// so the payload never becomes a complete block.
fn coded_chunk_byte(base: &[u8]) -> usize {
    // xz: XZ13 — a coded chunk must end on a zero code word, so a flip in it is a
    // data error with probability 1 − 2⁻³².
    let stored_end = first_payload(base) + 3 + CORRUPT_BASE_BLOCK;
    (stored_end + index_start(base)) / 2
}

/// Where a single-stream file's first block payload begins: past the 12-byte
/// stream header and the block header, whose real size is `(first byte + 1) * 4`.
fn first_payload(bytes: &[u8]) -> usize {
    12 + (bytes[12] as usize + 1) * 4
}

/// The first byte of a single-stream file's first block header's own CRC32,
/// which is the header's last four bytes.
fn first_block_header_crc(bytes: &[u8]) -> usize {
    first_payload(bytes) - 4
}

/// `0x05` is reserved, and shares `0x04`'s eight-byte check size — so the
/// block's unpadded size, the index and every offset in the file stay exactly
/// as `xz` wrote them, and the only thing the fixture changes is the check id.
const RESERVED_CHECK_ID: u8 = 0x05;

/// Where a single-stream file's index begins, read out of its footer's backward
/// size.
fn index_start(bytes: &[u8]) -> usize {
    let n = bytes.len();
    let stored = u32::from_le_bytes(bytes[n - 8..n - 4].try_into().unwrap()) as usize;
    n - 12 - (stored + 1) * 4
}

/// The two unpadded sizes an index claims in `index-span-overflow.xz`.
///
/// `round4` of the format's largest variable-length integer is 2⁶³, and the
/// second record makes up the difference, so the padded sum is `u64::MAX - 3`:
/// the largest multiple of four there is. A stream's start is the index's own
/// offset less that sum and the 12-byte stream header below it, and the
/// addition of the two is what cannot be represented: twelve bytes is exactly
/// the room the header needs, and the records leave three.
pub const INDEX_SPAN_OVERFLOW_UNPADDED: [u64; 2] = [(1u64 << 63) - 1, (1u64 << 63) - 4];

/// A single-stream file with its index region replaced by two crafted records.
///
/// Everything below the index is what `xz` wrote — stream header, both block
/// headers, both payloads — and the index's own CRC32, the record count, the
/// uncompressed sizes, the index padding and the footer are all consistent with
/// what is written, so a reader reaches the record sizes rather than stopping
/// at a checksum. The two unpadded sizes are the only crafted bytes in the
/// file, and they are [`INDEX_SPAN_OVERFLOW_UNPADDED`].
///
/// The index is rebuilt rather than patched because the crafted sizes are nine
/// bytes each where the real ones are two: the region grows, which moves the
/// footer's backward size with it.
fn index_span_overflow(base: &[u8]) -> Vec<u8> {
    let mut out = base[..index_start(base)].to_vec();

    let mut index = vec![0x00u8];
    put_vli(&mut index, INDEX_SPAN_OVERFLOW_UNPADDED.len() as u64);
    for unpadded in INDEX_SPAN_OVERFLOW_UNPADDED {
        put_vli(&mut index, unpadded);
        put_vli(&mut index, SMALLEST_BLOCK as u64);
    }
    // Index padding: null bytes up to the multiple of four that the trailing
    // CRC32 then completes.
    while index.len() % 4 != 0 {
        index.push(0);
    }
    index.extend_from_slice(&crc32::crc32(&index).to_le_bytes());

    // Stream footer: crc32[4] backward_size[4] flags[2] "YZ", over a backward
    // size counting the index this function just wrote and the flags the
    // stream header below already carries.
    let n = base.len();
    let mut checked = ((index.len() / 4 - 1) as u32).to_le_bytes().to_vec();
    checked.extend_from_slice(&base[n - 4..n - 2]);

    out.extend_from_slice(&index);
    out.extend_from_slice(&crc32::crc32(&checked).to_le_bytes());
    out.extend_from_slice(&checked);
    out.extend_from_slice(b"YZ");
    out
}

/// One variable-length integer: seven bits a byte, little end first, and
/// minimally encoded, which the format requires of every field that uses it.
fn put_vli(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// Rewrite a single-stream file's check id in both the stream header and the
/// stream footer, repairing each one's CRC32.
///
/// The format requires a decoder to compare the two copies of the stream flags,
/// so patching one and not the other would make the fixture a flags-mismatch
/// test instead of the unsupported-check test it is meant to be.
fn patch_check_id(bytes: &[u8], id: u8) -> Vec<u8> {
    // xz: XZ7 — a check field's size follows from its id in groups of three, so
    // `0x05` keeps `0x04`'s eight bytes and every offset stays as `xz` wrote it.
    let mut out = bytes.to_vec();
    let n = out.len();
    // Stream header: magic[6] flags[2] crc32[4].
    out[7] = (out[7] & 0xF0) | id;
    let crc = crc32::crc32(&out[6..8]);
    out[8..12].copy_from_slice(&crc.to_le_bytes());
    // Stream footer: crc32[4] backward_size[4] flags[2] "YZ".
    out[n - 3] = (out[n - 3] & 0xF0) | id;
    let crc = crc32::crc32(&out[n - 8..n - 2]);
    out[n - 12..n - 8].copy_from_slice(&crc.to_le_bytes());
    out
}

// ---------------------------------------------------------------------------
// Running xz, and writing files
// ---------------------------------------------------------------------------

/// Compress `input` with `xz -c <args>`.
///
/// The input goes through a scratch file rather than through the child's stdin:
/// writing megabytes into a pipe while the same process drains the child's
/// stdout is a deadlock waiting for a large enough fixture, and `output()`
/// drains both of the child's streams for us.
pub(crate) fn xz(dir: &Path, args: &[&str], input: &[u8]) -> io::Result<Vec<u8>> {
    let scratch = dir.join(unique_name(".in"));
    fs::write(&scratch, input)?;
    let out = Command::new("xz").args(args).arg("-c").arg(&scratch).output();
    let _ = fs::remove_file(&scratch);
    let out = out?;
    if !out.status.success() {
        return Err(io::Error::other(format!(
            "xz {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(out.stdout)
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// A name no other writer of the directory holds: two containers sharing the
/// tree have a process id each namespace may also give, so the clock's
/// nanoseconds stand beside it (`scripts/check.py` runs two suites at once).
fn unique_name(prefix: &str) -> String {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{prefix}-{}-{nanos}-{n}", std::process::id())
}

/// Write through a uniquely named temporary and rename into place, so a reader
/// in another process sees either the previous file or the complete new one and
/// never a half-written prefix.
pub(crate) fn write_atomic(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let tmp = dir.join(unique_name(".tmp"));
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, dir.join(name))
}
