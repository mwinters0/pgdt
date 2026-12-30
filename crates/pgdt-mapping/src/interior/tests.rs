use super::*;
use pgdt_core::{BlockHeader, Error};
use pgdt_dump::internal::Builder;
use pgdt_dump::internal::with_line_bound;
use pgdt_dump::internal::{ChunkCarry, scan_piece};
use pgdt_dump::{Event, ScannedLine, Scanner};
use pgdt_dump::{ReadOptions, ScanOptions};
use pgdt_fixtures::{edge_cases, fixture};
use pgdt_io::{BlockingRead, ByteRangeSource, Ledger, PartitionRead};
use pgdt_io::{LocalFileSource, OwnedSource, Parallelism, ReadingRun};
use pgdt_model::internal::{FieldCount, Kept, Recorder};
use pgdt_model::{BlockCensus, UnrepresentableTier};
use pgdt_model::{BlockRecord, DataBlock, FileLine, SpanBody};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

mod past_own;

/// A cancellation already asked for, so the scan under it stops at its
/// first poll rather than at a moment a test would have to arrange.
fn cancelled() -> CancellationToken {
    let cancel = CancellationToken::new();
    cancel.cancel();
    cancel
}

/// Counts every field spelled `infinity` past the format spec, as a
/// `date` column's count would, in every column a table can have
/// (`MaxHeapAttributeNumber`): what a split must count exactly as the
/// serial pass does.
struct Infinities(Vec<(usize, Kept)>);

impl Infinities {
    fn new() -> Arc<Self> {
        Arc::new(Self((0..1600).map(|column| (column, Kept::Head(b"infinity".len()))).collect()))
    }
}

impl FieldCount for Infinities {
    fn tested(&self) -> &[(usize, Kept)] {
        &self.0
    }

    fn tier(&self, _column: usize, field: &[u8]) -> Option<UnrepresentableTier> {
        (field == b"infinity").then_some(UnrepresentableTier::Format)
    }
}

/// A recorder of the block whose rows begin at `data_offset`, censusing and
/// counting it `columns` wide as the serial pass does here, and nothing at
/// the metadata level, `None`.
fn recorder(columns: Option<usize>, data_offset: u64) -> Recorder {
    let recorder = Recorder::new(Position::in_file(data_offset), FileLine::FIRST);
    match columns {
        Some(width) => recorder.with_census(width, Infinities::new()),
        None => recorder,
    }
}

/// The census `recorder` recorded, `None` for a block it does not census.
fn census_of(recorder: Recorder) -> Option<BlockCensus> {
    let header = BlockHeader { schema: None, table: "t".to_owned(), columns: Vec::new() };
    let end = recorder.data_offset();
    recorder.finish(&header, 0, end, None).expect("nothing observes here").census
}

/// A block's totals, as the serial pass states them at `CopyEnd`: what its
/// rows recorded of its census, and the `CopyEnd` itself.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Interior {
    census: Option<BlockCensus>,
    end: CopyEnd,
}

/// One `COPY` block as the **serial** pass states it: the reference every
/// split below is checked against.
#[derive(Debug, PartialEq, Eq)]
struct Reference {
    header_offset: u64,
    data_offset: u64,
    end_offset: u64,
    columns: Option<usize>,
    interior: Interior,
}

/// A region closed at `end` by a `\.` line an LF ends, each row a line too.
fn closed(end: CopyEnd) -> RegionScan {
    let lines = end.row_count + 1;
    RegionScan::Closed { end, lines }
}

/// What the serial scanner answers of the block `file` opens with, one buffer:
/// its region closed as the leader states it, or its refusal.
fn serial(file: &[u8]) -> Result<RegionScan> {
    let mut scanner = Scanner::new();
    let mut from = scanner.line();
    while let Some(event) = scanner.next_event(file, true)? {
        match event {
            Event::CopyStart(_) => from = scanner.line(),
            Event::CopyEnd(end) => {
                let lines = scanner.line().get() - from.get();
                return Ok(RegionScan::Closed { end: *end, lines });
            }
            _ => {}
        }
    }
    unreachable!("a block ends or is refused")
}

/// Drive the serial scanner and `map::Builder` over `file`, one buffer, as
/// `crate::forward::map_forward` does over its chunks, and report every `COPY` block it found.
/// Synchronous on purpose: the reference must not depend on a source, a
/// runtime or a chunk size, the very things the split may differ in.
fn reference(file: &[u8]) -> Vec<Reference> {
    let mut scanner = Scanner::new();
    let mut builder = Builder::with_database(None);
    let mut columns: Vec<usize> = Vec::new();
    let mut open: Option<(BlockHeader, Recorder)> = None;
    while let Some(event) = scanner.next_event(file, true).expect("a scannable file") {
        match event {
            Event::CopyStart(start) => {
                columns.push(start.header.columns.len());
                let recorder = recorder(Some(start.header.columns.len()), start.data_offset);
                open = Some((start.header.clone(), recorder));
                builder.on_copy_start(*start);
            }
            Event::Row(row) => open.as_mut().expect("a block open").1.row(row.offset, row.raw),
            Event::StreamedRow(_) => unreachable!("one buffer streams no row"),
            Event::CopyEnd(end) => {
                let (header, recorder) = open.take().expect("a block open");
                let record = pgdt_dump::internal::finish_block(recorder, &header, &end);
                builder.on_copy_end(*end, record.expect("nothing gathers here"));
            }
            Event::Line(line) => builder.feed_line(&line),
            Event::DollarQuoteEnd(end) => builder.on_dollar_quote_end(end.offset),
            Event::LargeObjectStart(start) => builder.on_large_object_start(start.start_offset),
            Event::LargeObjectEnd(end) => builder.on_large_object_end(end.end_offset),
            Event::RunStart(start) => builder.on_run_start(*start),
            Event::RunTuple(_) | Event::RunStatementEnd(_) => {}
            Event::RunEnd(end) => builder.on_run_end(*end, BlockRecord::default()),
        }
    }
    let spans = builder.finish(file.len() as u64);
    let mut widths = columns.into_iter();
    spans
        .into_iter()
        .filter_map(|span| match span.body {
            SpanBody::Data(DataBlock::Rows(block)) => Some(Reference {
                header_offset: block.address.header_offset,
                data_offset: block.address.data_offset,
                end_offset: block.address.end_offset,
                columns: Some(widths.next().expect("one header per block")),
                interior: Interior {
                    census: Some(
                        block
                            .record
                            .census
                            .clone()
                            .expect("every block is censused and counted here"),
                    ),
                    end: CopyEnd {
                        terminator_offset: block.address.terminator_offset,
                        end_offset: block.address.end_offset,
                        row_count: block.record.row_count,
                        longest_line: block.record.longest_line.map(|line| ScannedLine {
                            offset: block.address.data_offset + line.offset,
                            len: line.len,
                        }),
                    },
                },
            }),
            _ => None,
        })
        .collect()
}

/// Cut `[data_offset, end_offset)` into `pieces` even ranges, scan each the
/// way a worker would, and merge. The bytes handed to each piece run to
/// end of file — the caller's half of the contract.
fn split(file: &[u8], block: &Reference, pieces: usize) -> Option<Interior> {
    cut_up(file, block, pieces).0
}

/// The same, reporting how many pieces owned a row — what says a passing
/// equality was a real split.
fn cut_up(file: &[u8], block: &Reference, pieces: usize) -> (Option<Interior>, usize) {
    let len = block.end_offset - block.data_offset;
    let mut whole = recorder(block.columns, block.data_offset);
    let mut scans = Vec::with_capacity(pieces);
    let mut recorded = Vec::with_capacity(pieces);
    for i in 0..pieces as u64 {
        let start = block.data_offset + len * i / pieces as u64;
        let limit = block.data_offset + len * (i + 1) / pieces as u64;
        let entry = if i == 0 { PieceEntry::RowStart } else { PieceEntry::Resync };
        let mut piece = whole.piece();
        let scan = scan_piece(&file[start as usize..], start, entry, limit, &mut piece)
            .expect("a piece of a scannable file");
        recorded.push((piece, scan.terminator.is_some()));
        scans.push(scan);
    }
    // As `run_region` folds them: in file order, through the terminator.
    for (piece, terminates) in recorded {
        whole.absorb(piece);
        if terminates {
            break;
        }
    }
    let working = scans.iter().filter(|p| p.rows > 0).count();
    (merge(&scans).map(|end| Interior { census: census_of(whole), end }), working)
}

/// **The property the whole mechanism rests on: how a block's interior was
/// split must not be visible in the answer.** A block cut every which way
/// still reports the serial scanner's row count, terminator and end, and
/// the serial pass's census.
#[test]
fn a_split_interior_answers_what_the_serial_scanner_answers() {
    let files = [
        edge_cases(),
        fixture(16, "edge_cases", "default"),
        fixture(16, "types", "default"),
        fixture(16, "partitions", "default"),
        fixture(13, "edge_cases", "default"),
        fixture(18, "objects", "default"),
    ];
    let mut blocks_checked = 0usize;
    let mut really_split = 0usize;
    for path in files {
        let file = std::fs::read(&path).unwrap();
        let blocks = reference(&file);
        for block in &blocks {
            for pieces in [1usize, 2, 3, 4, 5, 7, 8, 16, 33, 64] {
                let (got, working) = cut_up(&file, block, pieces);
                assert_eq!(
                    got.as_ref(),
                    Some(&block.interior),
                    "{} block at {} in {pieces} pieces",
                    path.display(),
                    block.data_offset
                );
                if working > 1 {
                    really_split += 1;
                }
            }
            blocks_checked += 1;
        }
    }
    assert!(blocks_checked > 0, "fixture discovery found no COPY blocks");
    // Without this the equalities above could all be one piece owning
    // every row: the serial path compared to itself.
    assert!(really_split > 0, "no cut ever gave two pieces rows of their own");
}

/// More pieces than rows is the degenerate end of the same property: a
/// piece with no row start owns nothing, and every row is still seen once.
#[test]
fn more_pieces_than_rows_still_counts_every_row_once() {
    let file = b"COPY public.t (a) FROM stdin;\n1\n2\n3\n\\.\n\nSELECT 1;\n".to_vec();
    let block = &reference(&file)[0];
    assert_eq!(block.interior.end.row_count, 3);
    for pieces in 1..=40 {
        assert_eq!(split(&file, block, pieces).as_ref(), Some(&block.interior), "{pieces}");
    }
}

/// Pieces that do not reach the terminator answer `None` rather than
/// closing the block short, which is what tells the leader to hand out more
/// of the interior. The limit lands one byte into the first row.
#[test]
fn pieces_short_of_the_terminator_close_nothing() {
    let file = b"COPY public.t (a) FROM stdin;\n1\n2\n3\n\\.\n".to_vec();
    let block = &reference(&file)[0];
    let piece = scan_piece(
        &file[block.data_offset as usize..],
        block.data_offset,
        PieceEntry::RowStart,
        block.data_offset + 1,
        &mut recorder(block.columns, 0).piece(),
    )
    .unwrap();
    assert_eq!(piece.terminator, None);
    assert_eq!(piece.rows, 1);
    assert_eq!(piece.through, block.data_offset + 2);
    assert_eq!(merge(std::slice::from_ref(&piece)), None);
}

/// **A `\.` line past the block's end is not a terminator**, an earlier
/// piece having found the real one: `merge` never reaches past it.
#[test]
fn a_later_pieces_false_terminator_is_never_taken() {
    let file = b"COPY public.t (a) FROM stdin;\n1\n\\.\nSELECT 1;\n\\.\nSELECT 2;\n".to_vec();
    let block = &reference(&file)[0];

    let real = scan_piece(
        &file[block.data_offset as usize..],
        block.data_offset,
        PieceEntry::RowStart,
        block.end_offset,
        &mut recorder(block.columns, 0).piece(),
    )
    .unwrap();
    // The piece after the block reads the trailing `\.` as a terminator.
    let after = scan_piece(
        &file[block.end_offset as usize..],
        block.end_offset,
        PieceEntry::RowStart,
        file.len() as u64,
        &mut recorder(block.columns, 0).piece(),
    )
    .unwrap();
    assert!(after.terminator.is_some(), "the fixture must offer a false terminator");

    assert_eq!(merge(&[real, after]).as_ref(), Some(&block.interior.end));
}

/// The census is a union over the pieces, which is what makes a mixed
/// column resolvable: `{1,2}` in one piece and `{{1,2}}` in another records
/// `(1, 2)`, where either alone records a wrong single depth.
#[test]
fn the_census_unions_across_pieces() {
    let file = b"COPY public.t (a) FROM stdin;\n{1,2}\n{{1,2},{3,4}}\n\\.\n".to_vec();
    let block = &reference(&file)[0];
    assert_eq!(block.interior.census.as_ref().unwrap().shapes[0].dims, Some((1, 2)));

    let split = split(&file, block, 2).unwrap();
    assert_eq!(split.census.as_ref().unwrap().shapes[0].dims, Some((1, 2)));
    assert_eq!(&split, &block.interior);
}

/// **The count sums across pieces**, each value counted by the one piece
/// that owns its row, so a split counts what the serial pass counts.
#[test]
fn the_count_sums_across_pieces() {
    let file =
        b"COPY public.t (a, b) FROM stdin;\ninfinity\tx\n1\tinfinity\ninfinity\tinfinity\n2\t3\n\\.\n"
            .to_vec();
    let block = &reference(&file)[0];
    let census = block.interior.census.as_ref().unwrap();
    let counts: Vec<u64> = census.unrepresentable.iter().map(|c| c.format()).collect();
    assert_eq!(counts, [2, 2]);
    for pieces in 2..=4 {
        let (split, working) = cut_up(&file, block, pieces);
        assert!(working > 1, "a real split");
        assert_eq!(split.as_ref(), Some(&block.interior), "{pieces} pieces");
    }
}

/// **A block at the metadata level is counted and never censused**: its
/// pieces, handed no width, count the rows a censused split counts and
/// fold none of them (`docs/design/decisions.md`, "D35").
#[test]
fn a_split_handed_no_width_counts_its_rows_and_censuses_none() {
    let file = b"COPY public.t (a) FROM stdin;\n{1}\n{{2}}\n{3}\n{4}\n\\.\n".to_vec();
    let block = Reference { columns: None, ..reference(&file).remove(0) };
    let (split, working) = cut_up(&file, &block, 2);
    let split = split.unwrap();
    assert_eq!(working, 2, "a real split");
    assert_eq!(split.census, None);
    assert_eq!(split.end, block.interior.end);
}

/// **A piece never hands the scanner a mid-row byte**, and this is the row
/// that would be misread if it did: `a\.`, which COPY TEXT writes as
/// `a\\.`, so the tail from its second backslash is `\.` and an LF. I7's
/// guarantee is about a *line start*, so a piece entered there would close
/// the block early; the resync is a real forward read to the next LF.
#[test]
fn a_cut_inside_a_row_whose_tail_is_a_backslash_dot_is_resynced_past() {
    let file = b"COPY public.t (a) FROM stdin;\na\\\\.\n\\.\n".to_vec();
    let block = &reference(&file)[0];
    assert_eq!(block.interior.end.row_count, 1);
    // From the row's second backslash the bytes read `\.\n` — a
    // terminator line to anyone entering mid-row.
    let cut = block.data_offset + 2;
    assert_eq!(&file[cut as usize..cut as usize + 3], b"\\.\n");

    let piece = scan_piece(
        &file[cut as usize..],
        cut,
        PieceEntry::Resync,
        block.end_offset,
        &mut recorder(Some(1), 0).piece(),
    )
    .unwrap();
    assert_eq!(
        piece.terminator,
        Some((block.interior.end.terminator_offset, block.end_offset)),
        "the resync must skip the row's tail and find the real terminator"
    );
    assert_eq!(piece.rows, 0);

    for pieces in 1..=12 {
        assert_eq!(split(&file, block, pieces).as_ref(), Some(&block.interior), "{pieces}");
    }
}

/// **A test's source paired with the owner its reads go into**: a plain
/// file its own, a wrapper its file's, so a pass's runs size the pools its
/// reads take from, but for [`ShortPool`]'s.
pub(crate) trait Owned: ByteRangeSource + Sized + 'static {
    /// It, paired.
    fn owned(self: &Arc<Self>) -> OwnedSource;
}

impl Owned for LocalFileSource {
    fn owned(self: &Arc<Self>) -> OwnedSource {
        OwnedSource::built(Arc::clone(self))
    }
}

impl Owned for Recording {
    fn owned(self: &Arc<Self>) -> OwnedSource {
        OwnedSource::built(Arc::clone(&self.inner)).wrap(|_| Arc::clone(self) as _)
    }
}

impl Owned for ShortPool {
    /// Unseated, the read size and the grant its owner hears stated on to its
    /// file's.
    fn owned(self: &Arc<Self>) -> OwnedSource {
        let file = OwnedSource::built(Arc::clone(&self.inner));
        let owned = file.unseated().wrap(|_| Arc::clone(self) as _);
        let file = file.holdings().clone();
        owned.holdings().tap(move |told| match told {
            pgdt_io::internal::Told::ReadSize(len) => file.set_read_size(len),
            pgdt_io::internal::Told::Policy(policy) => file.set_policy(policy),
            _ => {}
        });
        owned
    }
}

/// What a pass over a file of `size` bytes reads `source` under: `options`,
/// `ledger` and `cancel`.
fn reads<'a>(
    source: &'a OwnedSource,
    options: &ScanOptions,
    ledger: &'a Ledger,
    cancel: &'a CancellationToken,
    size: u64,
) -> ReadContext<'a> {
    let extent = pgdt_io::Extent::Exact(size);
    let run = ReadingRun::new(options.parallelism);
    let options = options.read;
    let (width, carved) = (&FIXED, Default::default());
    ReadContext { source, archive: None, options, run, ledger, cancel, extent, width, carved }
}

/// Every lap at the arrangement's count, as a stated `--jobs` reads.
static FIXED: width::Width = width::Width::fixed();

/// [`scan_region`] over the region of `public.t` whose header is at
/// `header_offset` and whose rows begin at `data_offset`, in a file of `size`
/// bytes, read under `options` and `cancel` with no ledger limit, censused
/// `columns` wide where they are stated ([`recorder`]) and observed by
/// nobody.
async fn region<S: Owned>(
    source: &Arc<S>,
    options: &ScanOptions,
    cancel: &CancellationToken,
    header_offset: u64,
    data_offset: u64,
    columns: Option<usize>,
    size: u64,
) -> Result<RegionOutcome> {
    let recorded =
        region_recorded(source, options, cancel, header_offset, data_offset, columns, size);
    recorded.await.map(|(outcome, _)| outcome)
}

/// [`region`], and the census its recorder recorded.
async fn region_recorded<S: Owned>(
    source: &Arc<S>,
    options: &ScanOptions,
    cancel: &CancellationToken,
    header_offset: u64,
    data_offset: u64,
    columns: Option<usize>,
    size: u64,
) -> Result<(RegionOutcome, Option<BlockCensus>)> {
    let ledger = Ledger::unlimited();
    let file = source.owned();
    let ctx = reads(&file, options, &ledger, cancel, size);
    let mut recorder = recorder(columns, data_offset);
    let header = Position::in_file(header_offset);
    let recorder_of = &mut recorder;
    let region = Region {
        table: "public.t",
        header,
        data_offset,
        end: None,
        recorder: recorder_of,
        scanning: None,
    };
    let outcome = scan_region(&ctx, region, || false).await?;
    Ok((outcome, census_of(recorder)))
}

/// The byte counts a fixture-sized block has to be scheduled against.
///
/// A dump fixture is kilobytes and the source's own piece is several read
/// chunks (`pgdt_io`'s `PLAIN_PARTITION_CHUNKS`), so at the shipped chunk
/// size every block here sits inside one piece and the
/// scheduler gains nothing. Reading 8 bytes at a time makes the
/// source advise 64-byte pieces, each reader billed its 8-byte chunk, which
/// is what exercises the fold, the tail read and a line carried
/// across a worker's reads at all. **It is bounded above by the smallest
/// region any fixture here ends with**: [`scan_region`]'s floor is one
/// reader's charge, so a larger chunk would decline a trailing block and
/// the sweeps below, which assert a closed region and a non-empty read list
/// for every block, would fail on it.
pub(crate) fn scheduled(source: &LocalFileSource, jobs: usize) -> ScanOptions {
    pgdt_io::BuiltOver::owner(source).set_read_size(8);
    ScanOptions {
        read: ReadOptions::default().with_chunk_size(8),
        parallelism: Parallelism::workers(jobs, pgdt_io::DEFAULT_MEMORY_BUDGET),
    }
}

/// **The same property [`a_split_interior_answers_what_the_serial_scanner_answers`]
/// asserts about the parse, asserted about the schedule**: the cut the
/// leader actually makes — the source's own boundaries, its width and
/// its tail reads — is still invisible in the answer. At eight jobs the local
/// source's pool seats all eight readers (`docs/design/decisions.md`,
/// "D4"), so no read here waits on a slot; one that does is
/// [`a_scheduled_region_whose_readers_wait_on_a_short_pool_answers_the_same`].
#[tokio::test]
async fn a_scheduled_region_answers_what_the_serial_scanner_answers() {
    let files = [
        edge_cases(),
        fixture(16, "edge_cases", "default"),
        fixture(16, "types", "default"),
        fixture(13, "edge_cases", "default"),
    ];
    let mut blocks_checked = 0usize;
    for path in files {
        let file = std::fs::read(&path).unwrap();
        let size = file.len() as u64;
        let blocks = reference(&file);
        let source = Arc::new(LocalFileSource::open(&path).unwrap());
        for block in &blocks {
            for jobs in [2usize, 3, 8] {
                let options = scheduled(&source, jobs);
                let (got, census) = region_recorded(
                    &source,
                    &options,
                    &CancellationToken::new(),
                    block.header_offset,
                    block.data_offset,
                    block.columns,
                    size,
                )
                .await
                .unwrap();
                assert_eq!(
                    (got.scan, census),
                    (closed(block.interior.end.clone()), block.interior.census.clone()),
                    "{} block at {} under {jobs} jobs",
                    path.display(),
                    block.data_offset
                );
            }
            blocks_checked += 1;
        }
    }
    assert!(blocks_checked > 0, "fixture discovery found no COPY blocks");
}

/// The readers [`ShortPool`] announces to the plain file it wraps, fewer
/// than [`a_scheduled_region_whose_readers_wait_on_a_short_pool_answers_the_same`]
/// schedules: its pool's slots, `POOL_DEPTH` being no more.
const SEATED: usize = 4;

/// What [`ShortPool`] saw of its readers.
#[derive(Debug, Default)]
struct Seating {
    /// Buffers handed back and not yet dropped, every one charged a slot.
    held: usize,
    /// The most held at once.
    held_peak: usize,
    /// Reads that began with every slot held, so found none free.
    found_full: usize,
}

/// A plain file whose pool is announced [`SEATED`] readers however many
/// the leader plans, so a leader reading more makes its readers wait on a
/// slot under the `MayWait` it grants (`docs/design/decisions.md`, "D5"):
/// the run its file's owner seats is the test's, registered with it for the
/// test's life. So the pass's runs seat none of its file's pools: it is paired
/// unseated, and the grant and the read size go on to its file's owner.
/// A budget cannot do this, a plain file's workers and slots both being
/// the budget over a chunk. Each buffer is held briefly before it is handed
/// back, so the readers pile up behind the slots rather than finishing
/// between each other's reads.
struct ShortPool {
    inner: Arc<LocalFileSource>,
    seating: Arc<std::sync::Mutex<Seating>>,
}

/// One buffer [`ShortPool`] handed back, counted held until its last view
/// drops, which is when the pool beneath gets its slot back.
struct Held {
    bytes: bytes::Bytes,
    seating: Arc<std::sync::Mutex<Seating>>,
}

impl AsRef<[u8]> for Held {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.seating.lock().unwrap().held -= 1;
    }
}

impl pgdt_io::ByteRangeSource for ShortPool {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<bytes::Bytes>> + Send + '_>,
    > {
        Box::pin(async move {
            {
                let mut seating = self.seating.lock().unwrap();
                seating.found_full += usize::from(seating.held >= SEATED);
            }
            let bytes = self.inner.read_range(offset, len).await?;
            {
                let mut seating = self.seating.lock().unwrap();
                seating.held += 1;
                seating.held_peak = seating.held_peak.max(seating.held);
            }
            let held = Held { bytes, seating: Arc::clone(&self.seating) };
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            Ok(bytes::Bytes::from_owner(held))
        })
    }
    fn extent(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<pgdt_io::Extent>> + Send + '_>,
    > {
        self.inner.extent()
    }
    fn partitions(
        &self,
        range: std::ops::Range<u64>,
        chunk: usize,
        budget: u64,
    ) -> pgdt_io::Partitioning {
        self.inner.partitions(range, chunk, budget)
    }
}

/// **A scheduled region whose readers wait on a slot answers what the
/// serial scanner answers**: eight readers over a pool seating
/// [`SEATED`], some read beginning with every slot held, and no more
/// buffers out at once than the pool has slots, which the wait
/// `granting_wait` permits is what keeps: withheld, nothing holds them to it. A
/// reader holding two reads would hang here rather than fail
/// (`docs/design/decisions.md`, "D5"). A read finding every slot held may
/// still find one freed by its `obtain`; only an `introspect` build counts
/// the wait itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_scheduled_region_whose_readers_wait_on_a_short_pool_answers_the_same() {
    let files = [
        edge_cases(),
        fixture(16, "edge_cases", "default"),
        fixture(16, "types", "default"),
        fixture(13, "edge_cases", "default"),
    ];
    let mut blocks_checked = 0usize;
    let mut found_full = 0usize;
    for path in files {
        let file = std::fs::read(&path).unwrap();
        let size = file.len() as u64;
        let seating = Arc::new(std::sync::Mutex::new(Seating::default()));
        let inner = LocalFileSource::open(&path).unwrap();
        let seated = ReadingRun::new(Parallelism::workers(SEATED, pgdt_io::DEFAULT_MEMORY_BUDGET));
        let source = Arc::new(ShortPool { inner: Arc::new(inner), seating: Arc::clone(&seating) });
        let owned = OwnedSource::built(Arc::clone(&source.inner));
        let _seated = seated.register(&owned);
        for block in reference(&file) {
            let options = scheduled(&source.inner, 8);
            let (got, census) = region_recorded(
                &source,
                &options,
                &CancellationToken::new(),
                block.header_offset,
                block.data_offset,
                block.columns,
                size,
            )
            .await
            .unwrap();
            let context = format!("{} block at {}", path.display(), block.data_offset);
            assert_eq!(
                (got.scan, census),
                (closed(block.interior.end.clone()), block.interior.census.clone()),
                "{context}"
            );
            blocks_checked += 1;
        }
        let seating = seating.lock().unwrap();
        assert_eq!(seating.held, 0, "{}: every buffer came back", path.display());
        assert!(
            seating.held_peak <= SEATED,
            "{}: {} buffers out at once over {SEATED} slots",
            path.display(),
            seating.held_peak
        );
        found_full += seating.found_full;
    }
    assert!(blocks_checked > 0, "fixture discovery found no COPY blocks");
    assert!(found_full > 0, "no read found every slot held, so none waited");
}

/// Answers exactly what it wraps, recording every read's length — its async
/// read's and, unless it [declines](Recording::declining) one, its
/// synchronous read's, with the thread each of the latter ran on.
pub(crate) struct Recording {
    pub(crate) inner: Arc<LocalFileSource>,
    pub(crate) reads: Arc<std::sync::Mutex<Vec<(u64, usize)>>>,
    /// The thread each synchronous read ran on, in order.
    pub(crate) threads: Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>>,
    /// When set, the advice is restated as
    /// [`pgdt_io::PartitionRead::Whole`] over parcels starting at these
    /// offsets of the file, so a plain file's pieces, cut apart from them, are
    /// of several parcels and begin inside one.
    parcels: Option<Vec<u64>>,
    /// Whether it gives its synchronous read, as the local file does, or
    /// declines it, as a fetched source does.
    pub(crate) blocking: bool,
    /// The offset a read beginning at or past fails.
    fails_from: u64,
}

impl Recording {
    /// `inner`, recorded, its advice restated over `parcels` where given.
    pub(crate) fn new(inner: LocalFileSource, parcels: Option<Vec<u64>>) -> Self {
        let (reads, threads) = (Arc::default(), Arc::default());
        Self {
            inner: Arc::new(inner),
            reads,
            threads,
            parcels,
            blocking: true,
            fails_from: u64::MAX,
        }
    }

    /// The same, failing every read that begins at `offset` or past it.
    fn failing_from(self, offset: u64) -> Self {
        Self { fails_from: offset, ..self }
    }

    /// The same, declining the synchronous read: a piece reads it on the
    /// runtime, as it reads a fetched source.
    pub(crate) fn declining(self) -> Self {
        Self { blocking: false, ..self }
    }
}

/// A [`Recording`]'s synchronous read: its source's, recorded.
struct RecordedRead {
    inner: Arc<dyn BlockingRead>,
    reads: Arc<std::sync::Mutex<Vec<(u64, usize)>>>,
    threads: Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>>,
    fails_from: u64,
}

/// The read at `offset` of a [`Recording`] failing those from `fails_from`.
fn reads_at(offset: u64, fails_from: u64) -> Result<()> {
    match offset < fails_from {
        true => Ok(()),
        false => Err(Error::Io(std::io::Error::other("a read that fails"))),
    }
}

impl RecordedRead {
    fn record(&self, offset: u64, len: usize) -> Result<()> {
        self.reads.lock().unwrap().push((offset, len));
        self.threads.lock().unwrap().push(std::thread::current().id());
        reads_at(offset, self.fails_from)
    }
}

impl BlockingRead for RecordedRead {
    fn read_range(&self, offset: u64, len: usize) -> pgdt_core::Result<bytes::Bytes> {
        self.record(offset, len)?;
        self.inner.read_range(offset, len)
    }
    fn read_at_most(&self, offset: u64, len: usize) -> pgdt_core::Result<bytes::Bytes> {
        self.record(offset, len)?;
        self.inner.read_at_most(offset, len)
    }
    fn holding(self: Arc<Self>, hold: &Arc<pgdt_io::ParcelHold>) -> Arc<dyn BlockingRead> {
        let inner = Arc::clone(&self.inner).holding(hold);
        let (reads, threads) = (Arc::clone(&self.reads), Arc::clone(&self.threads));
        Arc::new(Self { inner, reads, threads, fails_from: self.fails_from })
    }
}

impl pgdt_io::ByteRangeSource for Recording {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<bytes::Bytes>> + Send + '_>,
    > {
        self.reads.lock().unwrap().push((offset, len));
        match reads_at(offset, self.fails_from) {
            Ok(()) => self.inner.read_range(offset, len),
            Err(e) => Box::pin(async { Err(e) }),
        }
    }
    fn extent(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<pgdt_io::Extent>> + Send + '_>,
    > {
        self.inner.extent()
    }
    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        let inner = self.inner.blocking_read().filter(|_| self.blocking)?;
        let (reads, threads) = (Arc::clone(&self.reads), Arc::clone(&self.threads));
        Some(Arc::new(RecordedRead { inner, reads, threads, fails_from: self.fails_from }))
    }
    fn partitions(
        &self,
        range: std::ops::Range<u64>,
        chunk: usize,
        budget: u64,
    ) -> pgdt_io::Partitioning {
        let advice = self.inner.partitions(range.clone(), chunk, budget);
        let Some(parcels) = &self.parcels else { return advice };
        let inside = |start: &u64| *start > range.start && *start < range.end;
        let starts = parcels.iter().copied().filter(inside).collect();
        advice.reading(PartitionRead::Whole { starts })
    }
}

/// **No read a worker makes on a `PartitionRead::Chunked` source exceeds
/// `ReadOptions::chunk_size_bytes`** — the first read of a piece, the tail
/// read past its limit and every read finishing a longer line alike, a line
/// longer than a read growing in the worker's carry rather than in its reads
/// ([`a_worker_reads_a_line_longer_than_a_read_once`]). It is what keeps
/// every buffer such a worker takes a *pooled* one (`pgdt_io`'s
/// `BufferPool::keeps` admits the announced length and nothing longer). It
/// is **not** source-agnostic: the parcel path reads to a parcel's end in one
/// read, which is a slice of it
/// ([`no_read_a_worker_makes_past_a_chunk_crosses_a_parcels_end`]) — evidence
/// `parallel-peak-rss`. The assertion is on the reads the leader issued, not
/// on the advice, read on a piece's own thread or, a source declining that,
/// on the runtime.
#[tokio::test]
async fn no_read_a_worker_makes_exceeds_the_chunk_size() {
    let path = edge_cases();
    let file = std::fs::read(&path).unwrap();
    let size = file.len() as u64;
    let blocks = reference(&file);
    let open = || LocalFileSource::open(&path).unwrap();
    let mut scheduled_blocks = 0usize;
    for source in [Recording::new(open(), None), Recording::new(open(), None).declining()] {
        let source = Arc::new(source);
        for block in &blocks {
            for jobs in [2usize, 3, 8] {
                source.reads.lock().unwrap().clear();
                let options = scheduled(&source.inner, jobs);
                let got = region(
                    &source,
                    &options,
                    &CancellationToken::new(),
                    block.header_offset,
                    block.data_offset,
                    block.columns,
                    size,
                )
                .await
                .unwrap();
                if matches!(got.scan, RegionScan::Closed { .. }) {
                    scheduled_blocks += 1;
                }
                let reads = source.reads.lock().unwrap();
                assert!(!reads.is_empty(), "a scheduled region reads something");
                for &(offset, len) in reads.iter() {
                    assert!(
                        len <= options.read.chunk_size_bytes,
                        "the read at {offset} under {jobs} jobs is {len} bytes, past the {}-byte \
                         chunk",
                        options.read.chunk_size_bytes
                    );
                }
            }
        }
    }
    assert!(scheduled_blocks > 0, "no region was actually scheduled");
}

/// **No read a worker makes past a chunk crosses a parcel's end on a
/// `PartitionRead::Whole` source**, for pieces of several parcels entered at
/// a parcel's start or inside one, over parcels of one length and of several
/// (`docs/design/decisions.md`, "D325"): a longer read is of a piece's own
/// rows, a slice of the parcel it begins in, and each past its limit a chunk,
/// which may be put together out of two. The rows are the serial scanner's whatever the
/// parcels. Asserted over a **plain** file restated as `Whole`, whose pieces
/// are cut apart from any parcel; that a compressed source's advice ends
/// such a read so is `pgdt_io`'s to assert, on each arm.
#[tokio::test]
async fn no_read_a_worker_makes_past_a_chunk_crosses_a_parcels_end() {
    let path = edge_cases();
    let file = std::fs::read(&path).unwrap();
    let size = file.len() as u64;
    let blocks = reference(&file);
    let parcels_of = |lengths: &[u64]| -> Vec<u64> {
        let ends = lengths.iter().cycle().scan(0, |at, length| {
            *at += length;
            Some(*at)
        });
        ends.take_while(|&at| at < size).collect()
    };
    for lengths in [&[24u64][..], &[11, 40, 3, 24, 17]] {
        let starts = parcels_of(lengths);
        let inner = LocalFileSource::open(&path).unwrap();
        let source = Arc::new(Recording::new(inner, Some(starts.clone())));
        let (mut closed, mut inside, mut cut_short) = (0usize, 0usize, 0usize);
        for block in &blocks {
            for jobs in [2usize, 3, 8] {
                source.reads.lock().unwrap().clear();
                let options = scheduled(&source.inner, jobs);
                let got = region(
                    &source,
                    &options,
                    &CancellationToken::new(),
                    block.header_offset,
                    block.data_offset,
                    block.columns,
                    size,
                )
                .await
                .unwrap();
                if let RegionScan::Closed { end, .. } = &got.scan {
                    closed += 1;
                    assert_eq!(end.end_offset, block.end_offset, "{lengths:?}, {jobs} jobs");
                    assert_eq!(
                        end.row_count, block.interior.end.row_count,
                        "{lengths:?}, {jobs} jobs"
                    );
                }
                let reads = source.reads.lock().unwrap();
                assert!(!reads.is_empty(), "a scheduled region reads something");
                let longer = reads.iter().filter(|(_, len)| *len > options.read.chunk());
                for &(offset, len) in longer {
                    let end = offset + len as u64;
                    let next = starts.partition_point(|&start| start <= offset);
                    let next = starts.get(next).copied().unwrap_or(size);
                    assert!(
                        end <= next,
                        "the read of {len} bytes at {offset} under {jobs} jobs crosses {next}, \
                         where the next parcel starts"
                    );
                    inside += usize::from(!starts.contains(&offset));
                    cut_short += usize::from(end == next);
                }
            }
        }
        assert!(closed > 0, "{lengths:?}: no region was actually scheduled");
        assert!(inside > 0, "{lengths:?}: no piece was entered inside a parcel");
        assert!(cut_short > 0, "{lengths:?}: no read was ended by its parcel");
    }
}

/// **Two ways to be declined, and neither is a branch on the source's
/// type**: a caller that states no parallelism keeps the serial path, and a
/// region too small for one reader's charge is left alone
/// however many jobs were stated.
#[tokio::test]
async fn a_region_too_small_to_cut_is_left_to_the_serial_scanner() {
    let path = fixture(16, "types", "default");
    let file = std::fs::read(&path).unwrap();
    let size = file.len() as u64;
    let block = &reference(&file)[0];
    let source = Arc::new(LocalFileSource::open(&path).unwrap());

    let serial = scheduled(&source, 1);
    assert!(serial.parallelism.is_serial(), "one job is the serial value, not a Workers of 1");
    let got = region(
        &source,
        &serial,
        &CancellationToken::new(),
        block.header_offset,
        block.data_offset,
        block.columns,
        size,
    )
    .await
    .unwrap();
    assert_eq!(got.scan, RegionScan::Declined);

    let shipped = ScanOptions {
        parallelism: Parallelism::workers(8, pgdt_io::DEFAULT_MEMORY_BUDGET),
        ..ScanOptions::default()
    };
    let got = region(
        &source,
        &shipped,
        &CancellationToken::new(),
        block.header_offset,
        block.data_offset,
        block.columns,
        size,
    )
    .await
    .unwrap();
    assert_eq!(got.scan, RegionScan::Declined, "a kilobyte block against a shipped chunk");
}

/// Cancellation is answered before a piece is cut, and is neither a closed block
/// nor an error: the caller banks the map it had before the region.
#[tokio::test]
async fn a_cancelled_region_closes_nothing_and_raises_nothing() {
    let path = fixture(16, "types", "default");
    let file = std::fs::read(&path).unwrap();
    let size = file.len() as u64;
    let block = &reference(&file)[0];
    let source = Arc::new(LocalFileSource::open(&path).unwrap());
    let options = scheduled(&source, 4);
    let got = region(
        &source,
        &options,
        &cancelled(),
        block.header_offset,
        block.data_offset,
        block.columns,
        size,
    )
    .await
    .unwrap();
    assert_eq!(got.scan, RegionScan::Cancelled);
}

/// **A count asked for is not a count delivered, and this is the only
/// party that knows the difference** (`docs/design/decisions.md`, "D64").
/// It is answered whatever became of the region, so a block too small to
/// cut still carries the arrangement-wide fact.
#[tokio::test]
async fn a_budget_affording_fewer_readers_than_asked_for_answers_a_shortfall() {
    let path = fixture(16, "types", "default");
    let file = std::fs::read(&path).unwrap();
    let size = file.len() as u64;
    let block = &reference(&file)[0];
    let source = Arc::new(LocalFileSource::open(&path).unwrap());
    // `scheduled` reads 8 bytes at a time, so a reader is billed 8 bytes,
    // and a 16-byte budget buys two readers where four were asked for.
    let advice = source.partitions(block.data_offset..size, 8, pgdt_io::DEFAULT_MEMORY_BUDGET);
    assert_eq!(advice.partition_bytes(), 8, "the fixture's own reader charge moved");

    let options = ScanOptions { parallelism: Parallelism::workers(4, 16), ..scheduled(&source, 4) };
    let got = region(
        &source,
        &options,
        &CancellationToken::new(),
        block.header_offset,
        block.data_offset,
        block.columns,
        size,
    )
    .await
    .unwrap();
    assert_eq!(
        got.report.shortfall,
        Some(Shortfall {
            asked: 4,
            delivered: 2,
            bound_by: BoundBy::Budget,
            // What the four asked for would have held — the source's own
            // per-worker term.
            would_hold_bytes: Some(8 * 4),
        }),
    );
}

/// **A probed pass's ceiling is what the cut seats**, said whether or not it
/// is short of the count asked for, and the shortfall beside it where it is;
/// a region the cut is not made for and nothing is short of says nothing, as
/// a fixed pass's silence does (`docs/design/decisions.md`, "D201").
#[tokio::test]
async fn a_probed_pass_reports_the_ceiling_its_cut_seats() {
    let path = fixture(16, "types", "default");
    let text = std::fs::read(&path).unwrap();
    let size = text.len() as u64;
    let block = &reference(&text)[0];
    let source = Arc::new(LocalFileSource::open(&path).unwrap());
    let file = source.owned();
    let (ledger, cancel) = (Ledger::unlimited(), CancellationToken::new());
    let probed = width::Width::probed();
    let report = async |options: &ScanOptions| {
        let ctx = ReadContext { width: &probed, ..reads(&file, options, &ledger, &cancel, size) };
        arrange(&ctx, block.data_offset).await.unwrap()
    };

    let (arrangement, got) = report(&scheduled(&source, 4)).await;
    assert_eq!(arrangement.map(|arrangement| arrangement.workers), Some(4));
    assert_eq!(got, ArrangementReport { shortfall: None, ceiling: Some(4) });

    // Four asked for, two afforded: the ceiling is the two.
    let short = ScanOptions { parallelism: Parallelism::workers(4, 16), ..scheduled(&source, 4) };
    let (_, got) = report(&short).await;
    assert_eq!(got.ceiling, Some(2));
    assert_eq!(got.shortfall.map(|shortfall| shortfall.delivered), Some(2));

    // One asked for: nothing to probe, nothing short.
    let (arrangement, got) = report(&scheduled(&source, 1)).await;
    assert!(arrangement.is_none());
    assert_eq!(got, ArrangementReport::default());

    // A fixed pass says no ceiling at the same cut.
    let options = scheduled(&source, 4);
    let ctx = reads(&file, &options, &ledger, &cancel, size);
    let (_, got) = arrange(&ctx, block.data_offset).await.unwrap();
    assert_eq!(got, ArrangementReport::default());
}

/// **Silence is the claim that the announced count was dispatched**, so the
/// two arrangements that deliver what was asked answer no shortfall: one
/// reader asked for, and a budget affording every reader asked for. The
/// region floor is not a shortfall either ([`Shortfall`]), which the
/// second case here pins.
#[tokio::test]
async fn an_arrangement_that_delivers_what_was_asked_answers_no_shortfall() {
    let path = fixture(16, "types", "default");
    let file = std::fs::read(&path).unwrap();
    let size = file.len() as u64;
    let block = &reference(&file)[0];
    let source = Arc::new(LocalFileSource::open(&path).unwrap());

    let serial = scheduled(&source, 1);
    let got = region(
        &source,
        &serial,
        &CancellationToken::new(),
        block.header_offset,
        block.data_offset,
        block.columns,
        size,
    )
    .await
    .unwrap();
    assert_eq!(got.scan, RegionScan::Declined, "one job is the serial path");
    assert_eq!(got.report.shortfall, None, "one reader asked for is one reader delivered");

    // A shipped chunk's charge against a file of kilobytes: declined by
    // the floor, a fact about where the leader stands and not about the
    // arrangement.
    let shipped = ScanOptions {
        parallelism: Parallelism::workers(8, pgdt_io::DEFAULT_MEMORY_BUDGET),
        ..ScanOptions::default()
    };
    let got = region(
        &source,
        &shipped,
        &CancellationToken::new(),
        block.header_offset,
        block.data_offset,
        block.columns,
        size,
    )
    .await
    .unwrap();
    assert_eq!(got.scan, RegionScan::Declined);
    assert_eq!(got.report.shortfall, None, "a region too small to cut is not a shortfall");
}

/// **Only the leader may say a block is unterminated**, the other half of
/// `scan_piece` never claiming end of file. The offset named is the
/// header's, as the serial scanner names it too.
#[tokio::test]
async fn a_block_the_file_ends_inside_is_unterminated() {
    let mut file = b"COPY public.t (a) FROM stdin;\n".to_vec();
    let data_offset = file.len() as u64;
    for i in 0..500 {
        file.extend_from_slice(format!("{i}\n").as_bytes());
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("truncated.sql");
    std::fs::write(&path, &file).unwrap();

    let source = Arc::new(LocalFileSource::open(&path).unwrap());
    let options = scheduled(&source, 4);
    let err = region(
        &source,
        &options,
        &CancellationToken::new(),
        0,
        data_offset,
        Some(1),
        file.len() as u64,
    )
    .await
    .expect_err("a COPY block with no terminator");
    assert!(
        matches!(&err, Error::UnterminatedCopyBlock { header_offset } if header_offset.offset() == 0),
        "unexpected error: {err}"
    );
}

/// A row longer than the tail read is carried across the worker's reads,
/// bounded by the same ceiling the serial loop enforces.
#[tokio::test]
async fn a_row_longer_than_a_tail_read_is_still_one_row() {
    let wide = "x".repeat(4096);
    let file = format!("COPY public.t (a) FROM stdin;\n{wide}\n{wide}\n{wide}\n\\.\n\nSELECT 1;\n")
        .into_bytes();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wide.sql");
    std::fs::write(&path, &file).unwrap();
    let block = &reference(&file)[0];
    assert_eq!(block.interior.end.row_count, 3);

    let source = Arc::new(LocalFileSource::open(&path).unwrap());
    for jobs in [2usize, 4, 8] {
        let options = scheduled(&source, jobs);
        let (got, census) = region_recorded(
            &source,
            &options,
            &CancellationToken::new(),
            block.header_offset,
            block.data_offset,
            block.columns,
            file.len() as u64,
        )
        .await
        .unwrap();
        let interior = Interior { census, end: block.interior.end.clone() };
        assert_eq!(got.scan, closed(block.interior.end.clone()), "{jobs} jobs");
        assert_eq!(interior, block.interior, "{jobs} jobs");
    }
}

/// The local file at `path`.
fn open_local(path: &std::path::Path) -> LocalFileSource {
    LocalFileSource::open(path).unwrap()
}

/// A block of one short row, a `LONG`-byte row and another short row, written
/// under `dir` and opened behind a [`Recording`]: the file, the block's data
/// offset, and the source.
const LONG: usize = 4096;

fn long_line(dir: &std::path::Path) -> (Vec<u8>, u64, Recording) {
    let header = "COPY public.t (a) FROM stdin;\n";
    let file = format!("{header}a\n{}\nb\n\\.\n", "x".repeat(LONG)).into_bytes();
    let path = dir.join("long.sql");
    std::fs::write(&path, &file).unwrap();
    let inner = LocalFileSource::open(&path).unwrap();
    let source = Recording::new(inner, None);
    (file, header.len() as u64, source)
}

/// Every read follows the one before it, so a piece's reads cover its bytes
/// once, and none is longer than `chunk`.
fn assert_read_once(reads: &[(u64, usize)], from: u64, chunk: usize) {
    let mut at = from;
    for &(offset, len) in reads {
        assert_eq!(offset, at, "a read at {offset} where the last ended at {at}: {reads:?}");
        assert!(len <= chunk, "a {len}-byte read at {offset}, past the {chunk}-byte chunk");
        at += len as u64;
    }
}

/// **The owner of a line longer than a read reads it once**: the
/// line grows in the worker's carry read by read, each read beginning
/// where the last ended and none past the chunk, and is one row once a read
/// ends it.
#[tokio::test]
async fn a_worker_reads_a_line_longer_than_a_read_once() {
    let dir = tempfile::tempdir().unwrap();
    let (text, data_offset, source) = long_line(dir.path());
    let source = Arc::new(source);
    let file = source.owned();
    let options = scheduled(&source.inner, 2);
    let (scans, read) = scan_partition(
        &reads(&file, &options, &Ledger::unlimited(), &CancellationToken::new(), text.len() as u64),
        (PartitionRead::Chunked, None),
        PieceEntry::RowStart,
        (&Position::in_file(0), data_offset..data_offset + 16),
        Extent::Exact(text.len() as u64),
        recorder(Some(1), data_offset).piece(),
        OwnRead(None),
    )
    .await;
    read.unwrap();
    let past_long = data_offset + 2 + LONG as u64 + 1;
    assert_eq!(scans.iter().map(|scan| scan.rows).sum::<u64>(), 2, "`a` and the long row");
    assert_eq!(scans.last().map(|scan| scan.through), Some(past_long));
    let reads = source.reads.lock().unwrap();
    assert_read_once(&reads, data_offset, options.read.chunk_size_bytes);
    let read: usize = reads.iter().map(|&(_, len)| len).sum();
    assert!(
        read as u64 <= past_long - data_offset + options.read.chunk_size_bytes as u64,
        "{read} bytes read for a piece ending at {past_long}"
    );
}

/// **A piece inside a line searches its own range and no further**, holding
/// nothing: it owns no row, the line's owner reading through it.
#[tokio::test]
async fn a_piece_inside_a_line_reads_its_own_range_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (text, data_offset, source) = long_line(dir.path());
    let source = Arc::new(source);
    let file = source.owned();
    let options = scheduled(&source.inner, 2);
    let start = data_offset + 2 + 64;
    let limit = start + 64;
    let (scans, read) = scan_partition(
        &reads(&file, &options, &Ledger::unlimited(), &CancellationToken::new(), text.len() as u64),
        (PartitionRead::Chunked, None),
        PieceEntry::Resync,
        (&Position::in_file(0), start..limit),
        Extent::Exact(text.len() as u64),
        recorder(Some(1), data_offset).piece(),
        OwnRead(None),
    )
    .await;
    read.unwrap();
    assert_eq!(scans.iter().map(|scan| scan.rows).sum::<u64>(), 0);
    let last = scans.last().unwrap();
    assert_eq!((last.through, last.next), (limit, PieceEntry::Resync));
    let reads = source.reads.lock().unwrap();
    assert_read_once(&reads, start, options.read.chunk_size_bytes);
    assert_eq!(reads.iter().map(|&(_, len)| len as u64).sum::<u64>(), limit - start);
}

/// **A worker holds a line to the bound exactly, as the serial loop does**:
/// the long row, its LF included, is read at a bound of its length and
/// refused at its start a byte under it, a read whole past the bound read in
/// reads of it, the table left to the region that knows it
/// ([`Error::in_copy_of`]), whether the piece reads it on its own thread
/// or on the runtime, and wherever its block lies, the start it names being
/// in the entry its block's header is in (`docs/design/decisions.md`,
/// "D298").
#[tokio::test]
async fn a_worker_holds_a_line_to_the_bound_exactly() {
    let dir = tempfile::tempdir().unwrap();
    let (text, data_offset, source) = long_line(dir.path());
    let declining = long_line(dir.path()).2.declining();
    let row = (LONG + 1) as u64;
    let end = data_offset + 2 + row + 2;
    let entry =
        pgdt_core::EntryName { place: 2, dump_id: 9, kind: "TABLE DATA".into(), table: None };
    let header = Position::in_entry(Arc::new(entry), 0);
    let sources = [Arc::new(source), Arc::new(declining)];
    // Read by chunks, as a plain file is, and as a parcel longer than the piece.
    let ways = [PartitionRead::Chunked, PartitionRead::Whole { starts: [].into() }];
    for (source, how) in sources.iter().flat_map(|s| ways.iter().map(move |how| (s, how))) {
        let file = source.owned();
        for (bound, refused) in [(LONG + 1, false), (LONG, true)] {
            let mut options = scheduled(&source.inner, 2);
            options.read = with_line_bound(options.read, bound);
            source.reads.lock().unwrap().clear();
            let (scans, read) = scan_partition(
                &reads(
                    &file,
                    &options,
                    &Ledger::unlimited(),
                    &CancellationToken::new(),
                    text.len() as u64,
                ),
                (how.clone(), None),
                PieceEntry::RowStart,
                (&header, data_offset..end),
                Extent::Exact(text.len() as u64),
                recorder(Some(1), data_offset).piece(),
                OwnRead(None),
            )
            .await;
            let rows = scans.iter().map(|scan| scan.rows).sum::<u64>();
            match (read.map(drop), refused) {
                (Ok(()), false) => assert_eq!(rows, 3, "{how:?} at {bound}"),
                (Err(Error::LineTooLong { offset, table: None, bound: b }), true) if b == bound => {
                    assert_eq!(offset, header.at(data_offset + 2), "{how:?} at {bound}");
                }
                (other, _) => panic!("{how:?} at {bound}: {other:?}"),
            }
            let reads = source.reads.lock().unwrap();
            assert!(reads.iter().all(|&(_, len)| len <= bound), "{how:?} at {bound}: {reads:?}");
        }
    }
}

/// Records the thread each field of every column it tests is asked about
/// on: the thread a piece's scan ran on, its census asking as it scans.
pub(crate) struct ScannedOn {
    pub(crate) tested: Vec<(usize, Kept)>,
    pub(crate) threads: std::sync::Mutex<Vec<std::thread::ThreadId>>,
}

impl FieldCount for ScannedOn {
    fn tested(&self) -> &[(usize, Kept)] {
        &self.tested
    }

    fn tier(&self, _column: usize, _field: &[u8]) -> Option<UnrepresentableTier> {
        self.threads.lock().unwrap().push(std::thread::current().id());
        None
    }
}

/// **`jobs` sent to a reader's kept thread over its `reads`, as one job a
/// stretch whose draws wait on nothing sends them**
/// (`docs/design/decisions.md`, "D281"): the first read's, and one more that
/// scans every chunk, each reading and drawing for the next, where its
/// source reads on that thread (`blocking`); and a source declining its read
/// reading each on the runtime and measuring it in a job of its own, beside
/// its scan's.
pub(crate) fn one_job_a_stretch(blocking: bool, jobs: usize, reads: usize, arm: &str) {
    assert!(reads > 2, "{arm}: {reads} reads, too few to run on");
    match blocking {
        true => assert_eq!(jobs, 2, "{arm}: {jobs} jobs over {reads} reads"),
        false => assert_eq!(jobs, 2 * reads, "{arm}: {jobs} jobs over {reads} reads"),
    }
}

/// Leave `threads` of the runtime's blocking threads idle, each having run a
/// job, so a job the pool is handed goes to whichever its condvar wakes.
pub(crate) async fn idle_blocking_threads(threads: usize) {
    let barrier = Arc::new(std::sync::Barrier::new(threads));
    let jobs: Vec<_> = (0..threads)
        .map(|_| {
            let barrier = Arc::clone(&barrier);
            tokio::task::spawn_blocking(move || {
                barrier.wait();
            })
        })
        .collect();
    for job in jobs {
        job.await.unwrap();
    }
}

/// **A piece reads and scans every chunk on one thread, kept for its life**,
/// however many of the runtime's blocking threads idle, where a
/// `spawn_blocking` a read and one a scan rotate over them
/// (`docs/design/decisions.md`, "D281"): every synchronous read of a block
/// read in many chunks, and every field its scan censuses, on one thread
/// that is not the runtime's, a stretch of chunks one job ([`one_job_a_stretch`]). A source declining the synchronous read is read
/// on the runtime, and scanned on one thread all the same.
#[tokio::test(flavor = "current_thread")]
async fn a_piece_reads_and_scans_every_chunk_on_one_thread() {
    idle_blocking_threads(8).await;
    let path = edge_cases();
    let file = std::fs::read(&path).unwrap();
    let size = file.len() as u64;
    let block = reference(&file)
        .into_iter()
        .filter(|block| block.columns.is_some_and(|columns| columns > 0))
        .max_by_key(|block| block.end_offset - block.data_offset)
        .expect("a block with a column");
    let runtime = std::thread::current().id();
    for source in [
        Recording::new(open_local(&path), None),
        Recording::new(open_local(&path), None).declining(),
    ] {
        let source = Arc::new(source);
        let file = source.owned();
        let options = scheduled(&source.inner, 2);
        let scanned = Arc::new(ScannedOn {
            tested: vec![(0, Kept::Whole)],
            threads: std::sync::Mutex::new(Vec::new()),
        });
        let columns = block.columns.expect("a block with a column");
        let counter: Arc<dyn FieldCount> = Arc::clone(&scanned) as Arc<dyn FieldCount>;
        let whole = Recorder::new(Position::in_file(block.data_offset), FileLine::FIRST)
            .with_census(columns, counter);
        let (ledger, cancel) = (Ledger::unlimited(), CancellationToken::new());
        let ctx = reads(&file, &options, &ledger, &cancel, size);
        let range = (&Position::in_file(0), block.data_offset..block.end_offset);
        let piece = scan_partition(
            &ctx,
            (PartitionRead::Chunked, None),
            PieceEntry::RowStart,
            range,
            Extent::Exact(size),
            whole.piece(),
            OwnRead(None),
        );
        let (scanned_piece, jobs) = pgdt_io::internal::counting_jobs(piece).await;
        let (scans, read) = scanned_piece;
        read.unwrap();
        let arm = if source.blocking { "kept" } else { "declined" };
        assert!(merge(&scans).is_some(), "{arm}: the piece reads to the terminator");
        let chunks = source.reads.lock().unwrap().len();
        assert!(chunks > 4, "{arm}: {chunks} reads, too few to rotate");
        one_job_a_stretch(source.blocking, jobs, chunks, arm);
        let scanned_on: std::collections::HashSet<_> =
            scanned.threads.lock().unwrap().iter().copied().collect();
        let read_on: std::collections::HashSet<_> =
            source.threads.lock().unwrap().iter().copied().collect();
        assert_eq!(scanned_on.len(), 1, "{arm}: scanned on {scanned_on:?}");
        assert!(!scanned_on.contains(&runtime), "{arm}: scanned on the runtime's thread");
        match source.blocking {
            true => assert_eq!(read_on, scanned_on, "kept: read on {read_on:?}"),
            false => assert!(read_on.is_empty(), "declined: no synchronous read"),
        }
    }
}

/// A run of `public.u`'s one-row statements, its columns listed, long
/// enough to be read in many 8-byte chunks.
fn insert_run() -> String {
    let mut file = String::from("SET standard_conforming_strings = on;\n\n");
    for i in 0..60 {
        file.push_str(&format!("INSERT INTO public.u (a, b) VALUES ({i}, 'q{i}');\n"));
    }
    file.push_str("\n\n--\n-- end\n--\n\n");
    file
}

/// **The run of the file at `path`, `size` bytes, as the leader is offered
/// it**: its start, its read at its first line, and what records it,
/// opened at its first tuple with a census of its columns on `counter`.
fn opened_run(
    path: &std::path::Path,
    size: u64,
    counter: Arc<dyn FieldCount>,
) -> (pgdt_dump::RunStart, pgdt_dump::internal::RunEntry, crate::open::OpenRun) {
    let text = std::fs::read(path).unwrap();
    let mut chunked = pgdt_dump::ChunkedScanner::new(Scanner::new(), size, ReadOptions::default());
    let mut opened = None;
    loop {
        let mut chunk = chunked.next_chunk_of(&text).unwrap();
        while let Some(event) = chunk.next_event().unwrap() {
            match event {
                Event::RunStart(start) => {
                    chunk.declare_run(None);
                    let entry = chunk.scanner().run_entry().expect("a run's start opens it");
                    opened = Some((
                        (*start).clone(),
                        entry,
                        crate::open::OpenRun::new(&start, &Position::in_file(0)),
                    ));
                }
                Event::RunTuple(tuple) => {
                    let (start, entry, mut run) = opened.expect("a tuple of an opened run");
                    let row = chunk.run_row().expect("a tuple's row");
                    let opening = |header: &BlockHeader, (offset, line)| crate::open::OpenBlock {
                        recorder: Recorder::new(offset, line)
                            .with_census(header.columns.len(), Arc::clone(&counter)),
                        streams: true,
                        offers_interior: true,
                    };
                    run.tuple(&tuple, row, || chunk.run_columns(), opening);
                    return (start, entry, run);
                }
                _ => {}
            }
        }
    }
}

/// **A run's piece reads and scans every chunk on one thread, kept for its
/// life**, however many of the runtime's blocking threads idle, as a `COPY`
/// piece does ([`a_piece_reads_and_scans_every_chunk_on_one_thread`];
/// `docs/design/decisions.md`, "D281"): every synchronous read of a run read
/// in many chunks, and every field its census tests, on one thread that is
/// not the runtime's, a stretch of chunks one job ([`one_job_a_stretch`]). A source declining the synchronous read is read on the
/// runtime, and scanned on one thread all the same.
#[tokio::test(flavor = "current_thread")]
async fn a_run_piece_reads_and_scans_every_chunk_on_one_thread() {
    idle_blocking_threads(8).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("run.sql");
    let text = insert_run();
    std::fs::write(&path, &text).unwrap();
    let size = text.len() as u64;
    let runtime = std::thread::current().id();
    for source in [
        Recording::new(open_local(&path), None),
        Recording::new(open_local(&path), None).declining(),
    ] {
        let source = Arc::new(source);
        let file = source.owned();
        let scanned = Arc::new(ScannedOn {
            tested: vec![(0, Kept::Whole)],
            threads: std::sync::Mutex::new(Vec::new()),
        });
        let counter: Arc<dyn FieldCount> = Arc::clone(&scanned) as Arc<dyn FieldCount>;
        let (start, entry, run) = opened_run(&path, size, counter);
        // What the first tuple's opening censused, on the runtime's thread.
        scanned.threads.lock().unwrap().clear();
        let (options, ledger, cancel) =
            (scheduled(&source.inner, 2), Ledger::unlimited(), CancellationToken::new());
        let ctx = reads(&file, &options, &ledger, &cancel, size);
        let at = (Position::in_file(start.offset), start.line);
        let piece = pgdt_dump::internal::ChunkedRunPiece::cut(
            &entry,
            at,
            u64::MAX,
            ctx.extent,
            options.read,
        );
        let recorder = run.piece(start.line).expect("an opened run");
        let thread = ReaderThread::new(ctx.source, "a test's run piece");
        let recording =
            run::read_piece(&thread, piece, recorder, (ctx.ledger.holder(), None), OwnRead(None));
        let (recorded, jobs) = pgdt_io::internal::counting_jobs(recording).await;
        let end = recorded.1.unwrap();
        let arm = if source.blocking { "kept" } else { "declined" };
        assert!(end.end.is_some(), "{arm}: the piece reads to its run's end");
        let chunks = source.reads.lock().unwrap().len();
        one_job_a_stretch(source.blocking, jobs, chunks, arm);
        let scanned_on: std::collections::HashSet<_> =
            scanned.threads.lock().unwrap().iter().copied().collect();
        let read_on: std::collections::HashSet<_> =
            source.threads.lock().unwrap().iter().copied().collect();
        assert_eq!(scanned_on.len(), 1, "{arm}: scanned on {scanned_on:?}");
        assert!(!scanned_on.contains(&runtime), "{arm}: scanned on the runtime's thread");
        match source.blocking {
            true => {
                assert!(chunks > 4, "kept: {chunks} reads, too few to rotate");
                assert_eq!(read_on, scanned_on, "kept: read on {read_on:?}");
            }
            false => assert!(read_on.is_empty(), "declined: no synchronous read"),
        }

        // The same piece read alone by the leader, recorded as the run's
        // serial read records it, a stretch one job alike.
        let counter: Arc<dyn FieldCount> = Arc::clone(&scanned) as Arc<dyn FieldCount>;
        let (start, entry, run) = opened_run(&path, size, Arc::clone(&counter));
        let opening: crate::open::Opening =
            Arc::new(move |header: &BlockHeader, (offset, line)| crate::open::OpenBlock {
                recorder: Recorder::new(offset, line)
                    .with_census(header.columns.len(), Arc::clone(&counter)),
                streams: true,
                offers_interior: true,
            });
        let mut fold = pgdt_dump::internal::RunFold::default();
        fold.enter(start.line);
        let alone = Box::new(run::Alone { run, fold, opening });
        source.reads.lock().unwrap().clear();
        let at = (Position::in_file(start.offset), start.line);
        let cut = pgdt_dump::internal::ChunkedRunPiece::cut;
        let piece = cut(&entry, at, u64::MAX, ctx.extent, options.read);
        let reading =
            run::read_piece(&thread, piece, alone, (ctx.ledger.holder(), None), OwnRead(None));
        let (read, jobs) = pgdt_io::internal::counting_jobs(reading).await;
        let end = read.1.unwrap();
        assert!(end.end.is_some(), "{arm}: the piece read alone reads to its run's end");
        let chunks = source.reads.lock().unwrap().len();
        one_job_a_stretch(source.blocking, jobs, chunks, &format!("{arm}: read alone"));
    }
}

/// **A piece's job ends on a draw that waits, its line still waiting under
/// its key** (`docs/design/decisions.md`, "D281"): over a block whose row
/// grows well past its chunks, the piece's first read, one job scanning to
/// the first draw for the row that waits, the chunk that draw dropped read
/// again once it is admitted, and one job scanning on to the terminator.
#[tokio::test(flavor = "current_thread")]
async fn a_piece_s_job_ends_on_a_draw_that_waits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.sql");
    let header = "COPY public.t (a) FROM stdin;\n";
    let long = format!("{}\n", "y".repeat(200));
    let text = format!("{header}1\n2\n{long}3\n\\.\n\n");
    std::fs::write(&path, &text).unwrap();
    let (size, data_offset) = (text.len() as u64, header.len() as u64);
    let line = data_offset + 4;
    let source = Arc::new(Recording::new(open_local(&path), None));
    let file = source.owned();
    let options = scheduled(&source.inner, 2);
    // Room for every line but the long row, whose field the census holds
    // whole as it streams.
    let (ledger, earlier) = pgdt_io::internal::waiting_ledger(64);
    let cancel = CancellationToken::new();
    let ctx = reads(&file, &options, &ledger, &cancel, size);
    let counter: Arc<dyn FieldCount> = Arc::new(ScannedOn {
        tested: vec![(0, Kept::Whole)],
        threads: std::sync::Mutex::new(Vec::new()),
    });
    let whole =
        Recorder::new(Position::in_file(data_offset), FileLine::FIRST).with_census(1, counter);
    let range = (&Position::in_file(0), data_offset..size - 4);
    let piece = scan_partition(
        &ctx,
        (PartitionRead::Chunked, None),
        PieceEntry::RowStart,
        range,
        Extent::Exact(size),
        whole.piece(),
        OwnRead(None),
    );
    let (scanned, jobs) = pgdt_io::internal::waits_behind(
        piece,
        &ledger,
        earlier,
        Position::in_file(line),
        "a piece",
    )
    .await;
    let (scans, read) = scanned;
    read.unwrap();
    let rows: u64 = scans.iter().map(|scan| scan.rows).sum();
    assert_eq!(rows, 4, "every row read");
    let chunks = source.reads.lock().unwrap().len();
    assert!(chunks > 8, "{chunks} reads");
    assert_eq!(jobs, 4, "{jobs} jobs over {chunks} reads");
}

/// A run of `public.u`'s one-row statements as [`insert_run`] writes it, and
/// the offset of its one statement holding a value that grows its line well
/// past the rest: a draw of [`RUN_ROOM`] or less meets each line but its.
fn insert_run_with_a_long_line() -> (String, u64) {
    let mut file = String::from("SET standard_conforming_strings = on;\n\n");
    let mut line = 0;
    for i in 0..20 {
        if i == 10 {
            line = file.len() as u64;
            let long = "y".repeat(400);
            file.push_str(&format!("INSERT INTO public.u (a, b) VALUES ({i}, '{long}');\n"));
        } else {
            file.push_str(&format!("INSERT INTO public.u (a, b) VALUES ({i}, 'q{i}');\n"));
        }
    }
    file.push_str("\n\n--\n-- end\n--\n\n");
    (file, line)
}

/// The room beside which a run's line of [`insert_run_with_a_long_line`]
/// draws, its rows beside it: the long line's alone passes it.
const RUN_ROOM: u64 = 512;

/// **A run's piece's job ends on a draw that waits, its line still waiting
/// under its key**, worker or read alone by the leader, as a `COPY` piece's
/// does ([`a_piece_s_job_ends_on_a_draw_that_waits`]).
#[tokio::test(flavor = "current_thread")]
async fn a_run_piece_s_job_ends_on_a_draw_that_waits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("run.sql");
    let (text, line) = insert_run_with_a_long_line();
    std::fs::write(&path, &text).unwrap();
    let size = text.len() as u64;
    let source = Arc::new(Recording::new(open_local(&path), None));
    let file = source.owned();
    let options = scheduled(&source.inner, 2);
    let cancel = CancellationToken::new();
    let counter: Arc<dyn FieldCount> = Arc::new(ScannedOn {
        tested: vec![(0, Kept::Whole)],
        threads: std::sync::Mutex::new(Vec::new()),
    });

    let (ledger, earlier) = pgdt_io::internal::waiting_ledger(RUN_ROOM);
    let ctx = reads(&file, &options, &ledger, &cancel, size);
    let (start, entry, run) = opened_run(&path, size, Arc::clone(&counter));
    let piece = pgdt_dump::internal::ChunkedRunPiece::cut(
        &entry,
        (Position::in_file(start.offset), start.line),
        u64::MAX,
        ctx.extent,
        options.read,
    );
    let recorder = run.piece(start.line).expect("an opened run");
    let thread = ReaderThread::new(ctx.source, "a test's run piece");
    let recording =
        run::read_piece(&thread, piece, recorder, (ctx.ledger.holder(), None), OwnRead(None));
    let (recorded, jobs) = pgdt_io::internal::waits_behind(
        recording,
        &ledger,
        earlier,
        Position::in_file(line),
        "a run's piece",
    )
    .await;
    assert!(recorded.1.unwrap().end.is_some(), "the piece reads to its run's end");
    let chunks = source.reads.lock().unwrap().drain(..).count();
    assert!(chunks > 8, "{chunks} reads");
    assert_eq!(jobs, 4, "{jobs} jobs over {chunks} reads");

    let (ledger, earlier) = pgdt_io::internal::waiting_ledger(RUN_ROOM);
    let ctx = reads(&file, &options, &ledger, &cancel, size);
    let (start, entry, run) = opened_run(&path, size, Arc::clone(&counter));
    let opening: crate::open::Opening =
        Arc::new(move |header: &BlockHeader, (offset, line)| crate::open::OpenBlock {
            recorder: Recorder::new(offset, line)
                .with_census(header.columns.len(), Arc::clone(&counter)),
            streams: true,
            offers_interior: true,
        });
    let mut fold = pgdt_dump::internal::RunFold::default();
    fold.enter(start.line);
    let alone = Box::new(run::Alone { run, fold, opening });
    let at = (Position::in_file(start.offset), start.line);
    let cut = pgdt_dump::internal::ChunkedRunPiece::cut;
    let piece = cut(&entry, at, u64::MAX, ctx.extent, options.read);
    let reading =
        run::read_piece(&thread, piece, alone, (ctx.ledger.holder(), None), OwnRead(None));
    let (read, jobs) = pgdt_io::internal::waits_behind(
        reading,
        &ledger,
        earlier,
        Position::in_file(line),
        "read alone",
    )
    .await;
    assert!(read.1.unwrap().end.is_some(), "the piece read alone reads to its run's end");
    let chunks = source.reads.lock().unwrap().len();
    assert!(chunks > 8, "{chunks} reads");
    assert_eq!(jobs, 4, "read alone: {jobs} jobs over {chunks} reads");
}

/// **A split block refuses the row a serial scan refuses** (I91): the
/// first row ending otherwise than the block's first, named by `COPY`'s
/// line and its offset, whichever piece it falls in and whether or not it
/// starts one; and the DDL after the terminator, scanned as rows by a piece
/// past the block, is held to nothing — a literal's raw CR included (I90).
#[tokio::test]
async fn a_split_block_refuses_the_row_a_serial_scan_refuses() {
    const TAIL: &[u8] = b"\\.\n\nCREATE TYPE public.e AS ENUM (\n    'a\r\nb'\n);\n";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("endings.sql");
    let header = b"COPY public.t (a) FROM stdin;\n";
    for (block, odd, refusal) in [
        ("\n", "\r\n", pgdt_core::RowEndingRefusal::LiteralCarriageReturn),
        ("\r\n", "\n", pgdt_core::RowEndingRefusal::LiteralNewline),
    ] {
        for odd_row in [None, Some(1u64), Some(37), Some(150), Some(299)] {
            let mut file = header.to_vec();
            let mut odd_offset = 0u64;
            for i in 0..300u64 {
                if Some(i) == odd_row {
                    odd_offset = file.len() as u64;
                }
                let ending = if Some(i) == odd_row { odd } else { block };
                file.extend_from_slice(format!("{i}{ending}").as_bytes());
            }
            file.extend_from_slice(TAIL);
            std::fs::write(&path, &file).unwrap();
            let source = Arc::new(LocalFileSource::open(&path).unwrap());
            for jobs in [2usize, 3, 8] {
                let options = scheduled(&source, jobs);
                let got = region_recorded(
                    &source,
                    &options,
                    &CancellationToken::new(),
                    0,
                    header.len() as u64,
                    Some(1),
                    file.len() as u64,
                )
                .await;
                let context = format!("{block:?} block, odd row {odd_row:?}, {jobs} jobs");
                match (odd_row, got) {
                    (None, Ok((outcome, census))) => {
                        let interior = reference(&file).remove(0).interior;
                        assert_eq!(outcome.scan, closed(interior.end), "{context}");
                        assert_eq!(census, interior.census, "{context}");
                    }
                    (
                        Some(row),
                        Err(Error::RowEndingRefused { table, line, line_offset, refusal: why }),
                    ) => {
                        assert_eq!(
                            (table.as_str(), line, line_offset.offset(), why),
                            ("public.t", row + 1, odd_offset, refusal),
                            "{context}"
                        );
                    }
                    (_, other) => panic!("{context}: {other:?}"),
                }
            }
        }
    }
}

/// **A split block answers what a serial scan answers of a line the file's end
/// closes** (I91): a `\.` refused, or read as the block's end where a restore
/// reads it, a CR after it in a block of bare-CR rows (`KD101`), its line then no
/// LF's; a last row held to the block's first row's ending, streamed or held, in
/// one piece or running through several; and the block then unterminated.
#[tokio::test]
async fn a_split_block_answers_a_line_the_file_s_end_closes_as_a_serial_scan_does() {
    let long = "x".repeat(1000);
    let tails = ["", "\\.", "\\.\r", "y", "y\r", "y\rz", "\\.y", &long, &format!("{long}\r")];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ends.sql");
    let (mut closes, mut refused) = (0, [0; 3]);
    for ending in ["\n", "\r\n", "\r0\n"] {
        for (tail, rows) in tails.iter().flat_map(|tail| (90..110u64).map(move |rows| (tail, rows)))
        {
            let mut file = b"COPY public.t (a) FROM stdin;\n".to_vec();
            let data_offset = file.len() as u64;
            (0..rows).for_each(|i| file.extend_from_slice(format!("{i}{ending}").as_bytes()));
            file.extend_from_slice(tail.as_bytes());
            std::fs::write(&path, &file).unwrap();
            let serial = serial(&file);
            match &serial {
                Ok(_) => closes += 1,
                Err(Error::UnendedCopyTerminator { .. }) => refused[0] += 1,
                Err(Error::RowEndingRefused { .. }) => refused[1] += 1,
                Err(Error::UnterminatedCopyBlock { .. }) => refused[2] += 1,
                Err(other) => panic!("{other}"),
            }
            let source = Arc::new(LocalFileSource::open(&path).unwrap());
            for jobs in [2usize, 3, 8] {
                let options = scheduled(&source, jobs);
                let (cancel, size) = (CancellationToken::new(), file.len() as u64);
                let read = region(&source, &options, &cancel, 0, data_offset, Some(1), size).await;
                assert_eq!(
                    format!("{:?}", read.map(|outcome| outcome.scan)),
                    format!("{serial:?}"),
                    "{rows} rows ending {ending:?}, then {tail:?}, {jobs} jobs"
                );
            }
        }
    }
    assert!(closes > 0 && refused.iter().all(|&met| met > 0), "{closes} closed, {refused:?}");
}

/// **A refused row ending is raised ahead of a later failure of its own piece**,
/// as a serial scan raises it: a line past the bound, or a read that fails, on
/// the piece's thread or on the runtime, wherever in its piece the row lies.
#[tokio::test]
async fn a_split_block_raises_a_refused_row_ahead_of_its_piece_s_later_failure() {
    const BOUND: usize = 100;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("refused.sql");
    for before in 1..70u64 {
        let mut file = b"COPY public.t (a) FROM stdin;\n".to_vec();
        let data_offset = file.len() as u64;
        (0..before).for_each(|_| file.extend_from_slice(b"1\n"));
        let odd = file.len() as u64;
        file.extend_from_slice(b"2\r\n");
        let past = file.len() as u64;
        file.extend_from_slice("x".repeat(2 * BOUND).as_bytes());
        file.extend_from_slice(b"\n\\.\n");
        std::fs::write(&path, &file).unwrap();
        let open = || Recording::new(open_local(&path), None);
        let sources = [
            ("a line past the bound", open()),
            ("a failed read on the piece's thread", open().failing_from(past)),
            ("a failed read on the runtime", open().failing_from(past).declining()),
        ];
        for (failure, source) in sources {
            let source = Arc::new(source);
            for jobs in [2usize, 8] {
                let mut options = scheduled(&source.inner, jobs);
                options.read = with_line_bound(options.read, BOUND);
                let (cancel, size) = (CancellationToken::new(), file.len() as u64);
                let read = region(&source, &options, &cancel, 0, data_offset, Some(1), size).await;
                let context = format!("{failure}, {before} rows before, {jobs} jobs");
                match read {
                    Err(Error::RowEndingRefused { line, line_offset, .. }) => {
                        assert_eq!((line, line_offset.offset()), (before + 1, odd), "{context}");
                    }
                    other => panic!("{context}: {other:?}"),
                }
            }
        }
    }
}

/// Every read of a piece from `start` to `limit`, in `chunk`-byte reads of
/// `file` as `scan_partition` makes them, the scans they answered, and the
/// census the piece recorded, `columns` wide ([`recorder`]).
fn read_piece(
    file: &[u8],
    start: u64,
    limit: u64,
    chunk: usize,
    columns: Option<usize>,
) -> (Vec<PieceScan>, Option<BlockCensus>) {
    let mut carry = ChunkCarry::new(chunk);
    let mut whole = recorder(columns, start);
    let mut piece = whole.piece();
    let (mut at, mut entry, mut out) = (start as usize, PieceEntry::RowStart, Vec::new());
    while at < file.len() {
        let end = (at + chunk).min(file.len());
        let eof = end == file.len();
        let read = scan_read(&mut carry, &file[at..end], at as u64, eof, entry, limit, &mut piece)
            .expect("a piece records its endings rather than refusing them");
        out.extend(read.scans);
        if read.done || eof {
            break;
        }
        entry = read.next;
        at = end;
    }
    whole.absorb(piece);
    (out, census_of(whole))
}

/// **A worker censusing a block streams a row and censuses it as one
/// held**: a block whose long rows hold array literals, a counted `infinity`
/// among them and a field cut by a CR, read as one piece in reads of several
/// sizes, censuses what one scan of its span whole does.
#[test]
fn a_censusing_worker_streams_a_row_and_censuses_it_as_held() {
    let long = "x".repeat(300);
    for ending in ["\n", "\r\n"] {
        let header = "COPY public.t (a, b, c) FROM stdin;\n";
        let rows = [
            format!("{{{{{long}}}}}\tinfinity\t[0:1]={{1,2}}"),
            format!("infinity\t{long}\t{{}}\textra\t{{{{1}}}}"),
            // A CR a backslash escapes is its field's own byte, in the
            // middle and at the end of the line.
            format!("{long}infinity\t\\\r\t{{1}}\\\r"),
            "a\t{2}\tinfinity".to_owned(),
        ];
        let body: String = rows.iter().map(|row| format!("{row}{ending}")).collect();
        let file = format!("{header}{body}\\.\n").into_bytes();
        let start = header.len() as u64;
        let mut whole = recorder(Some(3), start);
        let mut piece = whole.piece();
        scan_piece(
            &file[start as usize..],
            start,
            PieceEntry::RowStart,
            file.len() as u64,
            &mut piece,
        )
        .expect("one span");
        whole.absorb(piece);
        let whole = census_of(whole);
        for chunk in [1usize, 2, 3, 5, 64, 299, 301] {
            let (scans, census) = read_piece(&file, start, file.len() as u64, chunk, Some(3));
            let end = merge(&scans).expect("the terminator");
            assert_eq!(census, whole, "{ending:?} rows, chunk {chunk}");
            assert_eq!(end.row_count, 4, "{ending:?} rows, chunk {chunk}");
        }
    }
}

/// **A worker on a block at the metadata level streams a row as a censusing
/// one does**: its scans of a block whose rows run many reads long — through
/// their ending, whatever it is, and wherever the piece's limit falls — are
/// those a worker censusing them answers, censuses aside.
#[test]
fn a_metadata_level_worker_streams_what_it_would_hold() {
    let value = "x".repeat(300);
    for ending in ["\n", "\r\n", "\rx\n"] {
        let header = "COPY public.t (a) FROM stdin;\n";
        let file =
            format!("{header}a{ending}{value}{ending}\\\\{value}\\\r{value}{ending}b{ending}\\.\n")
                .into_bytes();
        let start = header.len() as u64;
        for chunk in [1usize, 2, 3, 5, 64, 299] {
            for limit in [start + 1, start + 40, start + 330, start + 700, file.len() as u64] {
                let (streamed, _) = read_piece(&file, start, limit, chunk, None);
                let (held, _) = read_piece(&file, start, limit, chunk, Some(1));
                assert_eq!(streamed, held, "{ending:?} rows, chunk {chunk}, limit {limit}");
            }
        }
    }
}

/// A read, by where it begins and how long it is.
type Read = (u64, usize);

/// A plain file whose reads are recorded as they begin, those `holds` picks
/// waiting until one `until` picks has begun, and a moment more.
struct Holding {
    inner: Arc<LocalFileSource>,
    holds: Box<dyn Fn(Read) -> bool + Send + Sync>,
    until: Box<dyn Fn(Read) -> bool + Send + Sync>,
    /// Where its parcels start, its advice then restated as
    /// [`pgdt_io::PartitionRead::Whole`] over them.
    parcels: Option<Vec<u64>>,
    /// What its scan draws on, limited and with room to spare, so it counts
    /// the readers out past its count.
    ledger: Ledger,
    reads: tokio::sync::watch::Sender<Vec<Read>>,
    /// What had begun a moment after the first read held was let go, and how
    /// many readers were out past the count.
    by_then: std::sync::Mutex<(Vec<Read>, usize)>,
}

impl Holding {
    fn new(
        path: &std::path::Path,
        holds: impl Fn(Read) -> bool + Send + Sync + 'static,
        until: impl Fn(Read) -> bool + Send + Sync + 'static,
    ) -> Self {
        let inner = Arc::new(open_local(path));
        let reads = tokio::sync::watch::Sender::new(Vec::new());
        let (holds, until) = (Box::new(holds), Box::new(until));
        let allowance = pgdt_io::Allowance::Stated(1 << 30);
        let one = pgdt_io::ArrangementRequest::recommended(1, None);
        let ledger = pgdt_io::Arrangement::resolve(&allowance, one).unwrap().ledger().clone();
        let by_then = Default::default();
        Self { inner, holds, until, parcels: None, ledger, reads, by_then }
    }

    /// The same, cut and read as a compressed file whose parcels start at
    /// `parcels` is.
    fn in_parcels(self, parcels: Vec<u64>) -> Self {
        Self { parcels: Some(parcels), ..self }
    }

    /// The reads begun by a moment after the first one held was let go, of
    /// those `of` picks, in file order.
    fn begun(&self, of: impl Fn(Read) -> bool) -> Vec<Read> {
        let (by_then, _) = &*self.by_then.lock().unwrap();
        assert!(!by_then.is_empty(), "no read was held");
        let mut begun: Vec<Read> = by_then.iter().copied().filter(|&read| of(read)).collect();
        begun.sort_unstable();
        begun
    }

    /// How many readers were out past the count at that moment, as the ledger
    /// was told.
    fn past(&self) -> usize {
        self.by_then.lock().unwrap().1
    }
}

impl Owned for Holding {
    fn owned(self: &Arc<Self>) -> OwnedSource {
        OwnedSource::built(Arc::clone(&self.inner)).wrap(|_| Arc::clone(self) as _)
    }
}

impl ByteRangeSource for Holding {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<bytes::Bytes>> + Send + '_>,
    > {
        Box::pin(async move {
            self.reads.send_modify(|reads| reads.push((offset, len)));
            if (self.holds)((offset, len)) {
                let begun = |reads: &Vec<Read>| reads.iter().any(|&read| (self.until)(read));
                self.reads.subscribe().wait_for(begun).await.expect("the source is open");
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                let mut by_then = self.by_then.lock().unwrap();
                if by_then.0.is_empty() {
                    *by_then = (self.reads.borrow().clone(), self.ledger.past());
                }
            }
            self.inner.read_range(offset, len).await
        })
    }
    fn extent(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<pgdt_io::Extent>> + Send + '_>,
    > {
        self.inner.extent()
    }
    fn partitions(
        &self,
        range: std::ops::Range<u64>,
        chunk: usize,
        budget: u64,
    ) -> pgdt_io::Partitioning {
        let advice = self.inner.partitions(range.clone(), chunk, budget);
        let Some(parcels) = &self.parcels else { return advice };
        let inside = |start: &u64| *start > range.start && *start < range.end;
        let starts = parcels.iter().copied().filter(inside).collect();
        advice.reading(PartitionRead::Whole { starts })
    }
}

/// A block of 200 rows of four bytes, written under `dir`: its file, its
/// path and where its pieces begin, 64 bytes apart ([`scheduled`]).
fn even_rows(dir: &std::path::Path) -> (Vec<u8>, std::path::PathBuf, impl Fn(u64) -> u64 + use<>) {
    let header = "COPY public.t (a) FROM stdin;\n";
    let mut file = header.to_owned();
    (100..300).for_each(|i| file.push_str(&format!("{i}\n")));
    file.push_str("\\.\n");
    let path = dir.join("even.sql");
    std::fs::write(&path, &file).unwrap();
    let data_offset = header.len() as u64;
    (file.into_bytes(), path, move |piece| data_offset + 64 * piece)
}

/// `source`'s one block split among `jobs` readers, closed as `file`'s serial
/// scan closes it, inside a minute, its end stated by nothing.
async fn closed_as_serial(source: &Arc<Holding>, file: &[u8], jobs: usize) {
    closed_ending(source, file, jobs, None).await;
}

/// [`closed_as_serial`], the block's end stated as `end`.
async fn closed_ending(source: &Arc<Holding>, file: &[u8], jobs: usize, end: Option<u64>) {
    let block = &reference(file)[0];
    let options = scheduled(&source.inner, jobs);
    let (cancel, owned) = (CancellationToken::new(), source.owned());
    let ctx = reads(&owned, &options, &source.ledger, &cancel, file.len() as u64);
    let (header, data_offset) = (Position::in_file(block.header_offset), block.data_offset);
    let mut recorder = recorder(block.columns, data_offset);
    let region = Region {
        table: "public.t",
        header,
        data_offset,
        end,
        recorder: &mut recorder,
        scanning: None,
    };
    let split = scan_region(&ctx, region, || false);
    let got = tokio::time::timeout(std::time::Duration::from_secs(60), split).await;
    let got = got.expect("no piece waits for one the leader has yet to cut").unwrap();
    assert_eq!(got.scan, closed(block.interior.end.clone()));
    assert_eq!(source.ledger.past(), 0, "none is out past the count once it is read");
}

/// **A piece is cut as the one before the others is folded, and nothing
/// drains** (`docs/design/decisions.md`, "D52"): with two readers, both out once
/// the first piece is folded ("D341"), the third piece's second read waits for
/// the fourth piece's to begin, which a leader folding the two before it cuts
/// another never lets it.
#[tokio::test]
async fn a_piece_is_cut_while_another_still_reads() {
    let dir = tempfile::tempdir().unwrap();
    let (file, path, piece) = even_rows(dir.path());
    // The second piece's tail read begins where the third does, so what is
    // held is the third's next read.
    let third = piece(2) + 8..piece(3);
    let fourth = piece(3) + 8;
    let source =
        Holding::new(&path, move |(at, _)| third.contains(&at), move |(at, _)| at >= fourth);
    closed_as_serial(&Arc::new(source), &file, 2).await;
}

/// **No more pieces of a plain file are out than the width, read or not**
/// (`docs/design/decisions.md`, "D52"): the third piece, out as the width of
/// three is reached, held until the fifth has read past its limit, and a moment
/// more, the leader has cut no sixth, whose first read would begin where that
/// one did.
#[tokio::test]
async fn a_piece_not_folded_holds_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let (file, path, piece) = even_rows(dir.path());
    // Its second read, the second piece's last beginning where its first does.
    let (third, sixth) = (piece(2) + 8, piece(5));
    let source =
        Arc::new(Holding::new(&path, move |(at, _)| at == third, move |(at, _)| at >= sixth));
    closed_as_serial(&source, &file, 3).await;
    let past = source.begun(|(at, _)| at >= sixth);
    assert_eq!(past, [(sixth, 8)], "the fifth piece's last read, and no sixth piece's");
    assert_eq!(source.past(), 0, "none is out past the count");
}

/// **A piece waiting on its neighbour's parcel for its last line leaves its
/// reader free** (`docs/design/decisions.md`, "D340"): over a file read as a
/// compressed one is, two readers wide once its first piece is folded, the third
/// piece's parcel held as a decode running, which the second piece's last read
/// waits on too, the fourth piece is cut meanwhile; and no fifth, two pieces then
/// reading rows of their own, the fourth held as well.
#[tokio::test]
async fn a_piece_waiting_on_its_neighbours_parcel_frees_its_reader() {
    let dir = tempfile::tempdir().unwrap();
    let (file, path, piece) = even_rows(dir.path());
    let (third, fourth) = (piece(2), piece(3));
    let source = Holding::new(
        &path,
        move |(at, _)| at == third || at == fourth,
        move |read| read == (fourth, 64),
    );
    let source = Arc::new(source.in_parcels((1..13).map(&piece).collect()));
    closed_as_serial(&source, &file, 2).await;
    let begun = source.reads.borrow().clone();
    let at = |read: Read| begun.iter().position(|&begun| begun == read).expect("begun");
    // Each piece's own rows are one read, to its limit and not past it.
    assert!((0..12).all(|cut| begun.contains(&(piece(cut), 64))), "{begun:?}");
    assert!(at((third, 8)) < at((fourth, 64)), "the fourth is cut once the second's are read");
    let past = source.begun(|(at, _)| at > fourth);
    assert_eq!(past, [], "two pieces read rows of their own, and no fifth is cut");
    assert_eq!(source.past(), 1, "the ledger is told of the piece past the width");
}

/// A run of 32-byte statements behind a header of 64, written under `dir`, the
/// one after `false_at` of them holding a line that restates it in a value: the
/// file and its path. Its first piece reads on to the statement past its limit,
/// where the second is cut from, 96 bytes past it, and the rest 64 apart
/// ([`scheduled`]).
fn even_statements(dir: &std::path::Path, false_at: Option<usize>) -> (String, std::path::PathBuf) {
    let mut file = format!("{:<62}\n\n", "SET standard_conforming_strings = on;");
    for i in 0..32 {
        file.push_str(&match false_at.map(|at| i as isize - at as isize) {
            Some(0) => format!("INSERT INTO t.t VALUES ({}, 'ab\n", i + 10),
            Some(2) => format!("{}');\n", "c".repeat(28)),
            _ => format!("INSERT INTO t.t VALUES ({}, 0);\n", i + 10),
        });
    }
    file.push_str("\n\n--\n-- end\n--\n\n");
    let path = dir.join("run.sql");
    std::fs::write(&path, &file).unwrap();
    (file, path)
}

/// `source`'s one run split among two readers, `path` its file: its rows and
/// its end, inside a minute.
async fn run_closed(source: &Arc<Holding>, path: &std::path::Path, size: u64) -> (u64, u64) {
    let options = scheduled(&source.inner, 2);
    let (cancel, owned) = (CancellationToken::new(), source.owned());
    let ctx = reads(&owned, &options, &source.ledger, &cancel, size);
    let counter: Arc<dyn FieldCount> =
        Arc::new(ScannedOn { tested: vec![(0, Kept::Whole)], threads: Default::default() });
    let (start, entry, _) = opened_run(path, size, Arc::clone(&counter));
    assert_eq!(start.offset, 64);
    let opening: crate::open::Opening =
        Arc::new(move |header: &BlockHeader, (offset, line)| crate::open::OpenBlock {
            recorder: Recorder::new(offset, line)
                .with_census(header.columns.len(), Arc::clone(&counter)),
            streams: true,
            offers_interior: true,
        });
    let run = crate::open::OpenRun::new(&start, &Position::in_file(0));
    let thread = ReaderThread::new(ctx.source, "a test's leader");
    let (arrangement, _) = arrange(&ctx, start.offset).await.unwrap();
    let region = run::RunRegion {
        start: &start,
        end: None,
        entry,
        run,
        opening,
        thread: &thread,
        scanning: None,
    };
    let arrangement = arrangement.expect("a run to cut");
    let scan = run::scan_run(&ctx, &arrangement, region);
    let scan = tokio::time::timeout(std::time::Duration::from_secs(60), scan).await;
    let scan = scan.expect("no piece waits for one the leader has yet to cut").unwrap();
    let run::RunScan::Closed(end, _) = scan else { panic!("not cancelled") };
    assert_eq!(source.ledger.past(), 0, "none is out past the count once it is read");
    (end.row_count, end.end_offset)
}

/// Where the pieces of [`even_statements`]' run after its first are cut.
const fn cut_at(piece: u64) -> u64 {
    96 + 64 * piece
}

/// **A run's piece waiting so leaves its reader free too**: over a file read as a
/// compressed one is, two readers wide once its first piece, read alone, is
/// folded. The third piece's parcel is held, which the second piece's last line
/// is in, and the fourth piece is cut meanwhile, and no fifth.
#[tokio::test]
async fn a_run_s_piece_waiting_on_its_neighbours_parcel_frees_its_reader() {
    let dir = tempfile::tempdir().unwrap();
    let (file, path) = even_statements(dir.path(), None);
    let (third, fourth) = (cut_at(2), cut_at(3));
    let source = Holding::new(
        &path,
        move |(at, _)| at == third || at == fourth,
        move |(at, _)| at == fourth,
    );
    let source = Arc::new(source.in_parcels((1..16).map(cut_at).collect()));
    assert_eq!(run_closed(&source, &path, file.len() as u64).await, (32, 64 + 32 * 32));
    let begun = source.reads.borrow().clone();
    let at = |at: u64| begun.iter().position(|&(begun, _)| begun == at).expect("begun");
    assert!(at(third) < at(fourth), "the fourth is cut once the second's own are read");
    // None of its own reads crosses a piece's end.
    assert!(begun.iter().all(|(at, len)| (at - 32) % 64 + *len as u64 <= 64), "{begun:?}");
    assert_eq!(source.begun(|(at, _)| at > fourth), [], "no fifth is cut");
    assert_eq!(source.past(), 1, "the ledger is told of the piece past the width");
}

/// **A run's piece read again waits for a reader where it is out past the
/// width** (`docs/design/decisions.md`, "D199"): the third piece's cut line lies
/// inside a value, so its guess is refuted with the fourth and fifth out, each
/// held in rows of its own. It is not read again beside those two, and is once
/// one of them frees its reader.
#[tokio::test]
async fn a_run_s_refuted_piece_waits_for_a_reader() {
    let dir = tempfile::tempdir().unwrap();
    // The value opens where the third piece's range does, and restates the run
    // where its second statement would begin.
    let (file, path) = even_statements(dir.path(), Some(5));
    let own = [cut_at(3) + 40, cut_at(4) + 40];
    let source = Holding::new(&path, move |(at, _)| own.contains(&at), move |(at, _)| at == own[1]);
    let source = Arc::new(source.in_parcels((1..16).map(cut_at).collect()));
    assert_eq!(run_closed(&source, &path, file.len() as u64).await, (30, 64 + 32 * 32));
    // By the second piece, whose tuple it is in, by the third's guess and,
    // once a reader is free, by the third read again.
    let within = cut_at(2) + 56;
    assert_eq!(source.begun(|(at, _)| at == within).len(), 2, "not beside the two held");
    let read = source.reads.borrow().iter().filter(|(at, _)| *at == within).count();
    assert_eq!(read, 3, "read again");
}

/// **A piece reads its own rows a parcel at a time**, however many it covers and
/// however short a chunk is, so it holds the parcel it is in until it is through
/// it, and its last line alone by a chunk (`docs/design/decisions.md`, "D325").
/// None crosses its limit, where it would wait on its neighbour's parcel with
/// rows of its own unscanned, and hold the reader it should free ("D340").
#[tokio::test]
async fn a_piece_reads_its_own_rows_a_parcel_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let (file, path, piece) = even_rows(dir.path());
    // Four parcels a piece of 64 bytes, the last cut short by the next piece.
    let parcels: Vec<u64> = (0..12).flat_map(|n| [0, 20, 37, 60].map(|at| piece(n) + at)).collect();
    let source = Arc::new(Holding::new(&path, |_| false, |_| true).in_parcels(parcels));
    closed_as_serial(&source, &file, 2).await;
    let begun = source.reads.borrow().clone();
    for n in 0..11 {
        let mut own: Vec<Read> =
            begun.iter().copied().filter(|(at, _)| (piece(n)..piece(n + 1)).contains(at)).collect();
        own.sort_unstable();
        let at = |at: u64, len: usize| (piece(n) + at, len);
        // The piece before reads its last line where this one begins.
        let tail = (n > 0).then_some(at(0, 8));
        let reads = [at(0, 20), at(20, 17), at(37, 23), at(60, 4)];
        assert_eq!(own, tail.into_iter().chain(reads).collect::<Vec<_>>(), "piece {n}");
    }
}

/// **One piece at most is out past the width, however many have only their
/// last line left** (`docs/design/decisions.md`, "D340"): two readers wide once
/// the first piece is folded, each later piece's last read held but its own
/// rows' not, three pieces read their own rows and wait, and no fourth is cut.
#[tokio::test]
async fn one_piece_is_out_past_the_width_at_most() {
    let dir = tempfile::tempdir().unwrap();
    let (file, path, piece) = even_rows(dir.path());
    let (second, fifth) = (piece(1), piece(4));
    // The last reads of the three after the first, each a chunk where the next
    // piece begins.
    let last = move |(at, len): Read| len == 8 && at > second && at <= fifth;
    let source = Holding::new(&path, last, move |read| read == (fifth, 8));
    let source = Arc::new(source.in_parcels((1..13).map(&piece).collect()));
    closed_as_serial(&source, &file, 2).await;
    let own = source.begun(|(_, len)| len == 64);
    let read = [0, 1, 2, 3].map(|cut| (piece(cut), 64));
    assert_eq!(own, read, "the folded one's, the three waiting ones' and no other's");
}

/// **A block is entered one piece wide, and the piece out past that is out past
/// no count** (`docs/design/decisions.md`, "D341", "D340"): over a file read as a
/// compressed one is, at four readers, the first piece's last read held, the
/// second piece is cut once the first's own rows are read, and no third; the
/// ledger, its count four, is told of none.
#[tokio::test]
async fn a_block_is_entered_one_piece_wide() {
    let dir = tempfile::tempdir().unwrap();
    let (file, path, piece) = even_rows(dir.path());
    let second = piece(1);
    let source =
        Holding::new(&path, move |read| read == (second, 8), move |read| read == (second, 64));
    let source = Arc::new(source.in_parcels((1..13).map(&piece).collect()));
    closed_as_serial(&source, &file, 4).await;
    let own = source.begun(|(_, len)| len == 64);
    assert_eq!(own, [(piece(0), 64), (second, 64)], "the first piece's rows and the second's");
    assert_eq!(source.past(), 0, "two pieces are out, of a count of four");
}

/// **A block whose end is stated is entered at the width, and no piece of it is
/// cut past that end** (`docs/design/decisions.md`, "D341"): the first piece's
/// first read is held until the fourth's, which one entered a piece wide never
/// cuts; and no read begins past the block, where one whose end nothing states
/// reads on. Over parcels none runs past it either, a piece's reads ending at
/// its limit.
#[tokio::test]
async fn a_block_whose_end_is_stated_is_entered_at_the_width_and_cut_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let (mut file, path, piece) = even_rows(dir.path());
    let end = file.len() as u64;
    file.extend_from_slice("SELECT 1;\n".repeat(80).as_bytes());
    std::fs::write(&path, &file).unwrap();
    let (first, fourth) = (piece(0), piece(3));
    for whole in [false, true] {
        let source = Holding::new(&path, move |(at, _)| at == first, move |(at, _)| at == fourth);
        let source = match whole {
            true => source.in_parcels((1..24).map(&piece).collect()),
            false => source,
        };
        let source = Arc::new(source);
        closed_ending(&source, &file, 4, Some(end)).await;
        let past = |&(at, len): &Read| at >= end || (whole && at + len as u64 > end);
        let read = source.reads.borrow().clone();
        assert!(!read.iter().any(past), "in parcels {whole}: {read:?}, past {end}");
        // Over parcels one may wait for its neighbour's, its reader freed (D340).
        assert!(source.past() <= usize::from(whole), "in parcels {whole}");
    }
    let unstated = Arc::new(Holding::new(&path, |_| false, |_| true));
    closed_ending(&unstated, &file, 4, None).await;
    assert!(unstated.reads.borrow().iter().any(|&(at, _)| at >= end), "a piece cut past it");
}

/// **A block whose end the caller holds is left to it, no byte read**
/// (`docs/design/decisions.md`, "D341"), what the arrangement delivers said all
/// the same; and it is asked only of a block that would be cut, so one reader
/// looks for no end.
#[tokio::test]
async fn a_block_whose_end_is_in_hand_is_left_to_the_serial_scanner() {
    let dir = tempfile::tempdir().unwrap();
    let (file, path, piece) = even_rows(dir.path());
    let source = Arc::new(Holding::new(&path, |_| false, |_| true));
    let (cancel, owned) = (CancellationToken::new(), source.owned());
    for (jobs, budget, asked, delivered) in [(1, 1 << 20, false, None), (4, 16, true, Some(2))] {
        let parallelism = Parallelism::workers(jobs, budget);
        let options = ScanOptions { parallelism, ..scheduled(&source.inner, jobs) };
        let ctx = reads(&owned, &options, &source.ledger, &cancel, file.len() as u64);
        let (header, data_offset, mut was_asked) = (Position::in_file(0), piece(0), false);
        let recorder = &mut recorder(Some(1), data_offset);
        let region =
            Region { table: "public.t", header, data_offset, end: None, recorder, scanning: None };
        let keeps = || {
            was_asked = true;
            true
        };
        let got = scan_region(&ctx, region, keeps).await.unwrap();
        assert_eq!(got.scan, RegionScan::Declined, "{jobs} jobs");
        assert_eq!(got.report.shortfall.map(|short| short.delivered), delivered, "{jobs} jobs");
        assert_eq!(was_asked, asked, "{jobs} jobs");
    }
    assert_eq!(*source.reads.borrow(), []);
}
