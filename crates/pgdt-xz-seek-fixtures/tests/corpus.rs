//! What the corpus has to be true of before anything is diffed against it.
//!
//! These are not tests of `pgdt-xz-seek`. They are the fixture corpus checking
//! itself: that every fixture [`pgdt_xz_seek_fixtures::FIXTURES`] names is on
//! disk, that the damaged ones are damaged and the intact ones are not, that
//! the recipes are deterministic, and that the fixtures whose value depends on
//! a byte-level choice still have that value.

use std::path::Path;
use std::process::{Command, Output};

fn corpus() -> std::path::PathBuf {
    pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds")
}

fn xz(args: &[&str], file: &Path) -> Output {
    Command::new("xz").args(args).arg(file).output().expect("xz runs")
}

#[test]
fn every_fixture_is_present_and_not_empty() {
    let dir = corpus();
    for f in pgdt_xz_seek_fixtures::FIXTURES {
        let p = dir.join(f.name);
        let len = std::fs::metadata(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())).len();
        assert!(len > 0, "{} is empty", f.name);
    }
}

/// `xz -t` sorts the corpus into the two halves the fixture table claims.
///
/// Status 2 is a warning rather than a failure, and the reserved-check fixture
/// is the one that earns it: `xz` accepts the stream and says it cannot verify
/// the integrity check (`docs/design/xz-invariants.md`, XZ2).
#[test]
fn intact_fixtures_pass_xz_t_and_damaged_ones_do_not() {
    let dir = corpus();
    for f in pgdt_xz_seek_fixtures::FIXTURES {
        let code = xz(&["-t"], &dir.join(f.name)).status.code();
        let accepted = matches!(code, Some(0) | Some(2));
        assert_eq!(
            accepted, f.intact,
            "{}: xz -t exited {code:?}, expected intact = {}",
            f.name, f.intact
        );
    }
}

/// The property the whole differential harness rests on: the same generator and
/// the same `xz` produce the same bytes. Built into a second directory rather
/// than by re-running over the corpus, so nothing else in this binary races it.
#[test]
fn the_recipes_are_deterministic() {
    let dir = corpus();
    let scratch = std::env::temp_dir().join(format!("xz-seek-determinism-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).expect("scratch dir");
    pgdt_xz_seek_fixtures::build_into(&scratch).expect("second build");
    for f in pgdt_xz_seek_fixtures::FIXTURES {
        let a = std::fs::read(dir.join(f.name)).expect("corpus copy");
        let b = std::fs::read(scratch.join(f.name)).expect("scratch copy");
        assert!(a == b, "{} differs between two builds ({} vs {} bytes)", f.name, a.len(), b.len());
    }
    std::fs::remove_dir_all(&scratch).expect("scratch dir removed");
}

/// How far `xz -dc` gets through a fixture it cannot decode.
fn partial_decode(dir: &Path, name: &str) -> Vec<u8> {
    let out = Command::new("xz").arg("-dc").arg(dir.join(name)).output().expect("xz runs");
    assert!(!out.status.success(), "{name} must not decode");
    let n = out.stdout.len();
    assert!(
        n > 0 && n < pgdt_xz_seek_fixtures::CORRUPT_BASE_UNCOMPRESSED,
        "{name}: expected a partial decode, got {n} bytes"
    );
    out.stdout
}

/// The corrupt-payload pair's two verdicts, from the one signature `xz` can
/// give: how much of the file it managed to write before stopping.
///
/// `xz` prints the same message for a failed check and for a payload that will
/// not decode (`docs/design/xz-invariants.md`, XZ9), so the *variant* is asserted
/// where the library is — `pgdt-xz-seek`'s `tests/taxonomy.rs`. What is asserted here is the
/// structural property behind each verdict, which is what a recipe change could
/// silently take away: the check fixture's damaged block runs to its declared
/// length, and the derail fixture's stops inside it.
///
/// The pair also checks each other. They share a base and differ only in the
/// flip point, so the derail fixture's *first* block is the base's undamaged
/// first block — which is exactly the block the check fixture damages.
#[test]
fn the_corrupt_payload_pair_stops_where_its_two_verdicts_require() {
    // xz: XZ13 — a flip in a stored chunk reaches only the output and the check,
    // and one in a coded chunk leaves the chunk unfinished.
    let dir = corpus();
    let block = pgdt_xz_seek_fixtures::CORRUPT_BASE_BLOCK;

    let check = partial_decode(&dir, "corrupt-payload-check.xz");
    assert_eq!(
        check.len(),
        block,
        "xz wrote {} bytes, so the damaged block did not run out to its declared \
         length, which a flip in a stored chunk must",
        check.len()
    );

    let derail = partial_decode(&dir, "corrupt-payload-derail.xz");
    assert!(
        derail.len() > block && !derail.len().is_multiple_of(block),
        "xz wrote {} bytes, so it did not stop inside the second block, which a \
         flip in a coded chunk must",
        derail.len()
    );

    assert_ne!(
        check[..],
        derail[..block],
        "the check fixture's damaged block decoded to the base's own bytes, so \
         nothing was corrupted"
    );
}

/// The reserved check id survives as one: `xz` lists it as unknown, decodes the
/// stream anyway, and warns. This is XZ2 exercised over a real file.
#[test]
fn reserved_check_decodes_with_a_warning() {
    // xz: XZ2 — `xz` decodes a stream whose check it does not support, exiting 2.
    let dir = corpus();
    let listed = xz(&["--list", "--robot"], &dir.join("reserved-check.xz"));
    assert!(listed.status.success());
    let text = String::from_utf8_lossy(&listed.stdout);
    assert!(
        text.contains("Unknown-5"),
        "expected an unknown check id in the listing, got:\n{text}"
    );

    let decoded = xz(&["-dc"], &dir.join("reserved-check.xz"));
    assert_eq!(decoded.status.code(), Some(2), "expected xz's warning status, not a failure");
    assert_eq!(decoded.stdout.len(), 64 * 1024);
    assert!(
        String::from_utf8_lossy(&decoded.stderr).contains("integrity check"),
        "expected the unsupported-check warning"
    );
}

/// The two mixed-dictionary fixtures vary their chain where they claim to, and
/// nothing else in the corpus varies one at all.
///
/// Both halves are the property, and the second is why the pair was worth
/// building: before them no fixture changed its filter chain anywhere, so a
/// header-reading path could have carried the first block's chain across a whole
/// file and no differential would have noticed. The `xz --list -vv --robot`
/// filter column is `xz`'s own rendering of the chain, which makes this a
/// statement about the files rather than about our parse of them.
#[test]
fn only_the_mixed_dictionary_fixtures_vary_their_chain() {
    let dir = corpus();
    // Each block's `(stream index, filter chain)`, in file order.
    let chains = |name: &str| -> Vec<(u32, String)> {
        let out = xz(&["--list", "-vv", "--robot"], &dir.join(name));
        assert!(out.status.success(), "{name}: xz --list");
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|l| l.starts_with("block\t"))
            .map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                (f[1].parse().expect("a stream number"), f[15].to_owned())
            })
            .collect()
    };

    let streams = chains("mixed-dict-streams.xz");
    assert_eq!(streams.len(), 4);
    assert!(
        streams[0].1 == streams[1].1 && streams[2].1 == streams[3].1,
        "each stream declares one chain: {streams:?}"
    );
    assert_ne!(streams[0].0, streams[2].0, "two streams");
    assert_ne!(
        streams[0].1, streams[2].1,
        "the two streams declare the same dictionary, so the fixture says nothing \
         about a first block's dictionary bounding a stream rather than a file"
    );

    let blocks = chains("mixed-dict-blocks.xz");
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].0, blocks[1].0, "one stream");
    assert_eq!(blocks[0].1, "--lzma2=dict=64KiB");
    assert_eq!(
        blocks[1].1, "--lzma2=dict=1MiB",
        "the second block does not declare the larger dictionary, so the fixture \
         is not the shape a per-stream bound understates"
    );

    for f in pgdt_xz_seek_fixtures::FIXTURES {
        if !f.intact || f.name.starts_with("mixed-dict-") {
            continue;
        }
        let mut distinct: Vec<String> = chains(f.name).into_iter().map(|(_, c)| c).collect();
        distinct.sort();
        distinct.dedup();
        assert!(distinct.len() <= 1, "{} varies its filter chain: {distinct:?}", f.name);
    }
}

/// `index-span-overflow.xz` is crafted in exactly one place, and the crafted
/// bytes are the arithmetic the fixture exists for.
///
/// Everything a reader meets on the way to the two unpadded sizes has to be
/// well-formed, or the file lands on a checksum instead and the overflow it was
/// built for ships untested. So the index's own CRC32 is recomputed here, and
/// the two sizes are checked to pad to the largest multiple of four there is:
/// twelve bytes short of the address space's end, which is the room a stream
/// header needs and four bytes more than there is.
#[test]
fn the_index_span_fixture_is_well_formed_up_to_the_sizes_it_crafts() {
    let bytes = std::fs::read(corpus().join("index-span-overflow.xz")).expect("the fixture reads");
    let n = bytes.len();

    // The footer's backward size locates the index, and its own CRC32 is over
    // the six bytes between them.
    let backward = u32::from_le_bytes(bytes[n - 8..n - 4].try_into().unwrap()) as usize;
    let index_size = (backward + 1) * 4;
    let index = &bytes[n - 12 - index_size..n - 12];
    assert_eq!(&bytes[n - 2..], b"YZ");
    assert_eq!(
        pgdt_xz_seek_fixtures::crc32::crc32(&bytes[n - 8..n - 2]),
        u32::from_le_bytes(bytes[n - 12..n - 8].try_into().unwrap()),
        "the footer's CRC32 fails, so the index is never located"
    );
    assert_eq!(
        pgdt_xz_seek_fixtures::crc32::crc32(&index[..index_size - 4]),
        u32::from_le_bytes(index[index_size - 4..].try_into().unwrap()),
        "the index's CRC32 fails, so its records are never parsed"
    );
    assert_eq!(index[0], 0x00, "the index indicator");

    let round4 = |v: u64| (v + 3) & !3;
    let padded: u64 =
        pgdt_xz_seek_fixtures::INDEX_SPAN_OVERFLOW_UNPADDED.iter().map(|u| round4(*u)).sum();
    assert_eq!(
        padded,
        u64::MAX - 3,
        "the records do not sum into the last twelve bytes of the address space"
    );
    assert_eq!(
        padded.checked_add(12),
        None,
        "a stream header below this index fits, so nothing overflows"
    );
}

/// `stream-padding.xz` is the fixture the exhaustive sweep will run over, so
/// its being the smallest non-empty one is a property and not a coincidence.
///
/// `empty-stream.xz` is smaller and is skipped below: a zero-byte plaintext
/// makes the property hold vacuously.
#[test]
fn stream_padding_is_the_smallest_non_empty_fixture() {
    let dir = corpus();
    let uncompressed = |name: &str| -> u64 {
        let out = xz(&["--list", "--robot"], &dir.join(name));
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .find(|l| l.starts_with("file\t"))
            .and_then(|l| l.split('\t').nth(4))
            .and_then(|f| f.parse().ok())
            .unwrap_or_else(|| panic!("no file line for {name}"))
    };
    let ours = uncompressed("stream-padding.xz");
    assert_eq!(ours, 1024);
    for f in pgdt_xz_seek_fixtures::FIXTURES {
        if !f.intact || f.name == "stream-padding.xz" || f.name == "empty-stream.xz" {
            continue;
        }
        assert!(
            uncompressed(f.name) > ours,
            "{} is no larger than the fixture the exhaustive sweep is sized around",
            f.name
        );
    }
}
