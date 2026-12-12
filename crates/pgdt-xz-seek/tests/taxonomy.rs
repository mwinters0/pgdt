//! Every variant of the error taxonomy, and what reaches it.
//!
//! The half of the differential harness that is not about bytes. The sweep
//! settles what a `read_at` returns when it returns; this settles what it says
//! when it cannot, over the corpus's damaged fixtures and over the four
//! constructions that damage what no fixture does: a source that fails every
//! read, a fixture opened under a memory limit too tight for it, a fixture
//! re-opened with a table that outsizes it, and one whose header names an
//! unassigned filter.
//!
//! **The expected variant comes from the recipe that built the file, never from
//! `xz`'s own message.** `xz` prints "Compressed data is corrupt" for a failed
//! integrity check and for a payload that will not decode alike
//! (`docs/design/xz-invariants.md`, XZ9), so the reference implementation
//! cannot referee this partition — it is this crate's
//! (`docs/design/decisions.md`, "D270").
//! What `xz` still settles here is the *bytes*: for a file damaged inside one
//! block, everything ahead of the damage must still read back as `xz -dc`
//! writes it.
//!
//! `tests/walk.rs` asserts the same walk-time verdicts against
//! `pgdt_xz_seek::walk`; the point of repeating them through
//! `Builder::open` is that the constructor a caller actually uses is what
//! carries them.
//!
//! # Every verdict is established under every compiled backend
//!
//! The whole file takes the backend axis, and it is not optional. What is
//! asserted here is what the crate *says* rather than what it returns, and a
//! backend is one of the two things that decide it: `SeamError` is the seam's
//! own verdict and `decode.rs` maps it, so `BlockDataError`, `BlockCheckFailed`
//! and `UnsupportedFilter` are all a joint claim about an arm and the mapping
//! over it. Without the axis every verdict would stay established under the
//! build's *default* backend — a bare `Builder` takes it — while the other arm's
//! bytes were being checked 532,228 ways by the sweep.
//!
//! The container verdicts above the seam take it too, at no measurable cost:
//! they are the assertion that a fault found before any payload is decoded is
//! *not* backend-dependent, which is worth stating once a second arm exists.
//!
//! # The coverage claim is per configuration, not a flat thirteen
//!
//! `Error::BackendUnavailable` has no producer in a build that compiled both
//! backends, because nothing is then unavailable — and `cargo test` is exactly
//! that build, through the self dev-dependency. So this file asserts **the
//! variants this configuration can reach**: the ten file faults and the two
//! caller's-call ones always, and `BackendUnavailable` only where `uncompiled()`
//! is non-empty, which is the unsafe-free build's test run,
//! `cargo nextest run -p pgdt-xz-seek --no-default-features --features xz4rust`
//! (`docs/design/decisions.md`, "D266"). Weakening the assertion to "most
//! variants" instead would give up the panic on an unnamed variant, which is
//! what has kept the taxonomy honest; the two test runs together are the
//! coverage, and neither one alone is.

use std::fs::File;
use std::path::Path;
use std::process::Command;

use pgdt_xz_seek::{Backend, Builder, CompressedSource, Error, Reader, SeekTable, Verify};

mod common;
use common::{compiled_backends, fixture};

/// The variant's name, for a coverage assertion that does not care about the
/// payload. `Error` is `#[non_exhaustive]` and carries no discriminant, so this
/// is the only way to say "every variant this build can reach has a producer"
/// mechanically.
fn variant(e: &Error) -> &'static str {
    match e {
        Error::NotXz { .. } => "NotXz",
        Error::Truncated { .. } => "Truncated",
        Error::IndexInconsistent { .. } => "IndexInconsistent",
        Error::BlockCheckFailed { .. } => "BlockCheckFailed",
        Error::UnsupportedFilter { .. } => "UnsupportedFilter",
        Error::MemoryLimitExceeded { .. } => "MemoryLimitExceeded",
        Error::Io { .. } => "Io",
        Error::InvalidTable { .. } => "InvalidTable",
        Error::UnsupportedCheck { .. } => "UnsupportedCheck",
        Error::BlockDataError { .. } => "BlockDataError",
        Error::BackendUnavailable { .. } => "BackendUnavailable",
        Error::BufferTooSmall { .. } => "BufferTooSmall",
        Error::OffsetPastBlockEnd { .. } => "OffsetPastBlockEnd",
        other => panic!("a variant this test does not name: {other}"),
    }
}

/// Every backend, whatever this build compiled — which is the whole of
/// `Backend`, because both variants exist in every configuration.
const EVERY_BACKEND: &[Backend] = &[Backend::Liblzma, Backend::Xz4rust];

/// The backends this build did **not** compile, which is where
/// `Error::BackendUnavailable` has a producer.
///
/// Empty under `cargo test --workspace`, where the self dev-dependency compiles
/// both; one entry under `--no-default-features --features xz4rust`. It is read
/// off `Backend::is_available` rather than off a second copy of the `cfg`s, so
/// it cannot disagree with the build — which is the same source
/// `pgdt_xz_seek_harness::compiled_backends` reads, so the two sets cannot overlap or leave a
/// gap.
fn uncompiled() -> Vec<Backend> {
    EVERY_BACKEND.iter().copied().filter(|b| !b.is_available()).collect()
}

/// How far `xz -dc` gets through a file it cannot finish, ignoring its status.
///
/// For a file damaged inside one block that prefix is the reference for
/// everything ahead of the damage — the only oracle available, since
/// `oracle::plaintext_for` refuses a file `xz` exits non-zero on.
fn xz_prefix(path: &Path) -> Vec<u8> {
    Command::new("xz").args(["-dc", "--"]).arg(path).output().expect("xz runs").stdout
}

fn table(path: &Path) -> SeekTable {
    pgdt_xz_seek::walk(&File::open(path).expect("the fixture opens")).expect("the walk")
}

fn open(path: &Path, verify: Verify, backend: Backend) -> Reader<File> {
    Builder::new()
        .verify(verify)
        .backend(backend)
        .open(File::open(path).expect("the fixture opens"))
        .expect("the walk")
}

/// The damaged fixtures whose fault is in the container, through the
/// constructor a caller uses.
#[test]
fn a_damaged_container_names_its_fault_from_reader_new() {
    let cases: &[(&str, &str)] = &[
        ("not-xz.bin", "NotXz"),
        ("truncated-block.xz", "Truncated"),
        ("truncated-index.xz", "Truncated"),
        ("truncated-footer.xz", "Truncated"),
        ("corrupt-index.xz", "IndexInconsistent"),
        ("corrupt-footer.xz", "IndexInconsistent"),
        ("index-span-overflow.xz", "IndexInconsistent"),
    ];
    for backend in compiled_backends() {
        for (name, want) in cases {
            let path = fixture(name);
            let e = Builder::new()
                .backend(backend)
                .open(File::open(&path).expect("the fixture opens"))
                .err()
                .unwrap_or_else(|| panic!("{backend} {name} opened clean"));
            assert_eq!(variant(&e), *want, "{backend} {name}: {e}");
            let at = e.compressed_offset().unwrap_or_else(|| {
                panic!("{backend} {name}: a container fault with no offset: {e}")
            });
            assert!(
                at <= std::fs::metadata(&path).unwrap().len(),
                "{backend} {name}: the fault is outside the file it was found in: {e}"
            );
        }
    }
}

/// A bit flipped inside a **stored** LZMA2 chunk is a check failure, and the
/// verification state is what decides which reads see it.
///
/// The block still decodes to its declared length — a stored chunk is copied,
/// so nothing in the framing notices — which leaves the integrity check as the
/// only thing that can catch it. That makes this the corpus's producer of
/// `BlockCheckFailed`, which is what it is for.
#[test]
fn a_flipped_bit_in_a_stored_chunk_is_a_check_failure() {
    // xz: XZ9 — `xz` cannot tell a failed check from bad data, so the recipe names the variant
    let path = fixture("corrupt-payload-check.xz");
    let t = table(&path);
    let damaged = t.blocks[0];
    assert_eq!(t.block_count(), 2, "the pair's base is two blocks");
    let prefix = xz_prefix(&path);
    assert_eq!(prefix.len() as u64, damaged.uncompressed_size);

    for backend in compiled_backends() {
        // Reading the damaged block to its end compares the check, under both
        // states that compute one.
        for verify in [Verify::Full, Verify::Streaming] {
            let mut r = open(&path, verify, backend);
            let mut buf = vec![0u8; damaged.uncompressed_size as usize];
            let e = r.read_at(0, &mut buf).unwrap_err();
            assert_eq!(variant(&e), "BlockCheckFailed", "{backend} {verify:?}: {e}");
            assert_eq!(e.compressed_offset(), Some(damaged.compressed_offset));
            assert_eq!(e.uncompressed_range(), Some(damaged.uncompressed_range()));
        }

        // Under `Full` the seek-away escape reaches it from a read that never
        // touched the damaged bytes; under `Streaming` the abandoned block's
        // check is dropped and the same two reads succeed.
        let mut buf = vec![0u8; 64];
        let mut full = open(&path, Verify::Full, backend);
        assert_eq!(full.read_at(0, &mut buf).unwrap(), 64, "{backend}");
        let e = full.read_at(t.blocks[1].uncompressed_offset, &mut buf).unwrap_err();
        assert_eq!(variant(&e), "BlockCheckFailed", "{backend}: {e}");

        let mut streaming = open(&path, Verify::Streaming, backend);
        assert_eq!(streaming.read_at(0, &mut buf).unwrap(), 64, "{backend}");
        assert_eq!(
            streaming.read_at(t.blocks[1].uncompressed_offset, &mut buf).unwrap(),
            64,
            "{backend}"
        );

        // `Off` computes nothing, so the whole file reads — and the bytes it
        // hands back are the ones `xz -dc` hands back, wrong block and all. That
        // is the test that `Off` is really off rather than quietly refusing.
        let mut off = open(&path, Verify::Off, backend);
        let mut whole = vec![0u8; t.uncompressed_size() as usize];
        assert_eq!(off.read_at(0, &mut whole).unwrap(), whole.len(), "{backend}");
        assert!(
            whole[..prefix.len()] == prefix[..],
            "{backend}: the damaged block did not decode to the bytes xz decodes it to"
        );
    }
}

/// A bit flipped inside a **range-coded** chunk is a data error, whatever the
/// verification state — and the block ahead of it still reads.
///
/// LZMA2 requires the range decoder's code word to be zero at the end of a
/// chunk, so a flip in coded data leaves the payload unable to become a
/// complete block. `Verify::Off` cannot defeat that: you cannot return bytes
/// that would not decode.
#[test]
fn a_flipped_bit_in_a_coded_chunk_is_a_data_error_under_every_state() {
    // xz: XZ9 — `xz` cannot tell bad data from a failed check, so the recipe names the variant
    let path = fixture("corrupt-payload-derail.xz");
    let t = table(&path);
    assert_eq!(t.block_count(), 2);
    let good = t.blocks[0];
    let damaged = t.blocks[1];

    let prefix = xz_prefix(&path);
    assert!(
        prefix.len() as u64 > good.uncompressed_size,
        "xz stopped before the damaged block, so the undamaged one is untested"
    );

    for backend in compiled_backends() {
        for verify in [Verify::Full, Verify::Streaming, Verify::Off] {
            // Everything ahead of the damage reads, and reads what xz produced.
            let mut r = open(&path, verify, backend);
            let mut ahead = vec![0u8; good.uncompressed_size as usize];
            assert_eq!(r.read_at(0, &mut ahead).unwrap(), ahead.len(), "{backend} {verify:?}");
            assert!(
                ahead == prefix[..ahead.len()],
                "{backend} {verify:?}: the undamaged block did not match xz -dc"
            );

            // The damaged one does not, and says so the same way every time.
            let mut r = open(&path, verify, backend);
            let mut buf = vec![0u8; damaged.uncompressed_size as usize];
            let e = r.read_at(damaged.uncompressed_offset, &mut buf).unwrap_err();
            assert_eq!(variant(&e), "BlockDataError", "{backend} {verify:?}: {e}");
            assert_eq!(e.uncompressed_range(), Some(damaged.uncompressed_range()));
            // The offset is the byte the decoder stopped on, or under `xz4rust`
            // the failing call's first, inside the block.
            let at = e.compressed_offset().expect("a block fault names its byte");
            assert!(
                at > damaged.compressed_offset
                    && at <= damaged.compressed_offset + damaged.total_size(),
                "{backend} {verify:?}: {at} is not inside the damaged block"
            );
        }
    }
}

/// A block header naming a filter this backend cannot build says which filter.
///
/// No fixture carries one — `xz` will not write a chain it cannot read — so the
/// file is made here, from an intact fixture with one byte rewritten and the
/// header's own CRC32 repaired. Repairing it is the point: the variant means
/// "the header was well-formed and asked for something we do not have", and
/// without the repair this would be testing the CRC32 instead.
#[test]
fn a_filter_this_backend_cannot_build_is_named_rather_than_called_corrupt() {
    // An unassigned filter id, single-byte as a variable-length integer.
    const UNASSIGNED: u8 = 0x0c;

    let mut bytes = std::fs::read(fixture("one-block.xz")).expect("the fixture reads");
    let header = 12usize;
    let size = (bytes[header] as usize + 1) * 4;
    assert_eq!(bytes[header + 1], 0x00, "one filter, no declared sizes");
    assert_eq!(bytes[header + 2], 0x21, "the chain is bare LZMA2");
    bytes[header + 2] = UNASSIGNED;
    let crc = pgdt_xz_seek_fixtures::crc32::crc32(&bytes[header..header + size - 4]);
    bytes[header + size - 4..header + size].copy_from_slice(&crc.to_le_bytes());

    // Both arms answer the same buildability question, and each answers it
    // itself — the allowlist is the seam's, not the header parse's.
    for backend in compiled_backends() {
        let mut r = Builder::new()
            .backend(backend)
            .open(bytes.as_slice())
            .expect("the walk checks no memory limit");
        let e = r.read_at(0, &mut [0u8; 64]).unwrap_err();
        assert_eq!(variant(&e), "UnsupportedFilter", "{backend}: {e}");
        assert!(
            matches!(e, Error::UnsupportedFilter { filter_id, compressed_offset }
                if filter_id == UNASSIGNED as u64 && compressed_offset == header as u64),
            "{backend}: {e}"
        );
    }
}

/// Naming a backend this build does not carry is refused by name, from both
/// constructors, **before any byte is read**.
///
/// It is a no-op under `cargo test --workspace`, which compiles both backends
/// and so has nothing unavailable to ask for; it is the whole of
/// `BackendUnavailable`'s coverage under `--no-default-features --features
/// xz4rust`. That asymmetry is the reason the two test runs together are the
/// coverage rather than either one — see this file's module doc.
#[test]
fn a_backend_this_build_does_not_carry_is_refused_by_name() {
    let path = fixture("one-block.xz");
    let t = table(&path);
    for backend in uncompiled() {
        // `Failing` fails every read, so reaching its `Io` would prove the
        // refusal came *after* the walk started. It does not.
        let e = Builder::new()
            .backend(backend)
            .open(Failing)
            .err()
            .expect("an absent backend is refused");
        assert_eq!(variant(&e), "BackendUnavailable", "{backend:?}: {e}");
        assert!(matches!(e, Error::BackendUnavailable { backend: b } if b == backend), "{e}");
        assert_eq!(e.compressed_offset(), None, "{e}");
        assert!(e.to_string().contains(backend.feature()), "{e}");

        // The table-taking constructor refuses it too, and equally early: the
        // table below is valid for this source, so nothing else could fail.
        let e = Builder::new()
            .backend(backend)
            .open_with_table(File::open(&path).unwrap(), t.clone())
            .err()
            .expect("an absent backend is refused");
        assert_eq!(variant(&e), "BackendUnavailable", "{backend:?}: {e}");
    }
}

/// Every backend this build *does* carry opens and reads, when it is named.
///
/// The selector's positive half. The sweep carries the backend axis over every
/// pair; this is the one assertion that says naming a backend routes a
/// `read_at` to it at all, rather than to the build's default.
#[test]
fn every_compiled_backend_reads_the_fixture_when_it_is_named() {
    let path = fixture("many-blocks.xz");
    let plaintext = pgdt_xz_seek_harness::oracle::plaintext_for(&path).expect("the oracle");
    let compiled = compiled_backends();
    assert!(!compiled.is_empty(), "a build with no backend cannot compile");

    for backend in compiled {
        let mut r = Builder::new()
            .backend(backend)
            .open(File::open(&path).expect("the fixture opens"))
            .unwrap_or_else(|e| panic!("{backend:?}: {e}"));
        let mut whole = vec![0u8; plaintext.len()];
        let n = r.read_at(0, &mut whole).unwrap_or_else(|e| panic!("{backend:?}: {e}"));
        assert_eq!(n, plaintext.len(), "{backend:?}");
        assert!(whole == plaintext, "{backend:?}: bytes differ from xz -dc");
    }
}

/// A source that fails every read, so `Io` has a producer and corruption is not
/// what a caller's own failure is called.
struct Failing;

impl CompressedSource for Failing {
    fn read_at(&self, _offset: u64, _buf: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("the object store said no"))
    }

    fn size(&self) -> std::io::Result<u64> {
        Ok(1 << 20)
    }
}

#[test]
fn a_source_failure_is_never_reported_as_corruption() {
    for backend in compiled_backends() {
        let e = Builder::new().backend(backend).open(Failing).err().expect("the source fails");
        assert_eq!(variant(&e), "Io", "{backend}: {e}");
        assert!(
            std::error::Error::source(&e).is_some(),
            "{backend}: the caller's own error is carried, not flattened"
        );
    }
}

/// Every variant this configuration can reach, and its producer, in one place.
///
/// The enum is `#[non_exhaustive]`, so nothing in the type system says the
/// taxonomy is fully exercised. This is what says it: each variant is reached
/// here, by the cheapest thing that reaches it, and the set is asserted whole.
/// A new variant fails `variant`'s match arm and lands here.
///
/// **The set is per configuration, and `BackendUnavailable` is why.** With both
/// backends compiled nothing is unavailable and no call can reach it, so it is
/// expected exactly when `uncompiled()` is non-empty. The alternative — a flat
/// thirteen — would simply be false in one of the two builds.
///
/// **The set is asserted once per compiled backend**, and whole each time.
/// Twelve of the thirteen producers run through a `Reader` built with that
/// backend, so a set gathered under one backend says nothing about the other's
/// — and the failure the axis is here to catch is precisely a variant that has
/// a producer under one arm and none under the other, which a union over both
/// arms would hide.
#[test]
fn every_variant_of_the_taxonomy_this_build_can_reach_has_a_producer() {
    for backend in compiled_backends() {
        let mut seen: Vec<&'static str> = Vec::new();
        let mut note = |e: Error| seen.push(variant(&e));

        // The container, from the corpus.
        for name in [
            "not-xz.bin",
            "truncated-block.xz",
            "corrupt-index.xz",
            "corrupt-payload-check.xz",
            "corrupt-payload-derail.xz",
        ] {
            let path = fixture(name);
            match Builder::new()
                .backend(backend)
                .open(File::open(&path).expect("the fixture opens"))
            {
                Err(e) => note(e),
                Ok(mut r) => {
                    // The whole file, so the read reaches whichever block is
                    // damaged.
                    let mut buf = vec![0u8; r.index().uncompressed_size() as usize];
                    note(
                        r.read_at(0, &mut buf).expect_err("a damaged payload must not read clean"),
                    );
                }
            }
        }

        // Three of the four verdicts the corpus deliberately carries no file
        // for, the last being the filter id below: only the first is a source of its own, the other two damaging how a real
        // fixture is opened.
        note(Builder::new().backend(backend).open(Failing).err().expect("the source fails"));

        let path = fixture("large-dict.xz");
        let mut tight = Builder::new()
            .memlimit(1 << 20)
            .backend(backend)
            .open(File::open(&path).unwrap())
            .expect("the walk checks no memory limit");
        note(tight.read_at(0, &mut [0u8; 64]).unwrap_err());

        let path = fixture("many-blocks.xz");
        let mut stale = table(&path);
        stale.compressed_file_size += 4;
        note(
            Builder::new()
                .backend(backend)
                .open_with_table(File::open(&path).unwrap(), stale)
                .err()
                .expect("a table that outsizes its source is refused"),
        );

        let path = fixture("reserved-check.xz");
        note(open(&path, Verify::Full, backend).read_at(0, &mut [0u8; 64]).unwrap_err());

        // The variant that is about the caller's own call: a whole-block decode
        // is offered a buffer shorter than the block. It reads nothing, so the
        // fixture can be any file with a block in it.
        let path = fixture("one-block.xz");
        let pieces = open(&path, Verify::Full, backend);
        let task = pieces.block_task(0).expect("the file has a first block");
        note(
            task.decode_into(&File::open(&path).expect("the fixture opens"), &mut [0u8; 8])
                .expect_err("a buffer shorter than the block is refused"),
        );

        // The second variant about the caller's own call: a handle asked for an
        // uncompressed offset its block does not reach. Unlike the one above it
        // arrives mid-block, after the header has been read, and places itself
        // in the uncompressed space instead of the compressed one.
        let source = File::open(&path).expect("the fixture opens");
        let mut handle = task.begin(&source).expect("the block starts");
        note(
            handle
                .advance_to(&source, task.uncompressed_range().end + 1, &mut [0u8; 64])
                .expect_err("an offset past the block is refused"),
        );

        // And the unassigned filter id, from the file the test above builds.
        let mut bytes = std::fs::read(fixture("one-block.xz")).expect("the fixture reads");
        let size = (bytes[12] as usize + 1) * 4;
        bytes[14] = 0x0c;
        let crc = pgdt_xz_seek_fixtures::crc32::crc32(&bytes[12..12 + size - 4]);
        bytes[12 + size - 4..12 + size].copy_from_slice(&crc.to_le_bytes());
        note(
            Builder::new()
                .backend(backend)
                .open(bytes.as_slice())
                .unwrap()
                .read_at(0, &mut [0u8; 64])
                .unwrap_err(),
        );

        // The last one, where and only where this build left a backend out. It
        // is raised before the builder's own backend is consulted, so it is
        // reached once per compiled backend and named after the absent one.
        for absent in uncompiled() {
            note(
                Builder::new()
                    .backend(absent)
                    .open(Failing)
                    .err()
                    .expect("an absent backend is refused"),
            );
        }

        seen.sort_unstable();
        seen.dedup();
        let mut want = vec![
            "BlockCheckFailed",
            "BlockDataError",
            "BufferTooSmall",
            "IndexInconsistent",
            "InvalidTable",
            "Io",
            "MemoryLimitExceeded",
            "NotXz",
            "OffsetPastBlockEnd",
            "Truncated",
            "UnsupportedCheck",
            "UnsupportedFilter",
        ];
        if !uncompiled().is_empty() {
            want.push("BackendUnavailable");
        }
        want.sort_unstable();
        assert_eq!(
            seen, want,
            "{backend}: every variant this configuration can reach is met, and no other"
        );
    }
}
