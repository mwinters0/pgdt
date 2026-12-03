//! The footer walk, against the table oracle.
//!
//! The walk's evidence is the table oracle: for every fixture `xz --list -vv
//! --robot` can read, the table this crate walks out of the file must equal the
//! table `xz` reports, field for field. Both sides are the same type, so the
//! comparison is one `assert_eq!` over the whole value and not a spot check.
//!
//! The fixtures `xz` cannot list are the other half: each one names the variant
//! it must produce, asserted from the recipe that damaged it rather than parsed
//! out of `xz`'s stderr, per `docs/design/xz-invariants.md`'s XZ11.

use std::cell::Cell;
use std::fs::File;
use std::path::PathBuf;

use pgdt_xz_seek::{CompressedSource, Error, SeekTable, Window};

/// Every fixture `xz --list` reads, which is every intact one plus the two
/// whose damage is confined to a block payload.
const LISTABLE: &[&str] = &[
    "one-block.xz",
    "many-blocks.xz",
    "bulk-blocks.xz",
    "many-streams.xz",
    "many-streams-uneven.xz",
    "stream-padding.xz",
    "check-none.xz",
    "check-crc32.xz",
    "check-crc64.xz",
    "check-sha256.xz",
    "filter-x86.xz",
    "filter-delta.xz",
    "large-dict.xz",
    "header-declared-sizes.xz",
    "empty-stream.xz",
    "mixed-checks.xz",
    "trailing-padding.xz",
    "reserved-check.xz",
    "mixed-dict-streams.xz",
    "mixed-dict-blocks.xz",
    "corrupt-payload-check.xz",
    "corrupt-payload-derail.xz",
];

/// The fixtures the walk reads and `xz --list -vv` will not.
///
/// `-vv` reads every block header, so a file whose block header is damaged has
/// no verbose listing to be an oracle — while its index, which is what the walk
/// builds the table out of, is untouched. That gap is the fixture's whole point,
/// so it is a category here rather than a hole in [`LISTABLE`]: what these
/// files are checked against is stated by hand, in
/// [`a_damaged_first_block_header_is_an_unknown_dictionary_and_not_a_zero`].
const WALKS_UNLISTABLE: &[&str] = &["corrupt-block-header.xz"];

fn fixture(name: &str) -> PathBuf {
    pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds").join(name)
}

fn walked(name: &str) -> Result<SeekTable, Error> {
    SeekTable::from_source(&File::open(fixture(name)).expect("the fixture opens"))
}

#[test]
fn the_walk_is_the_oracle_s_table_for_every_fixture_xz_can_list() {
    // xz: XZ1 — `xz --list -vv --robot` lists every block, so its table is the walk's oracle
    for name in LISTABLE {
        let oracle = pgdt_xz_seek_harness::oracle::table_for(&fixture(name))
            .unwrap_or_else(|e| panic!("{name}: the oracle: {e}"));
        let ours = walked(name).unwrap_or_else(|e| panic!("{name}: the walk: {e}"));
        assert_eq!(ours, oracle, "{name}");
    }
}

#[test]
fn the_lists_here_cover_the_whole_corpus() {
    let named: Vec<&str> = LISTABLE
        .iter()
        .copied()
        .chain(WALKS_UNLISTABLE.iter().copied())
        .chain(DAMAGED.iter().map(|d| d.0))
        .collect();
    let mut missing: Vec<&str> = pgdt_xz_seek_fixtures::FIXTURES
        .iter()
        .map(|f| f.name)
        .filter(|n| !named.contains(n))
        .collect();
    missing.sort_unstable();
    assert!(missing.is_empty(), "fixtures nothing here walks: {missing:?}");
    assert_eq!(named.len(), pgdt_xz_seek_fixtures::FIXTURES.len());
}

/// A file in memory and the same file on disk are the same walk.
#[test]
fn a_slice_source_and_a_file_source_walk_identically() {
    for name in LISTABLE {
        let bytes = std::fs::read(fixture(name)).expect("the fixture reads");
        let slice: &[u8] = &bytes;
        assert_eq!(
            SeekTable::from_source(&slice).unwrap_or_else(|e| panic!("{name}: {e}")),
            walked(name).unwrap_or_else(|e| panic!("{name}: {e}")),
            "{name}"
        );
    }
}

/// A [`Window`] over the whole file is the file, for the walk's purposes.
///
/// The walk is the most read-shaped thing in the crate — backward, straddling,
/// with a fallback sized to an index — so running it over a window is the
/// cheapest corpus-wide evidence that the window answers what the source it was
/// cut from answers. Every fixture, and the tables must be equal field for
/// field.
#[test]
fn a_window_over_the_whole_file_walks_identically() {
    for name in LISTABLE {
        let bytes = std::fs::read(fixture(name)).expect("the fixture reads");
        let window = Window::new(0, bytes.len() as u64, bytes);
        assert_eq!(
            SeekTable::from_source(&window).unwrap_or_else(|e| panic!("{name}: {e}")),
            walked(name).unwrap_or_else(|e| panic!("{name}: {e}")),
            "{name}"
        );
    }
}

/// A window that does not hold what the walk reads fails as `Io`, not as damage.
///
/// This is the window's refusal seen from the layer that would otherwise
/// mislabel it: a short return where the bytes are merely absent from the
/// *window* is indistinguishable from end of file, and the walk turns that into
/// `Truncated` — a fetch-policy bug reported as a damaged file. The magic at
/// offset 0 is the first thing the walk reads, so a window over the file's tail
/// alone is the shortest way to ask.
#[test]
fn a_walk_over_a_window_that_is_missing_the_bytes_is_an_io_error() {
    let bytes = std::fs::read(fixture("many-streams.xz")).expect("the fixture reads");
    let size = bytes.len() as u64;
    let tail = Window::new(size - 4096, size, bytes[bytes.len() - 4096..].to_vec());
    match SeekTable::from_source(&tail) {
        Err(Error::Io { compressed_offset, source }) => {
            assert_eq!(compressed_offset, 0, "the walk reads the magic first");
            assert!(source.to_string().contains("outside the window"), "{source}");
        }
        other => panic!("expected Io, got {other:?}"),
    }
}

/// What each damaged fixture must be called, and where it must say the fault is.
///
/// The variant comes from the recipe that built the file, never from `xz`'s own
/// message: `xz` prints one string for several of these (XZ11).
type Damaged = (&'static str, fn(&Error) -> bool, &'static str);

const DAMAGED: &[Damaged] = &[
    (
        "not-xz.bin",
        |e| matches!(e, Error::NotXz { .. }),
        "the magic at offset 0 is the only thing that decides NotXz",
    ),
    (
        "truncated-block.xz",
        |e| matches!(e, Error::Truncated { .. }),
        "cut inside a block payload: no footer where one must be",
    ),
    (
        "truncated-index.xz",
        |e| matches!(e, Error::Truncated { .. }),
        "cut inside the index: no footer where one must be",
    ),
    (
        "truncated-footer.xz",
        |e| matches!(e, Error::Truncated { .. }),
        "six bytes short, so the file size is not a multiple of four",
    ),
    (
        "corrupt-footer.xz",
        |e| matches!(e, Error::IndexInconsistent { .. }),
        "the footer's own CRC32 fails at the first read the walk makes",
    ),
    (
        "corrupt-index.xz",
        |e| matches!(e, Error::IndexInconsistent { .. }),
        "the footer parses and the index's CRC32 does not match",
    ),
    (
        "index-span-overflow.xz",
        |e| matches!(e, Error::IndexInconsistent { .. }),
        "the index parses and its records sum past the address space, so the \
         stream start it implies cannot be derived",
    ),
];

#[test]
fn each_damaged_fixture_lands_on_the_variant_its_recipe_aimed_at() {
    for (name, want, why) in DAMAGED {
        let e = walked(name).err().unwrap_or_else(|| panic!("{name} walked clean"));
        assert!(want(&e), "{name}: {why}, got {e}");
        // Every fault the walk raises is about the file, so it carries an
        // offset in the compressed file's space, and it is inside the file it
        // was found in.
        let size = std::fs::metadata(fixture(name)).unwrap().len();
        let at = e
            .compressed_offset()
            .unwrap_or_else(|| panic!("{name}: a walk failure with no offset: {e}"));
        assert!(at <= size, "{name}: {e}");
    }
}

#[test]
fn not_xz_is_decided_before_anything_else_is_read() {
    let empty: &[u8] = b"";
    assert!(matches!(SeekTable::from_source(&empty), Err(Error::NotXz { compressed_offset: 0 })));

    // Magic and nothing after it: the file claims to be xz, so its failure is a
    // truncation and never `NotXz`.
    let stub: &[u8] = &[0xfd, b'7', b'z', b'X', b'Z', 0x00];
    assert!(matches!(SeekTable::from_source(&stub), Err(Error::Truncated { .. })));

    // Twelve bytes of good magic is a size a multiple of four, so this one gets
    // past the size check and dies at the missing footer instead.
    let short: &[u8] = &[0xfd, b'7', b'z', b'X', b'Z', 0x00, 0, 0, 0, 0, 0, 0];
    assert!(matches!(SeekTable::from_source(&short), Err(Error::Truncated { .. })));
}

/// The dictionary is **per stream**, and it is the *first* block's.
///
/// The oracle comparison above already covers this field on every listable
/// fixture, which is what makes it evidence rather than a spot check. What is
/// pinned here is the two shapes the field exists for, named so a change to the
/// walk cannot quietly pass by carrying one value across a whole file:
/// `mixed-dict-streams.xz` declares a different dictionary in each of its two
/// streams, and `mixed-dict-blocks.xz` declares a larger one in its second
/// block than in its first — the file the per-stream number understates.
#[test]
fn the_dictionary_is_the_first_block_of_each_stream() {
    let across = walked("mixed-dict-streams.xz").expect("the fixture walks");
    assert_eq!(across.streams.len(), 2);
    assert_eq!(across.streams[0].first_block_dict_size, Some(64 << 10));
    assert_eq!(across.streams[1].first_block_dict_size, Some(1 << 20));

    // One stream, and the field is its *first* block's 64 KiB — not the 1 MiB
    // the second block declares, and not a maximum over the stream. `KD214` is
    // the register entry about exactly this understatement.
    let within = walked("mixed-dict-blocks.xz").expect("the fixture walks");
    assert_eq!(within.streams.len(), 1);
    assert_eq!(within.blocks.len(), 2);
    assert_eq!(within.streams[0].first_block_dict_size, Some(64 << 10));

    // A stream with no blocks has no first block header to read, and zero is
    // what a chain naming no LZMA2 filter reports too: it is a dictionary, not
    // an "unknown".
    let empty = walked("empty-stream.xz").expect("the fixture walks");
    assert_eq!(empty.streams[0].block_count, 0);
    assert_eq!(empty.streams[0].first_block_dict_size, Some(0));
}

/// A first block header that will not parse is `None`, and the file still walks.
///
/// `corrupt-block-header.xz` is `mixed-dict-blocks.xz` with one bit flipped in
/// its first block header's own CRC32, so the index is exactly what `xz` wrote
/// and the walk succeeds — but no dictionary was read. Recording that as zero
/// would be indistinguishable from a chain naming no LZMA2 filter, and this is
/// the file on which the difference bites: the stream's *second* block declares
/// 1 MiB and decodes, so a consumer charging the stream zero would understate an
/// allocation the reader really makes. `None` is what forces it to decide.
///
/// The other half is that the damage is still reported where it happens: block 0
/// is refused at the read that meets it, with the block header's own CRC32
/// offset, and neither the walk nor the block beside it is poisoned by it.
#[test]
fn a_damaged_first_block_header_is_an_unknown_dictionary_and_not_a_zero() {
    // xz: XZ25 — the fixture is one `-vv` cannot list, so only the walk reads it
    let table = walked("corrupt-block-header.xz").expect("the index is untouched");
    assert_eq!(table.streams.len(), 1);
    assert_eq!(table.blocks.len(), 2);
    assert_eq!(table.streams[0].first_block_dict_size, None);

    // The geometry is the intact file's, field for field: only the header's
    // CRC32 changed, and the index never described it.
    let base = walked("mixed-dict-blocks.xz").expect("the fixture walks");
    assert_eq!(table.blocks, base.blocks);
    assert_eq!(base.streams[0].first_block_dict_size, Some(64 << 10));

    let file = File::open(fixture("corrupt-block-header.xz")).expect("the fixture opens");
    let mut reader = pgdt_xz_seek::Reader::new(file).expect("the reader opens");
    let mut buf = vec![0u8; 4096];
    let first = table.blocks[0].uncompressed_offset;
    match reader.read_at(first, &mut buf) {
        Err(Error::IndexInconsistent { compressed_offset }) => assert_eq!(
            compressed_offset,
            table.blocks[0].compressed_offset + 8,
            "the fault is the block header's own CRC32"
        ),
        other => panic!("expected IndexInconsistent, got {other:?}"),
    }

    // The second block's header is intact, and it is the one declaring 1 MiB —
    // the allocation a stream recorded as zero would have hidden.
    let second = table.blocks[1].uncompressed_offset;
    let n = reader.read_at(second, &mut buf).expect("the second block decodes");
    assert_eq!(n, buf.len());
}

/// A source that counts reads and bytes, so the walk's cost is a stated
/// property rather than a wall clock taken on one drive.
///
/// Both numbers are this crate's own calls: deterministic, identical on every
/// machine, and costing milliseconds to assert — `docs/design/decisions.md`,
/// "D274".
struct Counting {
    bytes: Vec<u8>,
    reads: Cell<usize>,
    bytes_read: Cell<u64>,
}

impl Counting {
    fn over(bytes: Vec<u8>) -> Counting {
        Counting { bytes, reads: Cell::new(0), bytes_read: Cell::new(0) }
    }

    /// The reads the walk itself made, less the magic read that precedes it.
    fn walk_reads(&self) -> usize {
        self.reads.get() - 1
    }
}

impl CompressedSource for Counting {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        self.reads.set(self.reads.get() + 1);
        let slice: &[u8] = &self.bytes;
        let n = slice.read_at(offset, buf)?;
        self.bytes_read.set(self.bytes_read.get() + n as u64);
        Ok(n)
    }

    fn size(&self) -> std::io::Result<u64> {
        Ok(self.bytes.len() as u64)
    }
}

/// The window's own size, and the lookahead the stream header's read carries
/// past it — together, what bounds a single read.
///
/// The walk fetches each stream's first block header in the same read as the
/// stream header (`src/table/walk.rs`, "The first block's header rides on the stream
/// header's read"), so a read is the window plus at most one block header.
const WINDOW: u64 = 4096;
const BLOCK_HEADER_MAX: u64 = 1024;

/// The smallest single-stream fixture bigger than the window, concatenated.
///
/// Concatenated streams are a legal `.xz` file and are the real multistream
/// corpus file's own shape; this one carries eight bytes of stream padding at
/// every boundary, since that is how the fixture ends. Each stream is 28 KB, so
/// no stream's header can fall inside the window fetched at its successor's
/// tail — which is what makes the read count exactly one a stream rather than
/// merely at most one.
fn concatenated(copies: usize) -> Vec<u8> {
    let one = std::fs::read(fixture("trailing-padding.xz")).expect("the fixture reads");
    assert!(one.len() as u64 > WINDOW, "a stream must exceed the window");
    one.repeat(copies)
}

/// The straddling window's whole point: one read a stream, not two.
///
/// The naive walk reads a stream's tail and then seeks back to its header, which
/// is 62,300 reads on the real multistream corpus file. Positioning the window
/// to end where the header ends carries the previous stream's index and footer
/// with it, so the count is the tail read plus one per stream — and fewer when a
/// stream is short enough to fall inside a neighbour's window.
#[test]
fn the_walk_makes_at_most_one_read_a_stream_plus_one_for_the_tail() {
    for name in LISTABLE {
        let src = Counting::over(std::fs::read(fixture(name)).expect("the fixture reads"));
        let t = SeekTable::from_source(&src).unwrap_or_else(|e| panic!("{name}: {e}"));
        // The magic read is the one every reader makes before the walk starts.
        let reads = src.walk_reads();
        assert!(
            reads <= t.stream_count() + 1,
            "{name}: {reads} reads for {} streams",
            t.stream_count()
        );
    }

    // On a file whose streams are far larger than the window, the bound is tight
    // and the naive walk would have made twice as many.
    let src = Counting::over(std::fs::read(fixture("many-streams.xz")).expect("the fixture reads"));
    let t = SeekTable::from_source(&src).unwrap();
    assert_eq!(t.stream_count(), 3);
    assert_eq!(src.walk_reads(), 4);
}

/// The same count two orders of magnitude further out, where it is a line.
///
/// Three streams cannot tell one read a stream from a constant, and the claim
/// the real corpus made is about 31,150 of them. Two stream counts pin the
/// count as `streams + 1` exactly — slope one, intercept one — which is the
/// machine-independent form of what the multistream file's walk costs on a
/// spinning drive: one rotation a stream, and no term in the file's size.
#[test]
fn the_read_count_is_one_a_stream_at_two_orders_more_streams() {
    // xz: XZ26 — a block header is at most 1024 bytes, so it rides the stream header's read
    for copies in [64usize, 256] {
        let bytes = concatenated(copies);
        let file_size = bytes.len() as u64;
        let src = Counting::over(bytes);
        let t = SeekTable::from_source(&src).expect("concatenated streams walk");

        assert_eq!(t.stream_count(), copies);
        assert_eq!(t.block_count(), 4 * copies);
        assert_eq!(t.uncompressed_size(), 65_536 * copies as u64);
        assert_eq!(src.walk_reads(), copies + 1);

        // The other half of why the walk is cheap: it reads a window and at
        // most one block header per read, and never the file. Two orders of
        // magnitude of file go past untouched.
        let read = src.bytes_read.get();
        assert!(
            read <= (WINDOW + BLOCK_HEADER_MAX) * (copies as u64 + 1),
            "{read} bytes read for {copies} streams"
        );
        assert!(read * 5 < file_size, "{read} bytes read of {file_size}");
    }
}
