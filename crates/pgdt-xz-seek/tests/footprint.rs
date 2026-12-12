//! `Reader::decode_footprint()`, held against a live decode and against the one
//! file it is known to be wrong about.
//!
//! The query publishes three terms — the dictionary a stream's first block
//! header declares, the compressed input chunk, and the backend's own decoder
//! state. The first two are the table's and are already differentially checked:
//! every listable fixture's `first_block_dict_size` is compared field for field
//! against `xz --list -vv --robot` in `tests/oracle.rs`, and every block size
//! with it. The third is XZ24, taken by counting allocations rather than by
//! decoding, and it is the term no other test exercises against a decode that
//! really runs.
//!
//! So this file asks two things the arithmetic cannot answer for itself.
//!
//! **Is the published number what a live decode actually costs?** The unit tests
//! in `src/plan.rs` pin the arithmetic over hand-built tables, including the
//! two real shapes no fixture can carry; what they cannot say is whether the
//! constant on the end still describes the library that is linked. The
//! assertion is two-sided on purpose — `measured <= published` fails when the
//! backend starts allocating more, and `published <= 2 * measured` fails when
//! the constant drifts into fiction — because a bound that is only checked from
//! below decays into a number nobody can act on.
//!
//! **What does the file it understates look like?** `mixed-dict-blocks.xz` is
//! the shape `KD214` is about, and the backstop under it is asserted at one
//! limit between its two dictionaries, rather than described.

mod common;

use std::fs::File;
use std::sync::Arc;

use pgdt_xz_seek::{Backend, Builder, Error, Reader, Verify};

use common::{compiled_backends, fixture, intact, reader_on};

/// How many live decodes one measured group holds.
///
/// The figure is a difference between two consecutive groups, so the group has
/// to be large enough that what the kernel cannot resolve is small beside it: a
/// page is 4 KiB, and this machine runs `transparent_hugepage=always`, so one
/// sample can be off by a 2 MiB granule. At 64 decodes a group is ~8 MB, which
/// is what makes 124 KB a decode readable at all.
const GROUP: usize = 64;

/// How many consecutive group deltas are taken, of which the **smallest** is the
/// answer.
///
/// RSS over-reports what a decoder touched — a partly-used page, a huge-page
/// granule, an allocation something else made between the samples — and
/// under-reports it only where the allocator reuses a page already resident
/// (the two-sided bound's doc, below). So the smallest of several identical
/// deltas excludes one contaminated sample rather than averaging it in.
const DELTAS: usize = 3;

/// Everything in this file runs one at a time.
///
/// `libtest` (`cargo test`) runs a binary's tests on parallel threads, and RSS
/// is a **process-wide** figure: a sibling test allocating or freeing between
/// the two samples lands in the difference and is indistinguishable from a
/// decoder that grew. Cargo already runs one test binary at a time, so
/// serialising this file is the whole of what the measurement needs, and every
/// test here takes the lock — one only the measurement held would serialise
/// nothing. The lock is libtest's: nextest runs each test in its own process.
static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The guard, with a poisoned lock treated as held rather than as a failure:
/// a sibling test that panicked has already failed, and reporting it a second
/// time here names the wrong test.
fn alone() -> std::sync::MutexGuard<'static, ()> {
    ALONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Resident set size, in bytes, from `/proc/self/status`.
///
/// `VmRSS` rather than `/proc/self/statm`, whose figure is in pages and would
/// need a page size this crate has no portable way to ask for.
#[cfg(target_os = "linux")]
fn rss_bytes() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").expect("/proc is mounted");
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb = rest
                .trim()
                .trim_end_matches("kB")
                .trim()
                .parse::<u64>()
                .expect("VmRSS is a number of kB");
            return kb * 1024;
        }
    }
    panic!("VmRSS is in /proc/self/status");
}

/// The published footprint bounds what one live decode actually holds, and is
/// not more than twice it.
///
/// **It is asked of `bulk-blocks.xz`, a fixture whose blocks fill their
/// dictionary**, and the reason is the dictionary: RSS counts pages that were
/// *touched*, and a decoder touches only as much of its dictionary as it
/// produces output. Most fixtures declare a dictionary larger than their blocks
/// — `-3` declares 4 MiB whatever the input is — so a decode there leaves most
/// of the buffer untouched
/// and the published figure would be many times the resident one, for a reason
/// that says nothing about the bound. `bulk-blocks.xz` declares 64 KiB over
/// 64 KiB blocks, so one whole block is one whole dictionary.
///
/// **The figure is a difference between consecutive groups**, the smallest of
/// [`DELTAS`] of them. Differencing cancels everything paid once — the readers
/// and their tables, the output buffer, the stack the `xz4rust` constructor
/// wants (XZ14), whatever a backend allocates on its first call — without
/// having to enumerate it. The decodes are **held**, not run and dropped: a
/// footprint is what is retained at one moment, and a freed allocation may or
/// may not leave the process's resident set.
///
/// **Each backend's decodes outlive the loop**, so the next one's are measured
/// on pages nothing freed: decoders freed by the first leave their pages
/// resident, and a group built on those adds next to nothing to the figure.
/// How many it reuses turns on the heap's layout, so on any allocation the
/// walk makes.
///
/// **The readers share one `Arc<File>`**, so the groups cost one file
/// descriptor rather than 256.
///
/// **Which of the two assertions is doing the work.** The bound is tight by
/// construction: for `xz4rust` the dictionary term is exactly what the header
/// declares and the state term is exactly `size_of`, so the published figure is
/// the allocation to within the chunk term's own margin — published as the
/// file's largest block, where the block decoded here is 1,584 bytes smaller.
/// `liblzma` carries ~1 KB besides, because its constant bounds the worst chain
/// the format allows and this is the cheapest one. The measured figure then sits
/// under *that* again, because the smallest of several deltas is the one taken
/// and a group whose pages the allocator could reuse touches fewer of them. So
/// `measured <= published` is the tripwire, with a few per cent under it, and
/// `published <= 2 * measured` is what keeps the constant from drifting into
/// fiction unnoticed.
#[cfg(target_os = "linux")]
#[test]
fn the_published_footprint_bounds_a_live_decode_and_is_not_fiction() {
    // xz: XZ24 — a decoder's non-dictionary allocation is a per-backend constant
    let _alone = alone();
    let path = fixture("bulk-blocks.xz");
    let file = Arc::new(File::open(&path).expect("the fixture opens"));
    let mut held = Vec::new();

    for backend in compiled_backends() {
        let open =
            || Builder::new().backend(backend).open(Arc::clone(&file)).expect("the fixture walks");
        let published = open().decode_footprint();

        // The first block, whole: 64 KiB out of a 64 KiB dictionary, so the
        // buffer the decoder writes into is entirely resident when it ends.
        let block_len = {
            let r = open();
            let n = r.index().blocks[0].uncompressed_size;
            assert_eq!(
                n,
                64 << 10,
                "{backend}: the fixture's block size is what makes this measurable"
            );
            n as usize
        };
        let mut out = vec![0xa5u8; block_len];

        // Every reader — and therefore every seek table — exists before the
        // first sample, so what two samples differ by is decoders alone.
        let mut readers: Vec<Reader<Arc<File>>> =
            (0..(DELTAS + 1) * GROUP).map(|_| open()).collect();

        // One decode outside every group, so that whatever a backend pays on its
        // first call is paid before anything is measured.
        let mut warm = open();
        warm.read_at(0, &mut out).expect("the warm block decodes");

        let mut samples = Vec::with_capacity(DELTAS + 1);
        for group in 0..=DELTAS {
            for r in &mut readers[group * GROUP..(group + 1) * GROUP] {
                let n = r.read_at(0, &mut out).expect("the block decodes");
                assert_eq!(n, out.len(), "{backend}: the whole block");
            }
            samples.push(rss_bytes());
        }

        // Everything measured is still alive here, which is the whole point.
        assert_eq!(readers.len(), (DELTAS + 1) * GROUP);
        held.push((readers, warm));

        let measured = samples
            .windows(2)
            .map(|w| w[1].saturating_sub(w[0]) / GROUP as u64)
            .min()
            .expect("a delta per group after the first");
        eprintln!("{backend}: published {published} B, measured {measured} B/decode");

        assert!(
            measured <= published,
            "{backend}: one live decode holds {measured} B, past the {published} B published — \
             the bound understates what the backend allocates"
        );
        assert!(
            published <= 2 * measured,
            "{backend}: {published} B published against {measured} B measured — the bound has \
             drifted into fiction"
        );
    }
}

/// The published bound understates `mixed-dict-blocks.xz`, and the backstop
/// under it is a clean error rather than an overrun.
///
/// This is `KD214` made concrete — the register's own marker is in
/// `src/layout.rs`, on `Layout::decode_footprint`, because that is the code a
/// session touching the mechanism reads. The file is one stream whose first block
/// declares 64 KiB and whose second declares 1 MiB — the shape `xz` writes for
/// `--block-list` with more than one `--filtersN=` chain (XZ23) — so a bound
/// taken from the first block's header is sixteen times short of what the second
/// block allocates.
///
/// **What makes it a deficiency rather than a hazard** is the last assertion: at
/// a `memlimit` between the two dictionaries the first block decodes and the
/// second is refused *before any backend object is built*, naming what it
/// needed and what it was allowed. So no block declaring a dictionary past the
/// limit the caller set is decoded, whatever the footprint said.
#[test]
fn the_bound_understates_a_stream_that_raises_its_dictionary_mid_stream() {
    // xz: XZ23 — a stream's later block may declare a larger dictionary than its first
    let _alone = alone();
    let path = fixture("mixed-dict-blocks.xz");

    for backend in compiled_backends() {
        let reader = reader_on(&path, backend);
        let table = reader.index();
        assert_eq!(table.streams.len(), 1);
        assert_eq!(table.blocks.len(), 2);
        assert_eq!(table.streams[0].first_block_dict_size, Some(64 << 10));

        // The dictionary term is the first block's, and the second block's
        // header declares sixteen times more.
        let published = reader.decode_footprint();
        assert!(
            published < (1 << 20),
            "{backend}: the published footprint {published} B is not short of the 1 MiB the \
             second block declares, so this fixture no longer demonstrates KD214"
        );

        // The backstop: a limit between the two dictionaries.
        let limit = 256 << 10;
        let reader = Builder::new()
            .backend(backend)
            .memlimit(limit)
            .verify(Verify::Full)
            .open(File::open(&path).expect("the fixture opens"))
            .expect("the walk reads no block header for the limit");

        let mut out = vec![0u8; table.blocks[1].uncompressed_size as usize];
        let first = reader.block_task(0).expect("a first block");
        let file = File::open(&path).expect("the fixture opens");
        first.decode_into(&file, &mut out).expect("the 64 KiB block is inside the limit");

        let second = reader.block_task(1).expect("a second block");
        match second.decode_into(&file, &mut out) {
            Err(Error::MemoryLimitExceeded { compressed_offset, required, limit: reported }) => {
                assert_eq!(compressed_offset, table.blocks[1].compressed_offset);
                assert_eq!(required, 1 << 20);
                assert_eq!(reported, limit);
            }
            other => panic!("{backend}: expected MemoryLimitExceeded, got {other:?}"),
        }
    }
}

/// A stream whose first block header did not parse is charged the memory limit,
/// through the public method.
///
/// `corrupt-block-header.xz` is the only file in the corpus whose
/// `first_block_dict_size` is `None`, and its second block really does declare
/// 1 MiB and really does decode — so charging that stream zero would understate
/// an allocation the reader makes.
#[test]
fn an_unknown_dictionary_is_charged_the_memory_limit() {
    let _alone = alone();
    let path = fixture("corrupt-block-header.xz");

    for backend in compiled_backends() {
        let reader = reader_on(&path, backend);
        assert_eq!(reader.index().streams[0].first_block_dict_size, None);
        let default_limit = reader.decode_footprint();
        assert!(
            default_limit > (64 << 20),
            "{backend}: an unknown dictionary is charged the whole default limit, not zero"
        );

        // It is the *limit* that is charged, so lowering it lowers the charge.
        let lowered = Builder::new()
            .backend(backend)
            .memlimit(4 << 20)
            .open(File::open(&path).expect("the fixture opens"))
            .expect("the walk succeeds over an intact index");
        assert!(lowered.decode_footprint() < default_limit);
        assert!(lowered.decode_footprint() > (4 << 20));
    }
}

/// The number is the same through a persisted table as through a walked one,
/// and it costs no source read.
///
/// The consumer stores this `u64` beside its cached table and never re-derives
/// it, so a table injected through `open_with_table` has to answer identically —
/// over a source that answers nothing, which is what says no byte was read to
/// produce it.
#[test]
fn a_persisted_table_answers_the_same_footprint_over_a_source_that_reads_nothing() {
    let _alone = alone();
    for name in ["bulk-blocks.xz", "mixed-dict-streams.xz", "empty-stream.xz"] {
        let path = fixture(name);
        for backend in compiled_backends() {
            let walked = reader_on(&path, backend);
            let table = walked.index().clone();
            let injected = Builder::new()
                .backend(backend)
                .open_with_table(Mute(table.compressed_file_size), table)
                .expect("the table validates");
            assert_eq!(
                injected.decode_footprint(),
                walked.decode_footprint(),
                "{name} under {backend}"
            );
            assert!(injected.decode_footprint() > 0, "never zero: {name}");
        }
    }
}

/// `decoder_bytes()` is the footprint without the chunk, over every swept fixture.
///
/// The identity is what the split is *for*: a caller whose source lends charges
/// `decoder_bytes()` and one whose source does not charges `decode_footprint()`,
/// so the two must differ by exactly the term a lending source drops and by
/// nothing else. Asserting it over every swept fixture (`intact`, the sweep's
/// exclusions out) and every compiled
/// backend is what would catch a fourth term being added to one side only —
/// which is the failure the accessor exists to make this crate's problem
/// instead of a caller's.
#[test]
fn decoder_bytes_is_the_footprint_less_the_chunk() {
    let _alone = alone();
    for name in intact() {
        let path = fixture(name);
        for backend in compiled_backends() {
            let reader = reader_on(&path, backend);
            assert_eq!(
                reader.decode_footprint(),
                reader.decoder_bytes() + reader.input_chunk_bytes(),
                "{name} under {backend}"
            );
            // Safe as a divisor for the same reason the sum is: the backend
            // term is unconditional, so no file drives this to zero.
            assert!(reader.decoder_bytes() > 0, "never zero: {name} under {backend}");
            assert!(reader.decoder_bytes() <= reader.decode_footprint(), "{name} under {backend}");
        }
    }
}

/// A source whose every read is an error and whose size is the file's.
struct Mute(u64);

impl pgdt_xz_seek::CompressedSource for Mute {
    fn size(&self) -> std::io::Result<u64> {
        Ok(self.0)
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other(format!("nothing may be read: {offset}+{}", buf.len())))
    }
}

/// The two backends' answers over one file differ by exactly their two
/// constants, and by nothing else.
///
/// The constants themselves are `pub(crate)`, so this is where a build carrying
/// both says what they are: `34,592 − 30,680`, the two XZ24 bounds. A change to
/// either constant that was not meant fails here as well as in the RSS test
/// above, and this arm needs no `/proc`.
///
/// It runs only where the build carries both backends, which is what
/// `cargo test --workspace` gates.
#[test]
fn the_backend_is_the_only_term_that_is_not_the_file_s() {
    let _alone = alone();
    let compiled = compiled_backends();
    if compiled.len() < 2 {
        return;
    }
    let path = fixture("bulk-blocks.xz");
    let liblzma = reader_on(&path, Backend::Liblzma).decode_footprint();
    let xz4rust = reader_on(&path, Backend::Xz4rust).decode_footprint();
    assert_eq!(liblzma - xz4rust, 34_592 - 30_680);
}
