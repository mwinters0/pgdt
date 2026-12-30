//! A query's held lines on its run's ledger (`docs/design/decisions.md`,
//! "D157", "D158", "D159", "D160", "D163"): the ledger carved around its
//! longest line, a line held past its chunk term draws its bytes and its
//! query's decode beside them, returns the draw before any batch is yielded,
//! parks the later sub-streams where it is alone past the room, and answers
//! what a ledger without limit answers however its partitions are driven —
//! its cold mapping pass's census drawing on its own.
//!
//! **None counts a give-up, and those over the `types` fixture no wait**:
//! which of the two a run meets turns on its chunk and its longest lines, so a
//! changed chunk or fixture can stop exercising give-up unseen. A test
//! wanting a ledger with no room states its floor (`pgdt_fixtures::floored`) or
//! draws a large one's whole room, never a small allowance, under which the floor
//! is zero.

use std::future::Future;
use std::num::NonZeroU64;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use arrow::array::{ArrayRef, AsArray, RecordBatch};
use arrow::compute::concat_batches;
use bytes::Bytes;
use futures::{Stream, StreamExt};
use pgdt_codec::SchemaMode;
use pgdt_core::Position;
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::CacheMode;
use pgdt_io::internal::Told;
use pgdt_io::{
    Admission, Allowance, Arrangement, ArrangementRequest, BatchSpan, ByteRangeSource, Extent,
    Jobs, LocalFileSource, Partitioning, WorkerMemory,
};
use pgdt_io::{BuiltOver, Holdings, OwnedSource};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_query::{Expr, Predicate, PredicateOp, QueryOptions, ScanExtent, Table, TablePartitions};
use tokio_util::sync::CancellationToken;

mod common;
use common::{VERSIONS, arranged, selector, types_fixture};

/// `bytes` as a draw's charge, which is never zero.
fn nonzero(bytes: u64) -> NonZeroU64 {
    NonZeroU64::new(bytes).expect("a draw's charge is never zero")
}

/// `batches` as the one batch they concatenate to: where a run cuts its
/// batches is no part of its answer.
fn joined(batches: &[RecordBatch]) -> RecordBatch {
    concat_batches(&batches[0].schema(), batches).unwrap()
}

/// One reader stated under a gibibyte, `statistics` bytes of it kept beside
/// the line ([`ArrangementRequest::statistics`]) and other scans having drawn
/// enough of the rest: **a ledger refusing a line past `holds` bytes**, its
/// floor naming the statistics as what came off it
/// (`docs/design/decisions.md`, "D161").
fn beside_the_line(holds: u64, statistics: u64) -> Arrangement {
    let allowance = Allowance::Stated(1 << 30);
    let stated = ArrangementRequest {
        jobs: Jobs::Stated(1),
        statistics,
        ..ArrangementRequest::recommended(1, None)
    };
    let alone = Arrangement::resolve(&allowance, stated).unwrap().ledger().floor().unwrap().holds;
    let drawn = alone - holds;
    let arrangement =
        Arrangement::resolve(&allowance, ArrangementRequest { drawn, ..stated }).unwrap();
    let floor = arrangement.ledger().floor().unwrap();
    assert_eq!((floor.holds, floor.beside), (holds, statistics));
    arrangement
}

/// How long a drive may take before it is called stalled.
const STALLED: Duration = Duration::from_secs(60);

/// `jobs` workers stated under a gibibyte other scans drew all but
/// `capacity` bytes of: **a ledger lending exactly `capacity`**, beside the
/// workers and budget [`arranged`] states.
fn lending(jobs: usize, capacity: u64) -> Arrangement {
    let allowance = Allowance::Stated(1 << 30);
    let stated = ArrangementRequest {
        jobs: Jobs::Stated(jobs),
        ..ArrangementRequest::recommended(jobs, None)
    };
    let room = Arrangement::resolve(&allowance, stated).unwrap().ledger().capacity().unwrap();
    let drawn = room - capacity;
    let arrangement =
        Arrangement::resolve(&allowance, ArrangementRequest { drawn, ..stated }).unwrap();
    assert_eq!(arrangement.ledger().capacity(), Some(capacity));
    let (parallelism, unbounded) = (arrangement.parallelism(), arranged(jobs).parallelism());
    assert_eq!(
        (parallelism.jobs(), parallelism.budget_bytes()),
        (unbounded.jobs(), unbounded.budget_bytes())
    );
    arrangement
}

/// `chunk`-byte reads.
fn reads(chunk: usize) -> ReadOptions {
    ReadOptions::default().with_chunk_size(chunk)
}

/// `table` settled by a typed cold mapping pass over `source`, writing no
/// cache, read in `chunk`-byte reads under `arrangement`, its held lines
/// drawing on its ledger.
async fn settled(
    source: OwnedSource,
    table: &str,
    chunk: usize,
    arrangement: &Arrangement,
) -> Table {
    let opened = CacheMode::DISABLED.open_source(source).await.unwrap();
    let (extent, typed, token) =
        (ScanExtent::UntilTargetSettled, SchemaMode::Typed, CancellationToken::new());
    let read = reads(chunk);
    let settled =
        Table::settle(opened, &selector(table), read, arrangement, extent, typed, &token).await;
    settled.unwrap().expect("the dump holds it")
}

/// `table`'s typed cold plan in `source`, writing no cache, both passes read
/// in `chunk`-byte reads under `arrangement`, their held lines drawing on its
/// ledger one pass after the other, as `pgdt query`'s draw on their own.
async fn plan(
    source: OwnedSource,
    table: &str,
    chunk: usize,
    arrangement: &Arrangement,
) -> TablePartitions {
    let settled = settled(source, table, chunk, arrangement).await;
    settled.plan(reads(chunk), QueryOptions::default(), arrangement).unwrap()
}

/// A dump held in memory, every read answered at once: a replay polled by
/// hand waits on nothing but its ledger.
struct Memory(Bytes);

impl pgdt_io::Ownerless for Memory {}

impl pgdt_io::Identity for Memory {
    fn modified(
        &self,
    ) -> std::pin::Pin<
        Box<dyn Future<Output = pgdt_core::Result<Option<std::time::SystemTime>>> + Send + '_>,
    > {
        Box::pin(async { Ok(None) })
    }
    fn stored_size(
        &self,
    ) -> std::pin::Pin<Box<dyn Future<Output = pgdt_core::Result<u64>> + Send + '_>> {
        let len = self.0.len() as u64;
        Box::pin(async move { Ok(len) })
    }
}

impl ByteRangeSource for Memory {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = pgdt_core::Result<Bytes>> + Send + '_>> {
        let at = offset as usize;
        let bytes = self.0.slice(at..at + len);
        Box::pin(async move { Ok(bytes) })
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = pgdt_core::Result<Extent>> + Send + '_>> {
        let len = self.0.len() as u64;
        Box::pin(async move { Ok(Extent::Exact(len)) })
    }
}

/// The chunk [`a_held_line_draws_its_bytes_and_its_query_s_decode`] reads
/// in, far below its long field.
const CHUNK: usize = 1 << 10;

/// **A line held past its chunk term draws its bytes and what its query's
/// one factor says its batch decodes beside them**, and returns the draw
/// before each batch is yielded (`docs/design/decisions.md`, "D159"): a
/// `text` value's factor is one, so its line draws twice its bytes, and a
/// `bigint[]`'s is `65/16` (`stream/replay/plan/tests.rs`). An earlier line
/// holding a byte, its ledger lends exactly what both need: one byte less
/// and the long line waits, until the earlier one is returned.
#[tokio::test]
async fn a_held_line_draws_its_bytes_and_its_query_s_decode() {
    let digits = "1,".repeat(8 << 10);
    let array = format!("{{{digits}2}}");
    let text = "x".repeat(16 << 10);
    let cases =
        [("text", "short", text.as_str(), (1, 1)), ("bigint[]", "{1}", array.as_str(), (65, 16))];
    for (declared, short, long, (held, per)) in cases {
        let (source, line) = long_row(declared, short, long);
        let charge = line + (line * held).div_ceil(per);
        let unlimited = plan(source.clone(), "public.t", CHUNK, &arranged(1)).await;
        let want: Vec<_> = unlimited.stream(0, 8192).map(Result::unwrap).collect().await;
        let want = joined(&want);
        assert_eq!(want.num_rows(), 3);
        for short_by in [0, 1] {
            let arrangement = lending(1, 1 + charge - short_by);
            let ledger = arrangement.ledger();
            let mut earlier = ledger.holder();
            assert_eq!(earlier.draw(Position::in_file(0), nonzero(1)).await, Admission::Held);
            let plan = plan(source.clone(), "public.t", CHUNK, &arrangement).await;
            let mut stream = plan.stream(0, 8192);
            let mut batches = Vec::new();
            loop {
                let batch = match settled_poll(&mut stream) {
                    std::task::Poll::Ready(Some(batch)) => batch.unwrap(),
                    std::task::Poll::Ready(None) => break,
                    std::task::Poll::Pending => {
                        assert_eq!(
                            short_by, 1,
                            "{declared}: the line waits only where it cannot fit"
                        );
                        assert!(batches.len() < 2, "{declared}: it waits before its row");
                        earlier.release();
                        continue;
                    }
                };
                assert_eq!(ledger.drawn(), earlier.held(), "{declared}: returned as it is yielded");
                batches.push(batch);
            }
            assert_eq!(joined(&batches), want, "{declared}, short by {short_by}");
            assert_eq!(earlier.held(), 1 - short_by, "{declared}: the earlier line waited on");
        }
    }
}

/// **A drawn row a long nested value cuts before ends its own batch,
/// whatever its value reads as** (`docs/design/decisions.md`, "D154",
/// "D159"): a `date[]` past its chunk holding `infinity`, which its tier
/// test reads as NULL whole, after a short row. The batch before it is
/// emitted and its line drawn for again, and it ends its batch as a drawn
/// line's row does, so its draw is returned as that batch goes and the row
/// after it starts the next.
#[tokio::test]
async fn a_drawn_row_cut_before_ends_its_batch() {
    let dates = vec!["2024-01-01"; 2 << 10].join(",");
    let long = format!("{{infinity,{dates}}}");
    let (source, _) = long_row("date[]", "{2024-01-01}", &long);
    let arrangement = lending(1, 1 << 24);
    let ledger = arrangement.ledger();
    let plan = plan(source, "public.t", CHUNK, &arrangement).await;
    let mut stream = plan.stream(0, 8192);
    let mut batches = Vec::new();
    while let Some(batch) = stream.next().await {
        batches.push(batch.unwrap());
        assert_eq!(ledger.drawn(), 0, "a draw is returned as its batch is emitted");
    }
    let rows: Vec<_> = batches.iter().map(RecordBatch::num_rows).collect();
    assert_eq!(rows, [1, 1, 1], "the long row is cut before and ends its batch");
    assert!(batches[1].column(1).is_null(0), "its value reads as NULL");
}

/// `public.t`, an `integer` beside a `long` value of `declared`, between two
/// rows holding `short`: a dump held in memory, and the long row's line.
fn long_row(declared: &str, short: &str, long: &str) -> (OwnedSource, u64) {
    let file = format!(
        "CREATE TABLE public.t (\n    a integer,\n    b {declared}\n);\n\n\
         COPY public.t (a, b) FROM stdin;\n1\t{short}\n2\t{long}\n3\t{short}\n\\.\n\n"
    );
    let line = format!("2\t{long}\n").len() as u64;
    (OwnedSource::ownerless(Arc::new(Memory(Bytes::from(file)))), line)
}

/// **A read over mapped blocks carves its longest line**
/// (`docs/design/decisions.md`, "D157", "D160"): the charge a table answers
/// is what that line draws once it outgrows its chunk — its bytes and its
/// query's one factor of them, a projection reading no long column charging
/// its bytes alone — and nothing where it fits its chunk; and an arrangement
/// carved around it, whose readers would otherwise leave its ledger less than
/// the line, admits that line without waiting, whatever else holds the rest.
#[tokio::test]
async fn a_read_over_mapped_blocks_carves_its_longest_line() {
    let digits = "1,".repeat(8 << 10);
    let array = format!("{{{digits}2}}");
    let text = "x".repeat(16 << 10);
    let cases =
        [("text", "short", text.as_str(), (1, 1)), ("bigint[]", "{1}", array.as_str(), (65, 16))];
    for (declared, short, long, (held, per)) in cases {
        let (source, line) = long_row(declared, short, long);
        let table = settled(source.clone(), "public.t", CHUNK, &arranged(1)).await;
        let every = QueryOptions::default();
        let charge = line + (line * held).div_ceil(per);
        assert_eq!(table.line_charge(reads(CHUNK), &every).unwrap(), charge, "{declared}");
        let narrow = QueryOptions { projection: Some(vec!["a".into()]), ..every.clone() };
        assert_eq!(table.line_charge(reads(CHUNK), &narrow).unwrap(), line, "{declared}");
        let whole = reads(line as usize);
        assert_eq!(table.line_charge(whole, &every).unwrap(), 0, "{declared}: it fits its chunk");

        // Readers a byte larger than the line, as many as the allowance
        // affords: they leave the room less than the line, unless it is
        // carved.
        let reader = Some(WorkerMemory::per_worker(charge + 1));
        let request = |line_charge| ArrangementRequest {
            line_charge,
            ..ArrangementRequest::recommended(1 << 20, reader)
        };
        let allowance = Allowance::Stated(1 << 30);
        let bare = Arrangement::resolve(&allowance, request(0)).unwrap();
        assert!(bare.ledger().capacity().unwrap() < charge, "{declared}: the readers fill it");
        let arrangement = Arrangement::resolve(&allowance, request(charge)).unwrap();
        let ledger = arrangement.ledger();
        let rest = ledger.capacity().unwrap() - ledger.drawn() - charge;
        let mut earlier = ledger.holder();
        assert_eq!(earlier.draw(Position::in_file(0), nonzero(rest)).await, Admission::Held);
        let plan = table.plan(reads(CHUNK), every, &arrangement).unwrap();
        let mut stream = plan.stream(0, 8192);
        let mut rows = 0;
        loop {
            match settled_poll(&mut stream) {
                std::task::Poll::Ready(Some(batch)) => rows += batch.unwrap().num_rows(),
                std::task::Poll::Ready(None) => break,
                std::task::Poll::Pending => panic!("{declared}: the carved line waited"),
            }
        }
        assert_eq!(rows, 3, "{declared}");
        assert_eq!(earlier.held(), rest, "{declared}: nothing was asked of the rest");
    }
}

/// **A read whose longest line one reader cannot hold is refused before it
/// reads a byte** (`docs/design/decisions.md`, "D161"): at a floor of its
/// charge the plan reads every row, the line admitted alone though the
/// ledger has no room; a byte under it, the plan is refused, naming that
/// line's start, the bytes it needs and the allowance, and what statistics
/// kept beside the line took off the floor — whatever the worker count, and
/// never for a read holding no field of it.
#[tokio::test]
async fn a_read_whose_longest_line_passes_the_floor_is_refused_before_it_reads() {
    let text = "x".repeat(16 << 10);
    let (source, line) = long_row("text", "short", &text);
    let table = settled(source.clone(), "public.t", CHUNK, &arranged(1)).await;
    let every = QueryOptions::default();
    let charge = table.line_charge(reads(CHUNK), &every).unwrap();
    assert_eq!(charge, 2 * line);

    let at = table.plan(reads(CHUNK), every.clone(), &pgdt_fixtures::floored(charge)).unwrap();
    let batches: Vec<_> = at.stream(0, 8192).map(Result::unwrap).collect().await;
    assert_eq!(joined(&batches).num_rows(), 3, "at the floor, admitted alone");

    let under = pgdt_fixtures::floored(charge - 1);
    let refused = table.plan(reads(CHUNK), every.clone(), &under).map(|_| ()).unwrap_err();
    let pgdt_core::Error::LineOutgrowsMemory {
        offset,
        needs,
        holds,
        beside,
        allowance,
        holding,
        ..
    } = refused
    else {
        panic!("not refused for memory: {refused}");
    };
    let before = "CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n\
                  COPY public.t (a, b) FROM stdin;\n1\tshort\n";
    assert_eq!(offset, Position::in_file(before.len() as u64), "the long line's start");
    assert_eq!((needs, holds, beside, allowance), (charge, charge - 1, 0, 1 << 30));
    assert_eq!(holding, pgdt_core::Holding::Line, "a `COPY` row's line");

    // What the run keeps beside the line comes off the floor, and the
    // refusal names it: the same floor, reached with statistics held.
    let statistics = 4 << 20;
    let kept = beside_the_line(charge - 1, statistics);
    let refused = table.plan(reads(CHUNK), every.clone(), &kept).map(|_| ()).unwrap_err();
    let message = refused.to_string();
    let pgdt_core::Error::LineOutgrowsMemory { holds, beside, .. } = refused else {
        panic!("not refused for memory: {refused}");
    };
    assert_eq!((holds, beside), (charge - 1, statistics));
    assert!(message.contains("once the 4 MiB kept for statistics"), "{message}");

    // A streamed row draws nothing, not even as its carry starts streaming
    // it (`ChunkCarry::charge_absorbing`), so a floor below one chunk reads it.
    let counted = QueryOptions { projection: Some(Vec::new()), ..every };
    let floor = pgdt_fixtures::floored(1);
    let streamed = table.plan(reads(CHUNK), counted, &floor).unwrap();
    let batches: Vec<_> = streamed.stream(0, 8192).map(Result::unwrap).collect().await;
    assert_eq!(batches.iter().map(RecordBatch::num_rows).sum::<usize>(), 3, "no field held");
}

/// `column <op> value`, `op` the comparing variant's constructor.
fn term(column: &str, op: fn(String) -> PredicateOp, value: &str) -> Expr {
    Expr::Term(Predicate { column: column.into(), op: op(value.into()) })
}

/// **The charge counts only lines the read can hold**
/// (`docs/design/decisions.md`, "D160"): a block whose every row group its
/// static filter prunes is charged nothing, the read reaching none of its
/// rows, and so is one whose batch and static filter read no field, the
/// replay streaming its long rows; a filter keeping the long row's group, or
/// one reading a field of a projection reading none, charges it.
#[tokio::test]
async fn a_charge_counts_only_lines_the_read_can_hold() {
    let text = "x".repeat(16 << 10);
    let (source, line) = long_row("text", "short", &text);
    let dump = common::mapped(source, &StatisticsRequest::DATA).await;
    let table = dump.table(&selector("public.t")).unwrap().unwrap();
    let every = QueryOptions::default();
    let charge = 2 * line;
    assert_eq!(table.line_charge(reads(CHUNK), &every).unwrap(), charge);
    let filtered = |filter| QueryOptions { filter, ..every.clone() };
    let pruned = filtered(term("a", PredicateOp::Gt, "5"));
    assert_eq!(table.line_charge(reads(CHUNK), &pruned).unwrap(), 0, "its one group is pruned");
    let kept = filtered(term("a", PredicateOp::Ge, "2"));
    assert_eq!(table.line_charge(reads(CHUNK), &kept).unwrap(), charge, "its group is kept");
    let unread = QueryOptions { use_statistics: false, ..pruned };
    assert_eq!(table.line_charge(reads(CHUNK), &unread).unwrap(), charge, "nothing is pruned");

    let counted = QueryOptions { projection: Some(Vec::new()), ..every.clone() };
    assert_eq!(table.line_charge(reads(CHUNK), &counted).unwrap(), 0, "no field is read");
    let tested = QueryOptions { filter: term("a", PredicateOp::Eq, "2"), ..counted };
    assert_eq!(table.line_charge(reads(CHUNK), &tested).unwrap(), line, "its filter reads `a`");
}

/// `public.t`, an `integer` beside a `text`, as an `INSERT` run of three
/// statements, the second's literal `lines` lines of 64 bytes: a dump held in
/// memory, and that tuple's unit, its `(` to the LF ending its statement,
/// which its scanner holds whole.
fn long_tuple(lines: usize) -> (OwnedSource, u64) {
    let literal = format!("{}\n", "x".repeat(63)).repeat(lines);
    let file = format!(
        "CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n\
         INSERT INTO public.t VALUES (1, 'short');\n\
         INSERT INTO public.t VALUES (2, '{literal}');\n\
         INSERT INTO public.t VALUES (3, 'short');\n\n"
    );
    let unit = format!("(2, '{literal}');\n").len() as u64;
    (OwnedSource::ownerless(Arc::new(Memory(Bytes::from(file)))), unit)
}

/// **A tuple held past its chunk is charged with the row it is written as**
/// (`docs/design/decisions.md`, "D187"): its unit, and its row at twice it
/// read as a line is — a query's at its factor, `text`'s one, and a pass's
/// alone — whatever the read decodes, its scanner holding the unit and
/// writing the row whatever is projected. A query planned at a floor of
/// that charge reads every row and one a byte under it is refused before it
/// reads; a mapping pass under a floor of three units maps it, and one a byte
/// under is refused at the unit's draw, naming its `(`.
#[tokio::test]
async fn a_held_tuple_is_charged_with_the_row_it_is_written_as() {
    let (source, unit) = long_tuple(256);
    assert!(unit > 8 * CHUNK as u64);
    let table = settled(source.clone(), "public.t", CHUNK, &arranged(1)).await;
    let every = QueryOptions::default();
    let charge = table.line_charge(reads(CHUNK), &every).unwrap();
    assert_eq!(charge, unit + 2 * (2 * unit), "the unit, its row and the row's copy");
    let narrow = QueryOptions { projection: Some(vec!["a".into()]), ..every.clone() };
    assert_eq!(table.line_charge(reads(CHUNK), &narrow).unwrap(), 3 * unit, "{narrow:?}");
    let counted = QueryOptions { projection: Some(Vec::new()), ..every.clone() };
    assert_eq!(table.line_charge(reads(CHUNK), &counted).unwrap(), 3 * unit, "no field read");

    let at = table.plan(reads(CHUNK), every.clone(), &pgdt_fixtures::floored(charge)).unwrap();
    let batches: Vec<_> = at.stream(0, 8192).map(Result::unwrap).collect().await;
    let batch = joined(&batches);
    assert_eq!(batch.num_rows(), 3, "at the floor, admitted alone");
    assert_eq!(batch.column(1).as_string_view().value(1).len() as u64, unit - 9, "its literal");
    let under = pgdt_fixtures::floored(charge - 1);
    let refused = table.plan(reads(CHUNK), every, &under).map(|_| ()).unwrap_err();
    assert!(
        matches!(refused, pgdt_core::Error::LineOutgrowsMemory { needs, .. } if needs == charge),
        "{refused}"
    );

    let mapped = |holds| {
        let source = source.clone();
        async move {
            let opened = CacheMode::DISABLED.open_source(source).await.unwrap();
            let (extent, typed) = (ScanExtent::UntilTargetSettled, SchemaMode::Typed);
            let arrangement = pgdt_fixtures::floored(holds);
            let token = CancellationToken::new();
            let read = reads(CHUNK);
            Table::settle(opened, &selector("public.t"), read, &arrangement, extent, typed, &token)
                .await
                .map(|table| table.is_some())
        }
    };
    assert!(mapped(3 * unit).await.unwrap(), "the pass draws the unit and its row");
    let refused = mapped(3 * unit - 1).await.unwrap_err();
    let pgdt_core::Error::LineOutgrowsMemory { offset, needs, .. } = refused else {
        panic!("not refused for memory: {refused}");
    };
    let before = "CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n\
                  INSERT INTO public.t VALUES (1, 'short');\nINSERT INTO public.t VALUES ";
    assert_eq!((offset.offset(), needs), (before.len() as u64, 3 * unit), "the unit's `(`");
}

/// **A run's largest row excess is carved beside its longest line**
/// (`docs/design/decisions.md`, "D188"): a tuple within its chunk
/// whose `X''` string writes four bytes a hex digit charges what its row
/// passes twice it by, read as its line — at `text`'s factor of one, and
/// alone where the query decodes nothing but a run's rows — though no line
/// passes its chunk, beside the rows its reader's line writes (D190); a
/// query planned at a floor of that charge reads every row and one a byte
/// under it is refused before it reads, naming the tuple's `(`. Beside a
/// tuple held past its chunk, the two are charged together, what a reader
/// draws at that tuple's `)` being its line and the excess.
#[tokio::test]
async fn a_run_s_largest_row_excess_is_carved_beside_its_longest_line() {
    let hex = "F".repeat(200);
    let tuple = format!("(3, X'{hex}')");
    // `3\t` and four bits a digit, past twice the tuple.
    let excess = (2 + 4 * hex.len() - 2 * tuple.len()) as u64;
    let dump = |held: &str| {
        let file = format!(
            "CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n\
             INSERT INTO public.t VALUES (1, 'short');\n{held}\
             INSERT INTO public.t VALUES {tuple};\n\n"
        );
        let at = file.find(&tuple).unwrap() as u64;
        (OwnedSource::ownerless(Arc::new(Memory(Bytes::from(file)))), at)
    };
    let every = QueryOptions::default();
    let narrow = QueryOptions { projection: Some(vec!["a".into()]), ..every.clone() };
    let counted = QueryOptions { projection: Some(Vec::new()), ..every.clone() };

    let (source, at) = dump("");
    let table = settled(source, "public.t", CHUNK, &arranged(1)).await;
    let charge = table.line_charge(reads(CHUNK), &every).unwrap();
    let rows = 2 * CHUNK as u64;
    assert_eq!(charge, 2 * rows + 2 * excess, "the rows, the excess and their copies");
    assert_eq!(table.line_charge(reads(CHUNK), &narrow).unwrap(), rows + excess, "{narrow:?}");
    let alone = table.line_charge(reads(CHUNK), &counted).unwrap();
    assert_eq!(alone, rows + excess, "no field read");
    let planned = table.plan(reads(CHUNK), every.clone(), &pgdt_fixtures::floored(charge)).unwrap();
    let batches: Vec<_> = planned.stream(0, 8192).map(Result::unwrap).collect().await;
    let batch = joined(&batches);
    assert_eq!(batch.num_rows(), 2, "at the floor, admitted alone");
    assert_eq!(batch.column(1).as_string_view().value(1), "1111".repeat(hex.len()), "its bits");
    let under = pgdt_fixtures::floored(charge - 1);
    let refused = table.plan(reads(CHUNK), every.clone(), &under).map(|_| ()).unwrap_err();
    let pgdt_core::Error::LineOutgrowsMemory { offset, needs, .. } = refused else {
        panic!("not refused for memory: {refused}");
    };
    assert_eq!((offset.offset(), needs), (at, charge), "the tuple's `(`");

    let literal = format!("{}\n", "x".repeat(63)).repeat(256);
    let (source, _) = dump(&format!("INSERT INTO public.t VALUES (2, '{literal}');\n"));
    let unit = format!("(2, '{literal}');\n").len() as u64;
    let table = settled(source, "public.t", CHUNK, &arranged(1)).await;
    let line = unit + 2 * (2 * unit);
    assert_eq!(table.line_charge(reads(CHUNK), &every).unwrap(), line + 2 * excess);
    assert_eq!(table.line_charge(reads(CHUNK), &narrow).unwrap(), 3 * unit + excess);
}

/// **A run's reader is charged the rows its line writes, however short its
/// lines** (`docs/design/decisions.md`, "D190"): twice the chunk,
/// read as its line — at `text`'s factor of one, and alone where the query
/// decodes nothing but a run's rows — as the line charge and as each
/// reader's, where the same table as a `COPY` block charges neither. A query
/// planned at a floor of that charge reads every row and one a byte under it
/// is refused before it reads, naming the run's first byte; a static filter
/// pruning the run's one group charges nothing.
#[tokio::test]
async fn a_run_s_reader_is_charged_its_line_s_rows() {
    let ddl = "CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n";
    let run =
        "INSERT INTO public.t VALUES (1, 'short');\nINSERT INTO public.t VALUES (2, 'short');\n\n";
    let copy = "COPY public.t (a, b) FROM stdin;\n1\tshort\n2\tshort\n\\.\n\n";
    let source = |data: &str| -> OwnedSource {
        OwnedSource::ownerless(Arc::new(Memory(Bytes::from(format!("{ddl}{data}")))))
    };
    let every = QueryOptions::default();
    let narrow = QueryOptions { projection: Some(vec!["a".into()]), ..every.clone() };
    let counted = QueryOptions { projection: Some(Vec::new()), ..every.clone() };
    let rows = 2 * CHUNK as u64;

    let copied = common::mapped(source(copy), &StatisticsRequest::DATA).await;
    let copied = copied.table(&selector("public.t")).unwrap().unwrap();
    for options in [&every, &narrow, &counted] {
        assert_eq!(copied.line_charge(reads(CHUNK), options).unwrap(), 0, "{options:?}");
        assert_eq!(copied.reader_charge(reads(CHUNK), options).unwrap(), 0, "{options:?}");
    }

    let dump = common::mapped(source(run), &StatisticsRequest::DATA).await;
    let table = dump.table(&selector("public.t")).unwrap().unwrap();
    let charge = table.line_charge(reads(CHUNK), &every).unwrap();
    assert_eq!(charge, 2 * rows, "the rows and their copy");
    assert_eq!(table.reader_charge(reads(CHUNK), &every).unwrap(), charge);
    for options in [&narrow, &counted] {
        assert_eq!(table.line_charge(reads(CHUNK), options).unwrap(), rows, "{options:?}");
        assert_eq!(table.reader_charge(reads(CHUNK), options).unwrap(), rows, "{options:?}");
    }
    let pruned = QueryOptions { filter: term("a", PredicateOp::Gt, "5"), ..every.clone() };
    assert_eq!(table.line_charge(reads(CHUNK), &pruned).unwrap(), 0, "its one group is pruned");
    assert_eq!(table.reader_charge(reads(CHUNK), &pruned).unwrap(), 0, "its one group is pruned");

    let at = table.plan(reads(CHUNK), every.clone(), &pgdt_fixtures::floored(charge)).unwrap();
    let batches: Vec<_> = at.stream(0, 8192).map(Result::unwrap).collect().await;
    assert_eq!(joined(&batches).num_rows(), 2, "at the floor, admitted alone");
    let under = pgdt_fixtures::floored(charge - 1);
    let refused = table.plan(reads(CHUNK), every, &under).map(|_| ()).unwrap_err();
    let message = refused.to_string();
    let pgdt_core::Error::LineOutgrowsMemory { offset, needs, holding, from, least, .. } = refused
    else {
        panic!("not refused for memory: {refused}");
    };
    assert_eq!((offset.offset(), needs), (ddl.len() as u64, charge), "the run's first byte");
    // Its rows, named by their statements' table, and the least allowance
    // reading them, which is more than the one refused.
    assert_eq!(holding, pgdt_core::Holding::Rows { table: Some("public.t".into()) });
    assert_eq!(from, pgdt_core::AllowanceFrom::Stated);
    assert!(least.is_some_and(|least| least > 1 << 30), "{least:?}");
    for words in ["`INSERT INTO public.t` statements", "`--inserts`", "stated as its allowance"] {
        assert!(message.contains(words), "{message}");
    }
}

/// **A replay reading a run draws its line's rows again past each batch it
/// emits inside the run** (`docs/design/decisions.md`, "D191"), the scanner
/// holding them until its chunk's events run out: a batch of one row a tuple,
/// three tuples on one line, a ledger lending an earlier line's byte and the
/// rows. Each batch returns the draw as it is yielded; the earlier line taking
/// the room meanwhile, the replay waits before its next batch until it is
/// returned, and reads every row.
#[tokio::test]
async fn a_replay_draws_its_line_s_rows_again_past_each_batch_in_a_run() {
    let file = "CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n\
                INSERT INTO public.t VALUES (1, 'x'), (2, 'y'), (3, 'z');\n\n";
    let source: OwnedSource = OwnedSource::ownerless(Arc::new(Memory(Bytes::from(file))));
    let rows = 2 * (2 * CHUNK as u64);
    let arrangement = lending(1, 1 + rows);
    let ledger = arrangement.ledger();
    let mut earlier = ledger.holder();
    assert_eq!(earlier.draw(Position::in_file(0), nonzero(1)).await, Admission::Held);
    let plan = plan(source.clone(), "public.t", CHUNK, &arrangement).await;
    let mut stream = plan.stream(0, 1);
    let (mut batches, mut waited) = (Vec::new(), 0);
    loop {
        match settled_poll(&mut stream) {
            std::task::Poll::Ready(Some(batch)) => {
                assert_eq!(ledger.drawn(), earlier.held(), "returned as its batch is yielded");
                batches.push(batch.unwrap());
                // The earlier line takes the room the replay returned.
                if batches.len() == 1 {
                    assert_eq!(
                        earlier.draw(Position::in_file(0), nonzero(1 + rows)).await,
                        Admission::Held
                    );
                }
            }
            std::task::Poll::Ready(None) => break,
            std::task::Poll::Pending => {
                waited += 1;
                earlier.release();
            }
        }
    }
    assert_eq!(waited, 1, "it waits to draw the rows again past its first batch");
    let read: Vec<_> = batches.iter().map(RecordBatch::num_rows).collect();
    assert_eq!(read, [1, 1, 1]);
}

/// **A row's excess is drawn at its tuple's `(` before the row is written**
/// (`docs/design/decisions.md`, "D189"), charged as its line beside the rows
/// its reader's line writes (D191): a query's at its factor, `text`'s one,
/// so twice each, and a mapping pass's alone. An earlier line holding a
/// byte, a ledger lending exactly what the query draws reads every row, one
/// a byte short waits at the tuple until the earlier line is returned, and
/// each draw is returned as its batch is yielded; a mapping pass under a
/// floor of the rows and the excess maps the run, and one a byte under is
/// refused at the draw, naming the tuple's `(`.
#[tokio::test]
async fn a_row_s_excess_is_drawn_before_it_is_written() {
    let hex = "F".repeat(200);
    let tuple = format!("(2, X'{hex}')");
    let excess = (2 + 4 * hex.len() - 2 * tuple.len()) as u64;
    let file = format!(
        "CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n\
         INSERT INTO public.t VALUES (1, 'short'), {tuple}, (3, 'short');\n\n"
    );
    let at = file.find(&tuple).unwrap() as u64;
    let source: OwnedSource = OwnedSource::ownerless(Arc::new(Memory(Bytes::from(file))));
    let unlimited = plan(source.clone(), "public.t", CHUNK, &arranged(1)).await;
    let want: Vec<_> = unlimited.stream(0, 8192).map(Result::unwrap).collect().await;
    let want = joined(&want);
    assert_eq!(want.num_rows(), 3);
    let rows = 2 * CHUNK as u64;
    let charge = 2 * rows + 2 * excess;
    for short_by in [0, 1] {
        let arrangement = lending(1, 1 + charge - short_by);
        let ledger = arrangement.ledger();
        let mut earlier = ledger.holder();
        assert_eq!(earlier.draw(Position::in_file(0), nonzero(1)).await, Admission::Held);
        let plan = plan(source.clone(), "public.t", CHUNK, &arrangement).await;
        let mut stream = plan.stream(0, 8192);
        let (mut batches, mut waited) = (Vec::new(), false);
        loop {
            let batch = match settled_poll(&mut stream) {
                std::task::Poll::Ready(Some(batch)) => batch.unwrap(),
                std::task::Poll::Ready(None) => break,
                std::task::Poll::Pending => {
                    assert!(short_by == 1 && !waited, "it waits only where it cannot fit");
                    waited = true;
                    earlier.release();
                    continue;
                }
            };
            assert_eq!(ledger.drawn(), earlier.held(), "returned as its batch is yielded");
            batches.push(batch);
        }
        assert_eq!(joined(&batches), want, "short by {short_by}");
        assert_eq!(waited, short_by == 1, "short by {short_by}");
        let rows: Vec<_> = batches.iter().map(RecordBatch::num_rows).collect();
        assert_eq!(rows, [2, 1], "the excess's row ends its batch");
    }

    let mapped = |holds| {
        let source = source.clone();
        async move {
            let opened = CacheMode::DISABLED.open_source(source).await.unwrap();
            let (extent, typed) = (ScanExtent::UntilTargetSettled, SchemaMode::Typed);
            let arrangement = pgdt_fixtures::floored(holds);
            let token = CancellationToken::new();
            let read = reads(CHUNK);
            Table::settle(opened, &selector("public.t"), read, &arrangement, extent, typed, &token)
                .await
                .map(|table| table.is_some())
        }
    };
    assert!(mapped(rows + excess).await.unwrap(), "the pass draws the rows and the excess");
    let refused = mapped(rows + excess - 1).await.unwrap_err();
    let pgdt_core::Error::LineOutgrowsMemory { offset, needs, .. } = refused else {
        panic!("not refused for memory: {refused}");
    };
    assert_eq!((offset.offset(), needs), (at, rows + excess), "the tuple's `(`");
}

/// The tables of the `types` fixture whose lines a four-byte chunk holds
/// past its term, among them each kind of factor a decode is charged: text, a
/// `jsonb` and a `bytea` one, an array's, a nested value's and a multirange's, which no dump
/// before 14 holds; and containers of datetimes and `interval`s, which a cold
/// pass's census holds whole.
const TABLES: [&str; 7] = [
    "public.t_extremes_nested",
    "public.t_text",
    "public.t_bytea",
    "public.t_array",
    "public.t_json",
    "public.t_nested_array",
    "public.t_multirange",
];

/// Every row of `plan` in file order, as `pgdt query` reads it: one batch a
/// partition held at a time, only the one just emitted from polled again
/// past the first round (`KD57`).
async fn in_file_order(plan: &TablePartitions, max_rows: usize) -> RecordBatch {
    let batches: Vec<_> = plan.in_file_order(max_rows).map(Result::unwrap).collect().await;
    joined(&batches)
}

/// Every row of `plan`, its partitions driven as DataFusion's
/// `CoalescePartitionsExec` drives them — a task each, sending into one
/// channel holding a batch a partition — and put back in partition order,
/// which is file order.
async fn coalesced(plan: TablePartitions, max_rows: usize) -> RecordBatch {
    let plan = Arc::new(plan);
    let (tx, mut rx) = tokio::sync::mpsc::channel(plan.len());
    for partition in 0..plan.len() {
        let (tx, mut stream) = (tx.clone(), plan.stream(partition, max_rows));
        tokio::spawn(async move {
            while let Some(batch) = stream.next().await {
                if tx.send((partition, batch.unwrap())).await.is_err() {
                    return;
                }
            }
        });
    }
    drop(tx);
    let mut each = vec![Vec::new(); plan.len()];
    while let Some((partition, batch)) = rx.recv().await {
        each[partition].push(batch);
    }
    joined(&each.concat())
}

/// `table` of `dump`, read in `chunk`-byte reads at `arrangement`'s
/// parallelism, its lines drawing on its ledger: how many partitions it is
/// cut into, and its rows in file order and driven as
/// `CoalescePartitionsExec` drives it, each within [`STALLED`].
async fn drives(
    dump: &Path,
    table: &str,
    chunk: usize,
    arrangement: &Arrangement,
) -> (usize, RecordBatch, RecordBatch) {
    let source = || OwnedSource::from(LocalFileSource::open(dump).unwrap());
    let ordered = plan(source(), table, chunk, arrangement).await;
    let partitions = ordered.len();
    let merged = tokio::time::timeout(STALLED, in_file_order(&ordered, 2));
    let merged = merged.await.unwrap_or_else(|_| panic!("{table}: the merge stalled"));
    let tasks = coalesced(plan(source(), table, chunk, arrangement).await, 2);
    let tasks = tokio::time::timeout(STALLED, tasks);
    let tasks = tasks.await.unwrap_or_else(|_| panic!("{table}: the tasks stalled"));
    (partitions, merged, tasks)
}

/// **A query's partitions on a ledger with no room answer what they answer
/// on one without limit**, in file order and driven as
/// `CoalescePartitionsExec` drives them, and neither stalls
/// (`docs/design/decisions.md`, "D159"): every line one holds past a
/// four-byte chunk while another holds one waits, or gives its own up
/// and reads it again, the mapping pass's workers' and census's as the
/// replay's. The merge holds back each partition at a batch it yielded,
/// which holds no draw there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_query_s_partitions_on_a_full_ledger_answer_as_on_an_unlimited_one() {
    const JOBS: usize = 4;
    const CHUNK: usize = 4;
    for version in VERSIONS {
        let dump = types_fixture(version, "default");
        let mut cut = false;
        for table in TABLES.iter().filter(|&&table| version >= 14 || table != "public.t_multirange")
        {
            let (_, want, _) = drives(&dump, table, CHUNK, &arranged(JOBS)).await;
            assert!(want.num_rows() > 0, "{table} on {version} holds rows");
            let (partitions, merged, tasks) = drives(&dump, table, CHUNK, &lending(JOBS, 0)).await;
            assert_eq!(merged, want, "{table} on {version}, in file order");
            assert_eq!(tasks, want, "{table} on {version}, a task a partition");
            cut |= partitions > 1;
        }
        assert!(cut, "some table on {version} is read in partitions");
    }
}

/// What each of a parking source's workers is stated to hold, so a reader
/// parked gives that back to the ledger.
const PARKED_TERM: u64 = 64 << 20;

/// `jobs` workers of `source`'s stated cost, each pinning a batch of `span`,
/// under a gibibyte whose room other scans drew whole: every line a reader
/// holds past its chunk passes the room, so the earliest, alone, parks the
/// readers after it.
fn parking(source: &dyn ByteRangeSource, jobs: usize, span: BatchSpan) -> Arrangement {
    let allowance = Allowance::Stated(1 << 30);
    let stated = ArrangementRequest {
        span,
        ..ArrangementRequest::of(source, CHUNK, pgdt_io::RowWork::Recorded, Some(jobs))
    };
    let room = Arrangement::resolve(&allowance, stated).unwrap().ledger().capacity().unwrap();
    let arrangement =
        Arrangement::resolve(&allowance, ArrangementRequest { drawn: room, ..stated }).unwrap();
    assert_eq!(arrangement.ledger().capacity(), Some(0));
    assert_eq!(arrangement.parallelism().jobs(), jobs);
    arrangement
}

/// The readers the owners it hears park: now, and at most at once, or one more
/// where one resumed.
#[derive(Default)]
struct ParkCount {
    now: AtomicIsize,
    most: AtomicIsize,
}

impl ParkCount {
    /// Count each park `owner` hears from now on.
    fn hear(self: &Arc<Self>, owner: &Holdings) {
        let ear = Arc::clone(self);
        owner.tap(move |told| {
            if let Told::Parked(parked) = told {
                let now = ear.now.fetch_add(if parked { 1 } else { -1 }, Ordering::SeqCst);
                ear.most.fetch_max(now + 1, Ordering::SeqCst);
            }
        });
    }
}

/// A plain file stating that each of its workers holds [`PARKED_TERM`],
/// counting the readers its owner hears parked.
impl Parks {
    /// It over the file at `dump`, its owner heard.
    fn open(dump: &Path) -> Arc<Self> {
        let inner = Arc::new(LocalFileSource::open(dump).unwrap());
        let parked = Arc::new(ParkCount::default());
        parked.hear(BuiltOver::owner(inner.as_ref()));
        Arc::new(Self { inner, parked })
    }

    /// It, paired with its file's owner.
    fn owned(self: &Arc<Self>) -> OwnedSource {
        OwnedSource::built(Arc::clone(&self.inner)).wrap(|_| Arc::clone(self) as _)
    }
}

struct Parks {
    inner: Arc<LocalFileSource>,
    parked: Arc<ParkCount>,
}

impl ByteRangeSource for Parks {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = pgdt_core::Result<Bytes>> + Send + '_>> {
        self.inner.read_range(offset, len)
    }
    fn extent(&self) -> Pin<Box<dyn Future<Output = pgdt_core::Result<Extent>> + Send + '_>> {
        self.inner.extent()
    }
    /// Forwarded, or the plan is never cut and no reader is later than
    /// another.
    fn partitions(&self, range: std::ops::Range<u64>, chunk: usize, budget: u64) -> Partitioning {
        self.inner.partitions(range, chunk, budget)
    }
    fn default_worker_memory(
        &self,
        _chunk: usize,
        _work: pgdt_io::RowWork,
    ) -> Option<WorkerMemory> {
        Some(WorkerMemory::per_worker(PARKED_TERM))
    }
}

/// **A query whose sub-streams park answers what one without limit
/// answers** (`docs/design/decisions.md`, "D163"): [`TABLES`] of every
/// major's `types` fixture, settled with no limit and read in four-byte
/// reads at four workers whose parking gives their terms back to a ledger
/// with no room — each line held alone past it, the sub-streams after it
/// parked — answers in file order and driven as `CoalescePartitionsExec`
/// drives it what it answers without limit, neither stalling though the
/// merge holds back each partition at a batch it yielded, sub-streams
/// parking along the way and none left parked.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_query_parking_its_sub_streams_answers_as_on_an_unlimited_ledger() {
    const JOBS: usize = 4;
    const CHUNK: usize = 4;
    for version in VERSIONS {
        let dump = types_fixture(version, "default");
        let (mut cut, mut parked) = (false, 0);
        for table in TABLES.iter().filter(|&&table| version >= 14 || table != "public.t_multirange")
        {
            let at = format!("{table} on {version}");
            let source = Parks::open(&dump);
            let shared = || source.owned();
            let settled = settled(shared(), table, CHUNK, &arranged(JOBS)).await;
            let unlimited = settled.plan(reads(CHUNK), QueryOptions::default(), &arranged(JOBS));
            let want = in_file_order(&unlimited.unwrap(), 2).await;
            assert!(want.num_rows() > 0, "{at} holds rows");
            assert_eq!(
                source.parked.most.load(Ordering::SeqCst),
                0,
                "{at}: nothing parks unlimited"
            );

            let arrangement = parking(source.as_ref(), JOBS, BatchSpan::default());
            let ordered =
                settled.plan(reads(CHUNK), QueryOptions::default(), &arrangement).unwrap();
            cut |= ordered.len() > 1;
            let merged = tokio::time::timeout(STALLED, in_file_order(&ordered, 2));
            let merged = merged.await.unwrap_or_else(|_| panic!("{at}: the merge stalled"));
            assert_eq!(merged, want, "{at}, in file order");
            let tasks = settled.plan(reads(CHUNK), QueryOptions::default(), &arrangement).unwrap();
            let tasks = tokio::time::timeout(STALLED, coalesced(tasks, 2));
            let tasks = tasks.await.unwrap_or_else(|_| panic!("{at}: the tasks stalled"));
            assert_eq!(tasks, want, "{at}, a task a partition");
            assert_eq!(source.parked.now.load(Ordering::SeqCst), 0, "{at}");
            assert_eq!(arrangement.ledger().parked(), 0, "{at}");
            parked = parked.max(source.parked.most.load(Ordering::SeqCst));
        }
        assert!(cut, "some table on {version} is read in partitions");
        assert!(parked >= 1, "{version}: no sub-stream parked");
    }
}

/// A dump held in memory whose reads from `gate` on wait until it is
/// opened, stating that each of its workers holds [`PARKED_TERM`], counting
/// the readers parked on it, as the owners it is paired with hear them, and
/// the reads it handed out still held.
impl pgdt_io::Ownerless for Gated {}

impl pgdt_io::Identity for Gated {
    fn modified(
        &self,
    ) -> std::pin::Pin<
        Box<dyn Future<Output = pgdt_core::Result<Option<std::time::SystemTime>>> + Send + '_>,
    > {
        Box::pin(async { Ok(None) })
    }
    fn stored_size(
        &self,
    ) -> std::pin::Pin<Box<dyn Future<Output = pgdt_core::Result<u64>> + Send + '_>> {
        let len = self.bytes.len() as u64;
        Box::pin(async move { Ok(len) })
    }
}

struct Gated {
    bytes: Bytes,
    gate: u64,
    open: AtomicBool,
    parked: Arc<ParkCount>,
    live: Arc<AtomicIsize>,
}

/// One read [`Gated`] handed out, its own copy, counted until its last
/// reference drops.
struct Live(Vec<u8>, Arc<AtomicIsize>);

impl AsRef<[u8]> for Live {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.1.fetch_sub(1, Ordering::SeqCst);
    }
}

impl ByteRangeSource for Gated {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = pgdt_core::Result<Bytes>> + Send + '_>> {
        let at = offset as usize;
        let gated = offset >= self.gate;
        Box::pin(async move {
            std::future::poll_fn(|_| match !gated || self.open.load(Ordering::SeqCst) {
                true => Poll::Ready(()),
                false => Poll::Pending,
            })
            .await;
            self.live.fetch_add(1, Ordering::SeqCst);
            let read = Live(self.bytes[at..at + len].to_vec(), Arc::clone(&self.live));
            Ok(Bytes::from_owner(read))
        })
    }
    fn extent(&self) -> Pin<Box<dyn Future<Output = pgdt_core::Result<Extent>> + Send + '_>> {
        let len = self.bytes.len() as u64;
        Box::pin(async move { Ok(Extent::Exact(len)) })
    }
    fn default_worker_memory(
        &self,
        _chunk: usize,
        _work: pgdt_io::RowWork,
    ) -> Option<WorkerMemory> {
        Some(WorkerMemory::per_worker(PARKED_TERM))
    }
}

/// **`stream`'s next poll, its reader's jobs waited out**: a replay reads
/// and scans on a thread it keeps (`docs/design/decisions.md`, "D281"), so
/// a poll is pending while a job runs there, which says nothing of the
/// ledger. Polled again each time one answers, it is pending only where the
/// stream waits on something else — a draw, a park or its source. Polled
/// outside tokio's cooperative budget, which a test polling by hand never
/// yields to restore: spent, it answers each job pending and defers its wake.
fn settled_poll<S: Stream + Unpin>(stream: &mut S) -> Poll<Option<S::Item>> {
    let woken = Arc::new(Woken(AtomicBool::new(false)));
    let waker = Waker::from(Arc::clone(&woken));
    let mut cx = Context::from_waker(&waker);
    loop {
        let next = std::future::poll_fn(|cx| Poll::Ready(stream.poll_next_unpin(cx)));
        let Poll::Ready(polled) = std::pin::pin!(tokio::task::unconstrained(next)).poll(&mut cx)
        else {
            unreachable!("polling once is ready");
        };
        if let Poll::Ready(item) = polled {
            return Poll::Ready(item);
        }
        while pgdt_io::internal::jobs_in_flight() > 0 {
            std::thread::yield_now();
        }
        if !woken.0.swap(false, Ordering::SeqCst) {
            return Poll::Pending;
        }
    }
}

/// A waker saying whether it was woken.
struct Woken(AtomicBool);

impl std::task::Wake for Woken {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Rows a parking test's batches are cut at.
const PARKING_BATCH: usize = 16;

/// The span a parking test's arrangement carves each sub-stream's batch.
const PARKING_SPAN: u64 = 1 << 20;

/// **A sub-stream asked to park keeps its batch, emitting nothing for the
/// park, and pins no read chunk while parked** (`docs/design/decisions.md`,
/// "D162", "D163"): forty rows of `public.t (a <declared>)`, the `n`th
/// holding `value(n)`, read in `chunk`-byte reads at
/// [`PARKING_BATCH`] rows a batch. The replay holds rows of its second batch
/// when a line alone past a ledger with no room asks it to park; it parks at
/// its next read without yielding, holding no read, the line is admitted
/// once it has, and the replay resumes as the line's draw is returned, its
/// batches those it yields without limit.
/// **Its park gives back its term less what its batch keeps**: a whole
/// number of `long`-byte values, or nothing where `long` is zero.
async fn parks_keeping_its_batch(
    declared: &str,
    value: fn(usize) -> String,
    chunk: usize,
    long: u64,
) {
    let rows: String = (1..=40).map(|row| format!("{}\n", value(row))).collect();
    let before =
        format!("CREATE TABLE public.t (\n    a {declared}\n);\n\nCOPY public.t (a) FROM stdin;\n");
    let file = format!("{before}{rows}\\.\n\n");
    let gate =
        (before.len() + file[before.len()..].find(&format!("{}\n", value(24))).unwrap()) as u64;
    let source = Arc::new(Gated {
        bytes: Bytes::from(file),
        gate,
        open: AtomicBool::new(true),
        parked: Arc::default(),
        live: Arc::default(),
    });
    let shared = || {
        let owned = OwnedSource::ownerless(Arc::clone(&source));
        source.parked.hear(owned.holdings());
        owned
    };
    let table = settled(shared(), "public.t", chunk, &arranged(1)).await;
    let every = QueryOptions::default();
    let unlimited = table.plan(reads(chunk), every.clone(), &arranged(1)).unwrap();
    let want: Vec<_> = unlimited.stream(0, PARKING_BATCH).map(Result::unwrap).collect().await;
    assert_eq!(want.iter().map(RecordBatch::num_rows).collect::<Vec<_>>(), [16, 16, 8]);
    let reads_held = || source.live.load(Ordering::SeqCst);
    let before_the_stream = reads_held();

    let span = BatchSpan::new(chunk as u64, PARKING_SPAN);
    let arrangement = parking(source.as_ref(), 2, span);
    let ledger = arrangement.ledger();
    // What one of its two readers' parks is scheduled to give back.
    let parallelism = arrangement.parallelism();
    let memory = WorkerMemory::per_worker(PARKED_TERM);
    let lent = memory.plus_per_worker(span.derived(memory, parallelism));
    let holds = |readers| lent.at(readers).min(parallelism.budget_bytes());
    let scheduled = holds(2) - holds(1);
    assert!(scheduled > PARKED_TERM, "its batch's span is lent beside its chunk");
    let plan = table.plan(reads(chunk), every, &arrangement).unwrap();
    assert_eq!(plan.len(), 1);
    source.open.store(false, Ordering::SeqCst);
    let mut stream = plan.stream(0, PARKING_BATCH);
    let mut cx = Context::from_waker(Waker::noop());
    let mut batches = Vec::new();
    while let Poll::Ready(batch) = settled_poll(&mut stream) {
        batches.push(owned(batch.expect("it waits at the gate").unwrap()));
    }
    assert_eq!(batches.len(), 1, "it waits at the gate holding rows of its second batch");

    let mut line = ledger.holder();
    {
        let mut draw = std::pin::pin!(line.draw(Position::in_file(0), nonzero(1)));
        assert!(draw.as_mut().poll(&mut cx).is_pending(), "the line waits on the park");
        source.open.store(true, Ordering::SeqCst);
        assert!(settled_poll(&mut stream).is_pending(), "it parks, yielding nothing");
        assert_eq!((ledger.parked(), source.parked.now.load(Ordering::SeqCst)), (1, 1));
        let kept = scheduled - ledger.returned();
        match long {
            0 => assert_eq!(kept, 0, "a batch of integers keeps nothing it was lent"),
            long => {
                assert!(kept > 0 && kept.is_multiple_of(long), "its batch keeps its values: {kept}")
            }
        }
        assert_eq!(reads_held() - before_the_stream, 0, "parked, it holds no read");
        assert_eq!(draw.poll(&mut cx), Poll::Ready(Admission::Held));
    }
    line.release();
    loop {
        match settled_poll(&mut stream) {
            Poll::Ready(Some(batch)) => batches.push(owned(batch.unwrap())),
            Poll::Ready(None) => break,
            Poll::Pending => panic!("the released line let it go"),
        }
    }
    assert_eq!(batches, want, "cut where an unlimited ledger cuts");
    assert_eq!((ledger.parked(), source.parked.now.load(Ordering::SeqCst)), (0, 0));
}

/// `batch` holding none of the reads its views point into, as a test keeping
/// it must, or the reads it holds are counted against the stream (`KD171`).
fn owned(batch: RecordBatch) -> RecordBatch {
    let columns = batch
        .columns()
        .iter()
        .map(|column| match column.as_string_view_opt() {
            Some(text) => Arc::new(text.gc()) as ArrayRef,
            None => Arc::clone(column),
        })
        .collect();
    RecordBatch::try_new(batch.schema(), columns).unwrap()
}

/// [`parks_keeping_its_batch`] over integers, which take no view.
#[tokio::test]
async fn a_sub_stream_asked_to_park_keeps_its_batch() {
    parks_keeping_its_batch("integer", |row| row.to_string(), 4, 0).await;
}

/// [`parks_keeping_its_batch`] over text past a view's inline twelve bytes,
/// read in chunks holding several rows whole, so its batch views the reads
/// it parks between and re-owns them, keeping their nineteen bytes each.
#[tokio::test]
async fn a_sub_stream_asked_to_park_re_owns_its_views() {
    parks_keeping_its_batch("text", |row| format!("the value of row {row:02}"), 64, 19).await;
}
