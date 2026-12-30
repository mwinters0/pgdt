use std::collections::BTreeMap;
use std::pin::Pin;
use std::sync::Arc;

use bytes::Bytes;
use pgdt_core::Result;
use pgdt_io::SCAN_CHUNK_DEFAULT_SIZE_BYTES;
use pgdt_io::internal::worker_count;
use pgdt_io::{BatchSpan, ByteRangeSource, Parallelism, WorkerMemory};
use pgdt_model::{Block, BlockAddress, BlockRecord, Finding};

use super::{BlockSources, distribute, plan_partitions};
use crate::stream::replay::segment::{Segment, SegmentEntry};
use crate::stream::tests::two_blocks;
use crate::stream::{PlanLever, PlanNoteKind};

/// The span [`plan_partitions`] charges a sub-stream stated at `stated`,
/// read in chunks of `chunk` ([`BatchSpan::derived`]).
fn derived_source_span(
    charge: WorkerMemory,
    parallelism: Parallelism,
    stated: usize,
    chunk: usize,
) -> usize {
    BatchSpan::new(chunk as u64, stated as u64).derived(charge, parallelism) as usize
}

/// **The span is spent before the count is cut, and it stops at the
/// floor** (`docs/design/decisions.md`, "D84"). Every arm of
/// [`BatchSpan::derived`], against a charge with no pool term, 8 MiB a
/// worker, the shipped 64 MiB ceiling, and
/// the shipped 1 MiB read chunk as the floor.
///
/// The exact-inversion arm is the load-bearing one: what comes back must
/// be the largest span at which the count asked for is still afforded, so
/// each case narrowing several readers' asserts the returned span *and* that
/// `worker_count` then hands out every worker (or, at the floor, how many it could).
#[test]
fn a_stated_span_is_spent_down_to_seat_the_readers_and_no_further() {
    let footprint = 8 << 20;
    let charge = WorkerMemory::per_worker(footprint);
    let stated = 64 << 20;
    let chunk = SCAN_CHUNK_DEFAULT_SIZE_BYTES;
    let derived = |parallelism: Parallelism, stated: usize| {
        derived_source_span(charge, parallelism, stated, chunk)
    };
    let seated = |parallelism: Parallelism, span: usize| {
        worker_count(parallelism, charge.plus_per_worker(span as u64))
    };

    // Nothing stated: nothing to solve against.
    assert_eq!(derived(Parallelism::default(), stated), stated);

    // One reader is narrowed as several are where its span says so, though
    // `worker_count` seats one whatever the charge: whole where the budget
    // holds it beside its span, a byte less where the budget is a byte short,
    // and on the floor where the budget leaves it nothing. Elsewhere it keeps
    // what was stated, whatever the budget (`KD220`).
    let whole = footprint + stated as u64;
    let span = BatchSpan::new(chunk as u64, stated as u64);
    let lone = |narrows, budget| {
        span.narrowing_one(narrows).derived(charge, Parallelism::workers(1, budget)) as usize
    };
    assert_eq!(lone(true, whole), stated);
    assert_eq!(lone(true, whole - 1), stated - 1);
    assert_eq!(lone(true, 0), chunk);
    for budget in [whole, whole - 1, 0] {
        assert_eq!(lone(false, budget), stated);
    }

    // A budget with room to spare leaves the ceiling in place.
    let roomy = Parallelism::workers(2, 1 << 30);
    assert_eq!(derived(roomy, stated), stated);

    // Two readers of 8 MiB inside 64 MiB leave 24 MiB apiece, and 24 MiB
    // is exactly what comes back: one byte more would seat only one.
    let two = Parallelism::workers(2, 64 << 20);
    assert_eq!(derived(two, stated), 24 << 20);
    assert_eq!(seated(two, 24 << 20), 2);
    assert_eq!(seated(two, (24 << 20) + 1), 1);

    // Four readers leave 8 MiB apiece, on the same arithmetic.
    let four = Parallelism::workers(4, 64 << 20);
    assert_eq!(derived(four, stated), 8 << 20);
    assert_eq!(seated(four, 8 << 20), 4);

    // Eight readers leave nothing, so the span stops at the floor and the
    // shortfall is the count's: 9 MiB apiece affords seven of the eight.
    let eight = Parallelism::workers(8, 64 << 20);
    assert_eq!(derived(eight, stated), chunk);
    assert_eq!(seated(eight, chunk), 7);

    // A budget under one reader's own charge cannot go below the floor
    // either — `AllocationBelowFloor` is what names that arrangement.
    let starved = Parallelism::workers(8, 1 << 20);
    assert_eq!(derived(starved, stated), chunk);

    // **It only ever moves down.** A caller stating less than the floor is
    // stating a batch size, and gets it.
    assert_eq!(derived(eight, 4096), 4096);
    assert_eq!(derived(two, chunk), chunk);
}

/// **The floor is the chunk this caller announced, not the shipped one**
/// (`docs/design/decisions.md`, "D84"): the pin is the span rounded out to
/// what the source retains, and what it retains is what the replay loop
/// asked it to read in (`pgdt_dump::ReadOptions::chunk_size_bytes`).
///
/// The shape is `--chunk-size 64k` on a source whose per-worker footprint
/// is eight of whatever chunk it was told to read, against a budget of exactly what
/// the readers asked for cost — so the room left for a span is nothing and
/// the floor is the whole answer. The two floors differ by a factor of
/// sixteen there, and what the budget then seats differs with them.
#[test]
fn the_floor_is_one_announced_read_chunk_and_a_small_one_buys_readers() {
    let chunk = 64 << 10;
    let unit = 8 * chunk as u64;
    let charge = WorkerMemory::per_worker(unit);
    let stated = 64 << 20;
    // Eight readers of `unit` inside eight units: the count is afforded at
    // no span at all, which is where the floor decides.
    let eight = Parallelism::workers(8, 8 * unit);
    let seated = |span: usize| worker_count(eight, charge.plus_per_worker(span as u64));

    let span = derived_source_span(charge, eight, stated, chunk);
    assert_eq!(span, chunk, "the floor is the announced chunk");
    assert_eq!(seated(span), 7, "which is what the budget then seats");

    // What the shipped constant would have floored at, and what it cost:
    // a span sixteen times the unit the source actually retains, and five
    // of the seven readers declined for bytes no batch pins.
    let shipped = derived_source_span(charge, eight, stated, SCAN_CHUNK_DEFAULT_SIZE_BYTES);
    assert_eq!(shipped, SCAN_CHUNK_DEFAULT_SIZE_BYTES);
    assert_eq!(seated(shipped), 2);

    // **A chunk larger than the shipped one floors above it**, the other
    // direction of the same defect: the span is rounded out to the chunk
    // whatever the chunk says, so narrowing below it buys nothing.
    let big = 4 << 20;
    let charge = WorkerMemory::per_worker(8 * big as u64);
    let eight = Parallelism::workers(8, 8 * 8 * big as u64);
    assert_eq!(derived_source_span(charge, eight, stated, big), big);
}

/// **A plan note lists only the levers that move it, for this source and
/// this budget**, and `AllocationBelowFloor`'s sentence offers the chunk
/// exactly where its levers list one. Over a plain file, whose budget a
/// larger allowance raises, its reader's cost being the chunk, and whose
/// reader the chunk sizes, the floor note has two arrangements: a zero
/// budget moved by memory alone, and one above zero by memory or the
/// chunk. The count note keeps both, and the span note both and fewer
/// sub-streams — a smaller chunk being a cheaper reader, which leaves each
/// seated sub-stream a wider batch (`docs/design/decisions.md`, "D83",
/// "D84").
#[test]
fn a_plan_note_lists_only_the_levers_that_move_it() {
    use PlanLever::{FewerSubStreams, LargerAllowance, SmallerReadChunk};
    use pgdt_io::LocalFileSource;

    let dir = tempfile::tempdir().unwrap();
    let source = pgdt_io::OwnedSource::from(LocalFileSource::open(two_blocks(dir.path())).unwrap());
    let block = Block {
        syntax: pgdt_model::RowSyntax::Copy,
        header: pgdt_core::parse_copy_header(b"COPY public.t (a, b) FROM stdin;").unwrap(),
        partition_root: None,
        address: BlockAddress {
            entry: None,
            header_offset: 0,
            line: pgdt_model::FileLine::FIRST,
            data_offset: 33,
            terminator_offset: 42,
            end_offset: 45,
        },
        record: Arc::new(BlockRecord {
            row_count: 2,
            census: Some(pgdt_model::BlockCensus::default()),
            ..BlockRecord::default()
        }),
    };
    // Nothing is read or announced: the plan prices its own chunk.
    let planned = |chunk: usize, parallelism, span| {
        let (_, notes, span, _) = plan_partitions(
            &BlockSources::new(&source, None, std::slice::from_ref(&block)).unwrap(),
            std::slice::from_ref(&block),
            &BTreeMap::new(),
            parallelism,
            span,
            chunk,
        );
        (notes, span)
    };
    let plan = |chunk, parallelism, span| planned(chunk, parallelism, span).0;
    let floor = |chunk, budget| {
        let notes = plan(chunk, Parallelism::workers(1, budget), None);
        let [note] = notes.as_slice() else { panic!("{notes:?}") };
        assert!(matches!(note.kind, PlanNoteKind::AllocationBelowFloor { .. }), "{note:?}");
        let offers_chunk = note.message().contains("a smaller read chunk");
        assert_eq!(offers_chunk, note.levers.contains(&SmallerReadChunk), "{}", note.message());
        assert!(note.message().contains("a larger memory budget"), "{}", note.message());
        note.levers.clone()
    };
    assert_eq!(floor(1 << 20, 0), vec![LargerAllowance]);
    assert_eq!(floor(1 << 20, 512 << 10), vec![LargerAllowance, SmallerReadChunk]);
    let cap = pgdt_io::DEFAULT_MEMORY_BUDGET;
    assert_eq!(floor(2 * cap as usize, cap), vec![LargerAllowance, SmallerReadChunk]);
    // A larger allowance carves this source a larger budget.
    let request = pgdt_io::ArrangementRequest {
        span: pgdt_io::BatchSpan::new(1 << 20, 64 << 20),
        ..pgdt_io::ArrangementRequest::recommended(
            48,
            source.default_worker_memory(1 << 20, pgdt_io::RowWork::Replayed),
        )
    };
    let carved = |bytes| {
        let allowance = pgdt_io::Allowance::Stated(bytes);
        pgdt_io::Arrangement::resolve(&allowance, request).unwrap().parallelism().memory_bytes()
    };
    assert!(carved(1 << 30) < carved(64 << 30));

    // Past thirty-two readers of a 1 MiB chunk the span is on its floor and
    // the count is cut too.
    let notes = plan(1 << 20, Parallelism::workers(48, cap), Some(64 << 20));
    let levers: Vec<_> = notes.iter().map(|note| (&note.kind, note.levers.clone())).collect();
    assert!(
        matches!(
            levers.as_slice(),
            [
                (PlanNoteKind::BatchSpanNarrowed { .. }, narrowed),
                (PlanNoteKind::ParallelismBudgetLimited { .. }, limited),
            ] if narrowed == &[LargerAllowance, SmallerReadChunk, FewerSubStreams]
                && limited == &[LargerAllowance, SmallerReadChunk]
        ),
        "{notes:?}"
    );

    // Four readers at the cap seat every one on a narrowed span, so the
    // span note is alone, and the chunk it offers is what widens it: each
    // reader's charge is the chunk, and the span is what the budget leaves
    // over the readers.
    let (notes, narrowed) = planned(1 << 20, Parallelism::workers(4, cap), Some(64 << 20));
    let [note] = notes.as_slice() else { panic!("{notes:?}") };
    assert!(matches!(note.kind, PlanNoteKind::BatchSpanNarrowed { .. }), "{note:?}");
    assert_eq!(note.levers, [LargerAllowance, SmallerReadChunk, FewerSubStreams]);
    assert!(note.message().contains("a smaller read chunk"), "{}", note.message());
    let (_, widened) = planned(256 << 10, Parallelism::workers(4, cap), Some(64 << 20));
    assert!(widened > narrowed, "{widened:?} against {narrowed:?}");

    // One reader the budget cannot seat beside a whole span says so too, and
    // offers no fewer.
    let notes = plan(1 << 20, Parallelism::workers(1, cap), Some(64 << 20));
    let [note] = notes.as_slice() else { panic!("{notes:?}") };
    assert!(matches!(note.kind, PlanNoteKind::BatchSpanNarrowed { .. }), "{note:?}");
    assert_eq!(note.levers, [LargerAllowance, SmallerReadChunk]);
    assert!(!note.message().contains("fewer"), "{}", note.message());
    assert!(note.message().contains("leaves it a larger batch"), "{}", note.message());
}

/// **The count note offers the chunk for the span only where the span
/// sits on the chunk floor.** Over a source taking the default advice —
/// one partition at no reader cost, `RemoteSource`'s — the chunk sizes no
/// reader, so what it can move is the span alone: a span floored on the
/// chunk lists it and the sentence names it, a span stated below the
/// chunk is charged as stated and does neither. The premise is checked
/// too: a smaller chunk lowers the first charged span and leaves the
/// second where it was.
#[test]
fn the_count_note_offers_the_chunk_only_where_the_span_sits_on_it() {
    use PlanLever::{LargerAllowance, SmallerReadChunk};
    use std::future::Future;
    struct Unadvised;
    impl pgdt_io::Ownerless for Unadvised {}
    impl pgdt_io::Identity for Unadvised {
        fn modified(
            &self,
        ) -> std::pin::Pin<
            Box<dyn Future<Output = Result<Option<std::time::SystemTime>>> + Send + '_>,
        > {
            Box::pin(async { Ok(None) })
        }
        fn stored_size(&self) -> std::pin::Pin<Box<dyn Future<Output = Result<u64>> + Send + '_>> {
            let len = 45;
            Box::pin(async move { Ok(len) })
        }
    }
    impl ByteRangeSource for Unadvised {
        fn read_range(
            &self,
            _offset: u64,
            _len: usize,
        ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
            Box::pin(async { Ok(Bytes::new()) })
        }
        fn extent(&self) -> Pin<Box<dyn Future<Output = Result<pgdt_io::Extent>> + Send + '_>> {
            Box::pin(async { Ok(pgdt_io::Extent::Exact(45)) })
        }
    }
    let block = Block {
        syntax: pgdt_model::RowSyntax::Copy,
        header: pgdt_core::parse_copy_header(b"COPY public.t (a, b) FROM stdin;").unwrap(),
        partition_root: None,
        address: BlockAddress {
            entry: None,
            header_offset: 0,
            line: pgdt_model::FileLine::FIRST,
            data_offset: 33,
            terminator_offset: 42,
            end_offset: 45,
        },
        record: Arc::new(BlockRecord {
            row_count: 2,
            census: Some(pgdt_model::BlockCensus::default()),
            ..BlockRecord::default()
        }),
    };
    let chunk = 1 << 20;
    let unadvised = pgdt_io::OwnedSource::ownerless(Arc::new(Unadvised));
    let plan = |chunk: usize, budget: u64, span: usize| {
        plan_partitions(
            &BlockSources::new(&unadvised, None, std::slice::from_ref(&block)).unwrap(),
            std::slice::from_ref(&block),
            &BTreeMap::new(),
            Parallelism::workers(8, budget),
            Some(span),
            chunk,
        )
    };
    let limited = |chunk: usize, budget: u64, span: usize| {
        let (_, notes, charged, _) = plan(chunk, budget, span);
        let note = notes
            .into_iter()
            .find(|note| matches!(note.kind, PlanNoteKind::ParallelismBudgetLimited { .. }))
            .unwrap_or_else(|| panic!("no count note at {budget} byte(s), span {span}"));
        (note, charged)
    };

    // Eight readers of no cost inside 4 MiB leave half a MiB apiece, below
    // the chunk, so a 64 MiB span is floored on it and four are seated.
    let (floored, charged) = limited(chunk, 4 << 20, 64 << 20);
    assert_eq!(charged, Some(chunk));
    assert_eq!(floored.levers, [LargerAllowance, SmallerReadChunk]);
    assert!(floored.message().contains("a smaller read chunk"), "{}", floored.message());
    assert!(plan(chunk / 2, 4 << 20, 64 << 20).2 < charged, "a smaller chunk lowers it");

    // A 256 KiB span stated below the chunk inside 1 MiB seats four too,
    // charged as stated whatever the chunk.
    let (stated, charged) = limited(chunk, 1 << 20, 256 << 10);
    assert_eq!(charged, Some(256 << 10));
    assert_eq!(stated.levers, [LargerAllowance]);
    assert!(!stated.message().contains("read chunk"), "{}", stated.message());
    assert!(stated.message().contains("a larger memory budget"), "{}", stated.message());
    assert_eq!(plan(chunk / 2, 1 << 20, 256 << 10).2, charged, "nothing the chunk moves");
}

/// Grouping keeps the pieces in file order and contiguous, which is what
/// makes concatenating the sub-streams equal the serial replay, and it
/// balances by bytes.
#[test]
fn sub_streams_get_contiguous_runs_balanced_by_bytes() {
    let block = Block {
        syntax: pgdt_model::RowSyntax::Copy,
        header: pgdt_core::parse_copy_header(b"COPY public.t (id) FROM stdin;").unwrap(),
        partition_root: None,
        address: BlockAddress {
            entry: None,
            header_offset: 0,
            line: pgdt_model::FileLine::FIRST,
            data_offset: 0,
            terminator_offset: 0,
            end_offset: 0,
        },
        record: Arc::new(BlockRecord {
            census: Some(pgdt_model::BlockCensus::default()),
            ..BlockRecord::default()
        }),
    };
    let piece = |start: u64, limit: u64| Segment {
        header: block.header.clone(),
        address: block.address.clone(),
        syntax: block.syntax,
        start,
        limit,
        entry: SegmentEntry::Interior,
    };
    let segments = vec![piece(0, 10), piece(10, 20), piece(20, 30), piece(30, 40), piece(40, 50)];

    let alone = |segments: &[Segment]| segments.iter().map(|s| vec![s.clone()]).collect();
    let groups = distribute(alone(&segments), 5);
    assert_eq!(groups.len(), 5);
    assert!(groups.iter().all(|g| g.len() == 1));

    // Contiguity and order: flattening the groups gives the input list.
    for streams in [1usize, 2, 3, 4, 5, 9] {
        let groups = distribute(alone(&segments), streams);
        assert!(groups.len() <= streams.max(1));
        assert!(groups.iter().all(|g| !g.is_empty()));
        let flat: Vec<u64> = groups.iter().flatten().map(|s| s.start).collect();
        assert_eq!(flat, vec![0, 10, 20, 30, 40], "streams {streams}");
    }

    // One piece carrying most of the bytes: two groups, two pieces each.
    let lopsided = vec![piece(0, 1), piece(1, 2), piece(2, 1002), piece(1002, 1003)];
    let groups = distribute(alone(&lopsided), 2);
    assert_eq!(groups.iter().map(Vec::len).collect::<Vec<_>>(), vec![2, 2]);

    // A share of several pieces is one sub-stream's, however many are asked.
    let shares = vec![segments[..4].to_vec(), segments[4..].to_vec()];
    let groups = distribute(shares, 5);
    assert_eq!(groups.iter().map(Vec::len).collect::<Vec<_>>(), vec![4, 1]);
}

/// No blocks at all is one sub-stream that yields nothing, so a caller
/// never has to distinguish "no partitions" from "no rows".
#[test]
fn a_table_with_no_blocks_is_still_one_sub_stream() {
    let groups = distribute(Vec::new(), 8);
    assert_eq!(groups.len(), 1);
    assert!(groups[0].is_empty());
}
