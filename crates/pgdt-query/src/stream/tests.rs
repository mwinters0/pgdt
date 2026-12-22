use super::replay::plan::{PlannedReplay, plan_replay};
use super::replay::segment::{Segment, SegmentEntry, on_checkpoints};
use super::resume::query_fingerprint;
use super::*;
use crate::options::QueryOptions;
use pgdt_core::Position;
use pgdt_dump::{ReadOptions, ScanOptions};
use pgdt_io::{ByteRangeSource, Parallelism};
use pgdt_model::{Block, BlockAddress, BlockRecord, Finding, Severity, TableName};
use std::sync::Arc;

/// **The count note says whether an allowance raises its budget**, which it
/// does for a source recommending a per-reader cost — a plain file's chunk,
/// a replay's batch span beside it — and does not for one recommending none,
/// left on `pgdt_io::DEFAULT_MEMORY_BUDGET` however large an allowance is
/// stated (`docs/design/decisions.md`, "D83", "D84"). Both arms are
/// checked, the span-carrying one and the bare, and the second half is the
/// premise itself — without it the first half is a string asserting its own
/// wording.
#[test]
fn the_count_note_says_whether_an_allowance_raises_its_budget() {
    for span in [Some(1 << 20), None] {
        for (raises, clause) in [(true, "which a larger allowance raises"), (false, "not raise")] {
            let note =
                PlanNote::parallelism_budget_limited(8, 2, 8 << 20, span, 64 << 20, raises, true);
            let message = note.message();
            assert!(message.contains("a smaller read chunk"), "{message}");
            assert!(message.contains(clause), "{message}");
        }
    }

    // Twice the allowance is the same budget where the source recommends
    // nothing, and a larger one where it recommends a reader's chunk and its
    // batch's span.
    let budget = |bytes, memory, span| {
        let request = pgdt_io::ArrangementRequest {
            span,
            ..pgdt_io::ArrangementRequest::recommended(8, memory)
        };
        pgdt_io::Arrangement::resolve(&pgdt_io::Allowance::Stated(bytes), request)
            .unwrap()
            .parallelism()
            .memory_bytes()
    };
    let none = pgdt_io::BatchSpan::default();
    assert_eq!(budget(2 << 30, None, none), Some(pgdt_io::DEFAULT_MEMORY_BUDGET));
    assert_eq!(budget(4 << 30, None, none), budget(2 << 30, None, none));
    let chunk = Some(pgdt_io::WorkerMemory::per_worker(1 << 20));
    let span = pgdt_io::BatchSpan::new(1 << 20, 64 << 20);
    assert!(budget(768 << 20, chunk, span) < budget(4 << 30, chunk, span));
}

/// **[`PlanNote::budget_bytes`] answers for exactly the notes whose
/// sentence quotes a budget**, which is what a caller appends its
/// provenance clause to (`docs/design/decisions.md`, "D64"). Asserted
/// against the message rather than against a second list of kinds: a note
/// added later that names a budget and forgets the accessor fails here,
/// where a list would agree with itself.
#[test]
fn a_note_quoting_a_budget_is_the_one_that_reports_it() {
    let memory_bytes = 64 << 20;
    let notes = [
        PlanNote::compressed_parcel_path_declined("xz", 9, 1 << 20, 2 << 20, memory_bytes, true),
        PlanNote::compressed_parcel_path_declined("gzip", 9, 1 << 20, 2 << 20, memory_bytes, true),
        PlanNote::compressed_first_pass("gzip"),
        PlanNote::allocation_below_floor(8 << 20, memory_bytes, false, true),
        PlanNote::batch_span_narrowed(64 << 20, 1 << 20, 7, memory_bytes, false, true),
        PlanNote::parallelism_budget_limited(
            8,
            7,
            8 << 20,
            Some(1 << 20),
            memory_bytes,
            false,
            true,
        ),
        PlanNote {
            kind: PlanNoteKind::StatisticsPruned {
                skipped_groups: 1,
                groups: 2,
                skipped_bytes: 3,
                bytes: 4,
            },
            levers: Vec::new(),
        },
    ];
    for note in notes {
        let quoted = note.message().contains(&format!("memory budget of {memory_bytes} byte(s)"));
        assert_eq!(note.budget_bytes().is_some(), quoted, "{}", note.message());
        assert!(note.budget_bytes().is_none_or(|bytes| bytes == memory_bytes));
    }
}

/// **A budget's note is a `Warning` exactly where it declined something
/// asked of it**: a skip, a narrowed span and a first pass are `Info`, as
/// `pgdt` has always printed a skip and a span `note:`. A sink recovers the note itself.
#[test]
fn a_plan_note_warns_where_the_budget_declined_what_was_asked() {
    let memory_bytes = 64 << 20;
    let cases = [
        (
            PlanNote::compressed_parcel_path_declined("gzip", 9, 1, 2, memory_bytes, true),
            Severity::Warning,
        ),
        (PlanNote::compressed_first_pass("gzip"), Severity::Info),
        (PlanNote::allocation_below_floor(8 << 20, memory_bytes, false, true), Severity::Warning),
        (
            PlanNote::parallelism_budget_limited(8, 7, 1, None, memory_bytes, false, true),
            Severity::Warning,
        ),
        (
            PlanNote::batch_span_narrowed(64 << 20, 1 << 20, 7, memory_bytes, false, true),
            Severity::Info,
        ),
        (
            PlanNote {
                kind: PlanNoteKind::StatisticsPruned {
                    skipped_groups: 1,
                    groups: 2,
                    skipped_bytes: 3,
                    bytes: 4,
                },
                levers: Vec::new(),
            },
            Severity::Info,
        ),
    ];
    for (note, severity) in cases {
        let finding: &dyn Finding = &note;
        assert_eq!(finding.severity(), severity, "{}", finding.message());
        assert_eq!(finding.as_any().downcast_ref::<PlanNote>(), Some(&note));
    }
}

/// **A compressed source's notes speak its container's words**: an `.xz`
/// file's blocks, a gzip file's pallets between checkpoints — the `.xz`
/// sentence the manual quotes left as it is.
#[test]
fn a_compressed_note_names_its_container_and_its_pallet() {
    let xz = PlanNote::compressed_parcel_path_declined("xz", 9, 1, 2, 3, true).message();
    assert!(xz.starts_with("this .xz source has 9 block(s) to seek by"), "{xz}");
    assert!(xz.ends_with("to read it a block at a time"), "{xz}");
    let gzip = PlanNote::compressed_parcel_path_declined("gzip", 9, 1, 2, 3, true).message();
    assert!(gzip.starts_with("this gzip source has 9 pallet(s) to seek by"), "{gzip}");
    assert!(gzip.contains("from its pallet's start") && !gzip.contains("block"), "{gzip}");
    let pass = PlanNote::compressed_first_pass("gzip");
    assert!(pass.message().starts_with("this gzip source has no complete index yet"));
    assert!(pass.levers.is_empty() && pass.budget_bytes().is_none());
}

/// A resumed stream keeps a segment while it owns a row at or past the
/// pause — the row starting exactly at its limit included — and enters
/// one begun before the pause on the LF ending the paused row.
#[test]
fn a_segment_resumes_from_the_row_its_pause_left() {
    let block = Block {
        syntax: pgdt_model::RowSyntax::Copy,
        header: pgdt_core::parse_copy_header(b"COPY public.t (id) FROM stdin;").unwrap(),
        partition_root: None,
        address: BlockAddress {
            entry: None,
            header_offset: 10,
            line: pgdt_model::FileLine::FIRST,
            data_offset: 40,
            terminator_offset: 400,
            end_offset: 403,
        },
        record: Arc::new(BlockRecord {
            census: Some(pgdt_model::BlockCensus::default()),
            ..BlockRecord::default()
        }),
    };
    let whole = Segment::over(&block, 39..403);
    assert_eq!((whole.start, whole.entry), (10, SegmentEntry::Header));
    let run = Segment::over(&block, 99..199);
    assert_eq!((run.start, run.entry), (99, SegmentEntry::Interior));
    let at = |segment: &Segment, offset| {
        segment
            .clone()
            .resumed_at(&block, &Position::in_file(offset))
            .map(|s| (s.start, s.limit, s.entry))
    };

    assert_eq!(at(&run, 0), Some((99, 199, SegmentEntry::Interior)));
    assert_eq!(at(&run, 60), Some((99, 199, SegmentEntry::Interior)));
    assert_eq!(at(&run, 100), Some((99, 199, SegmentEntry::Interior)));
    assert_eq!(at(&run, 150), Some((149, 199, SegmentEntry::Interior)));
    assert_eq!(at(&run, 199), Some((198, 199, SegmentEntry::Interior)));
    assert_eq!(at(&run, 200), None);
    assert_eq!(at(&whole, 10), Some((10, 403, SegmentEntry::Header)));
    assert_eq!(at(&whole, 120), Some((119, 403, SegmentEntry::Interior)));
}

/// **A `COPY` block with no header line is entered at its first row**, its
/// entry's first byte, wherever a block with one is entered at its header: a
/// search from that byte, which finds the second row where the first is an
/// empty line, is told from it by how the piece is entered.
#[test]
fn a_block_in_an_entry_is_entered_at_its_first_row() {
    let name = pgdt_core::EntryName {
        place: 3,
        dump_id: 7,
        kind: "TABLE DATA".into(),
        table: Some("public.t".into()),
    };
    let entry = Arc::new(name);
    let block = Block {
        syntax: pgdt_model::RowSyntax::Copy,
        partition_root: None,
        header: pgdt_core::BlockHeader {
            schema: Some("public".into()),
            table: "t".into(),
            columns: vec!["a".into()],
        },
        address: BlockAddress {
            entry: Some(Arc::clone(&entry)),
            header_offset: 0,
            line: pgdt_model::FileLine::FIRST,
            data_offset: 0,
            terminator_offset: 400,
            end_offset: 403,
        },
        record: Arc::new(BlockRecord::default()),
    };
    let whole = Segment::over(&block, 0..403);
    assert_eq!((whole.start, whole.entry), (0, SegmentEntry::FirstRow));
    let run = Segment::over(&block, 99..199);
    assert_eq!((run.start, run.entry), (99, SegmentEntry::Interior));
    let at = |offset| {
        let at = Position::in_entry(Arc::clone(&entry), offset);
        whole.clone().resumed_at(&block, &at).map(|s| (s.start, s.limit, s.entry))
    };
    assert_eq!(at(0), Some((0, 403, SegmentEntry::FirstRow)));
    assert_eq!(at(1), Some((0, 403, SegmentEntry::Interior)));
    assert_eq!(at(120), Some((119, 403, SegmentEntry::Interior)));
    assert_eq!(at(404), None);
    let rest = whole.rest_from(0, &[]);
    assert_eq!((rest.start, rest.limit, rest.entry), (0, 403, SegmentEntry::Interior));
}

/// **An `INSERT` run's piece is entered at its first statement or at the
/// last checkpoint before the first tuple it owns** — the tuples in
/// `(start, limit]`, or from the run's first where it starts at or before
/// the run's data — and a cut's inner bounds move on to just before a
/// checkpoint (`docs/design/decisions.md`, "D185").
#[test]
fn a_run_s_piece_is_entered_at_a_checkpoint() {
    let checkpoint = |offset: u64| pgdt_model::RunCheckpoint {
        offset,
        lines: offset / 10,
        row: offset / 50,
        statement: offset - 20,
        head: 20,
        place: 0,
    };
    let (early, late) = (checkpoint(200), checkpoint(500));
    let block = Block {
        syntax: pgdt_model::RowSyntax::Insert { strings: pgdt_model::StandardStrings::On },
        header: pgdt_core::parse_copy_header(b"COPY public.t (id) FROM stdin;").unwrap(),
        partition_root: None,
        address: BlockAddress {
            entry: None,
            header_offset: 100,
            line: pgdt_model::FileLine::FIRST,
            data_offset: 100,
            terminator_offset: 1000,
            end_offset: 1000,
        },
        record: Arc::new(BlockRecord { checkpoints: vec![early, late], ..BlockRecord::default() }),
    };
    let entered = |run: std::ops::Range<u64>| {
        let segment = Segment::over(&block, run);
        (segment.start, segment.entry)
    };
    assert_eq!(entered(99..1000), (100, SegmentEntry::Header));
    assert_eq!(entered(100..1000), (100, SegmentEntry::Header));
    assert_eq!(entered(150..1000), (150, SegmentEntry::Header));
    assert_eq!(entered(299..599), (299, SegmentEntry::Checkpoint(early)));
    assert_eq!(entered(450..599), (450, SegmentEntry::Checkpoint(early)));
    assert_eq!(entered(599..1000), (599, SegmentEntry::Checkpoint(late)));

    let whole = Segment::over(&block, 100..1000);
    assert!(whole.owns(100) && whole.owns(1000) && !whole.owns(1001));
    let piece = Segment::over(&block, 299..599);
    assert!(!piece.owns(299) && piece.owns(300) && piece.owns(599) && !piece.owns(600));
    let resumed = |offset| {
        let segment = whole.clone().resumed_at(&block, &Position::in_file(offset));
        segment.map(|s| (s.start, s.entry))
    };
    assert_eq!(resumed(0), Some((100, SegmentEntry::Header)));
    assert_eq!(resumed(101), Some((100, SegmentEntry::Header)));
    assert_eq!(resumed(250), Some((249, SegmentEntry::Header)));
    assert_eq!(resumed(650), Some((649, SegmentEntry::Checkpoint(late))));
    assert_eq!(resumed(1001), None);
    let rest = whole.rest_from(599, &block.record.checkpoints);
    assert_eq!((rest.start, rest.limit, rest.entry), (599, 1000, SegmentEntry::Checkpoint(late)));

    let pieces = vec![100..400, 400..700, 700..1000];
    assert_eq!(on_checkpoints(&block, pieces), vec![100..599, 599..1000]);
    let pieces = vec![100..250, 250..290, 290..1000];
    assert_eq!(on_checkpoints(&block, pieces), vec![100..299, 299..1000]);
}

/// A sub-stream's resume token is stamped with the partition it came out
/// of, so "resuming a partition is unsupported" is an error rather than a
/// silent superset of the rows that partition had left.
#[test]
fn a_partitions_fingerprint_differs_from_the_whole_streams() {
    let options = QueryOptions::default();
    let table = TableName { database: None, schema: Some("public".into()), table: "t".into() };
    let whole = query_fingerprint(&table, &options, None);
    let first = query_fingerprint(&table, &options, Some((0, 4)));
    let second = query_fingerprint(&table, &options, Some((1, 4)));
    let of_two = query_fingerprint(&table, &options, Some((0, 2)));
    assert_ne!(whole, first);
    assert_ne!(first, second);
    assert_ne!(first, of_two);
}

/// One table in two blocks naming its columns in different orders.
pub(super) fn two_blocks(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("two_blocks.sql");
    std::fs::write(
        &path,
        "COPY public.t (a, b) FROM stdin;\n1\tx\n2\t\\N\n\\.\n\n\
             COPY public.t (b, a) FROM stdin;\ny\t3\n\\.\n",
    )
    .unwrap();
    path
}

/// **A replay's plan and segments keep no block's record**: once they exist,
/// the matched blocks the map handed over are the only holders of each
/// block's record and so of its statistics, so dropping them frees the
/// statistics before a row is read, on the partitioned path and the serial
/// resume alike.
#[tokio::test]
async fn a_replay_holds_no_block_s_statistics() {
    use pgdt_io::LocalFileSource;
    use pgdt_model::{BlockStatistics, GroupSizing};

    let dir = tempfile::tempdir().unwrap();
    let source: Arc<dyn ByteRangeSource> =
        Arc::new(LocalFileSource::open(two_blocks(dir.path())).unwrap());
    let query_options = QueryOptions::default();
    let parallelism = Parallelism::workers(4, pgdt_io::DEFAULT_MEMORY_BUDGET);
    let index = pgdt_fixtures::build_index(source.as_ref(), &ScanOptions::default()).await.unwrap();
    let mut matches: Vec<Block> = index.blocks().cloned().collect();
    assert_eq!(matches.len(), 2);
    for block in &mut matches {
        Arc::make_mut(&mut block.record).statistics = Some(Arc::new(BlockStatistics {
            group_size: 1 << 20,
            sizing: GroupSizing::Stated,
            groups: Vec::new(),
            columns: vec![None; block.header.columns.len()],
        }));
    }
    let held: Vec<_> = matches.iter().map(|block| Arc::clone(&block.record)).collect();

    let PlannedReplay { plan, groups, .. } = plan_replay(
        (&source, &pgdt_io::Holdings::new()),
        None,
        None,
        &matches[0].header.qualified_name(),
        &matches,
        index.metadata.clone(),
        ReadOptions::default(),
        query_options,
        parallelism,
    )
    .unwrap();
    let serial: Vec<Segment> = matches.iter().flat_map(|block| plan.segments(block)).collect();
    drop(matches);
    for record in &held {
        assert_eq!(Arc::strong_count(record), 1, "only the test's own copy remains");
        let statistics = record.statistics.as_ref().unwrap();
        assert_eq!(Arc::strong_count(statistics), 1, "held through the record alone");
    }
    drop((plan, groups, serial));
}
