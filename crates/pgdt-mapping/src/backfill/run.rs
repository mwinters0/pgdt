//! **An `INSERT` run the map holds, read again** (`docs/design/decisions.md`,
//! "D184"): from its first statement, under the setting its tag records and
//! numbering lines from its address's, its rows recorded as the pass that
//! mapped it recorded them ([`OpenRun`], "D182"), and its checkpoints placed
//! by the size the read gathers at ("D181").

use std::sync::Arc;

use bytes::Bytes;
use pgdt_core::{Error, Result};
use pgdt_dump::internal::{DeclaredColumn, Drawing, FieldFold, ReadsChunks};
use pgdt_dump::{ChunkedScanner, Event, RunEnd, Scanner, StatementStart};
use pgdt_io::internal::ReaderThread;
use pgdt_io::{BlockingRead, Holder};
use pgdt_model::{Block, BlockRecord, DumpMetadata, RowSyntax, UnreadStatement};
use tokio_util::sync::CancellationToken;

use crate::context::ReadContext;
use crate::forward::cancelled_read;
use crate::open::{OpenBlock, OpenRun, Opener, Opening, Reread, open_run};

/// Whose thread a back-fill's reader keeps, as a panicking job names it.
pub(super) const BACKFILL_READER: &str = "a back-fill's reader";

/// **Read every row of the run `block` again**, as a mapping pass reads it —
/// on one thread of its own ([`read_run`]), never offered to the interior —
/// from its first `INSERT INTO`
/// byte to the line ending it, the scanner resumed there under the
/// `standard_conforming_strings` its tag records (D179) and numbering lines
/// from its address's (D180); and answer the record the read finished, its
/// checkpoints those the read placed. Its columns are founded over the DDL
/// `metadata` states for it in `database`, as the pass founded them over the
/// DDL it held there, and its rows are observed as `reread` says, a read
/// gathering at the size it gathers at placing its checkpoints by it, so each
/// group starts at one ("D181"). A run of no statement spans no bytes, and is
/// recorded as one with none read.
///
/// `None` is `ctx`'s token stopping it, by its flag or by a read it dropped;
/// a run no longer reading as its record says — its statement elsewhere or
/// naming another table, its end, its tuples, its columns, its longest hold,
/// its largest row excess, its first statement a read cannot take or its
/// first holding a `\v` — is `moved`'s refusal. A field PostgreSQL refuses fails
/// the read at its statement's end, as it fails the pass ("D183").
pub(super) async fn reread_run(
    ctx: &ReadContext<'_>,
    (metadata, database): (Option<&Arc<DumpMetadata>>, Option<&str>),
    block: &Block,
    reread: Reread<'_>,
    moved: impl Fn() -> Error,
) -> Result<Option<BlockRecord>> {
    let address = block.address;
    let opening = Opener::rereads(reread).within(metadata.cloned(), database.map(str::to_owned));
    if address.end_offset == address.data_offset {
        let OpenBlock { recorder, .. } =
            opening(&block.header, (address.header().at(address.data_offset), address.line));
        return recorder.finish(&block.header, 0, address.end_offset, None).map(Some);
    }
    let group_size = match reread {
        Reread::Gathers(plan, _) => Some(plan.group_size),
        Reread::Checks(_) | Reread::Censuses => None,
    };
    // Its start is refused unless it names the block's table.
    let declared = open_run(&block.header.qualified_name(), metadata.map(Arc::as_ref), database);
    read_run(ctx, Rereading::new(ctx, block, opening, declared, group_size), moved).await
}

/// **The run `rereading` holds read again, on a thread of its own**
/// (`docs/design/decisions.md`, "D281"): each chunk's events scanned there,
/// the next read and drawn for in the same job and scanned on where that
/// draw waits on nothing ([`Rereading::scan_on`]), a draw that waits awaited
/// here, `rereading` carried to the thread with each job and back. Answers
/// as [`reread_run`] does.
pub(super) async fn read_run(
    ctx: &ReadContext<'_>,
    mut rereading: Box<Rereading>,
    moved: impl Fn() -> Error,
) -> Result<Option<BlockRecord>> {
    #[cfg(feature = "introspect")]
    rereading.chunked.place(pgdt_core::internal::Reader::Backfill);
    let thread = ReaderThread::new(ctx.source.as_ref(), BACKFILL_READER);
    loop {
        if ctx.cancel.is_cancelled() {
            return Ok(None);
        }
        // Either failing as a cancelled read is the check above, reached
        // through the read ([`cancelled_read`]).
        let (read, mut bytes, absorbing) =
            match ChunkedScanner::read_on(rereading, &thread, true).await {
                Ok(read) => read,
                Err(e) if cancelled_read(&e, ctx.cancel) => return Ok(None),
                Err(e) => return Err(e),
            };
        rereading = read;
        let Rereading { chunked, holder, .. } = &mut *rereading;
        let drawing = Drawing::held(holder).parking();
        let absorbing = absorbing.expect("a read loop drawing measures its draw");
        match chunked.draw_on(drawing, &thread, &mut bytes, absorbing).await {
            Ok(()) => {}
            Err(e) if cancelled_read(&e, ctx.cancel) => return Ok(None),
            Err(e) => return Err(e),
        }
        let cancel = ctx.cancel.clone();
        let (scanned, outcome) = thread
            .run_reading(move |next| {
                let outcome = rereading.scan_on(bytes, next, &cancel);
                (rereading, outcome)
            })
            .await?;
        rereading = scanned;
        match outcome? {
            Scanned::Out => {}
            Scanned::Read(record) => return Ok(Some(*record)),
            Scanned::Moved => return Err(moved()),
        }
        if rereading.chunked.at_end() {
            return Err(moved());
        }
    }
}

/// **What a run's re-read holds**, carried to its thread with each job and
/// back: its scanner, the run as the map records it, what records its rows
/// once its start opens it, what opens its block, what its start is told, and
/// its draws.
pub(super) struct Rereading {
    chunked: ChunkedScanner,
    /// The run as the map records it, which the read is held to.
    block: Block,
    run: Option<OpenRun>,
    opening: Opening,
    /// What its table declares, handed to the scanner at its start.
    declared: Option<Vec<DeclaredColumn>>,
    /// The size its rows are gathered at, which places its checkpoints.
    group_size: Option<u64>,
    holder: Holder,
}

/// Where a job scanning a run's chunk stopped.
enum Scanned {
    /// The chunk's events ran out.
    Out,
    /// The run ended as its record says, recorded.
    Read(Box<BlockRecord>),
    /// The bytes no longer read as the record says.
    Moved,
}

impl ReadsChunks for Box<Rereading> {
    /// No row of a run is streamed.
    fn chunked(&mut self) -> (&mut ChunkedScanner, Option<&mut dyn FieldFold>) {
        (&mut self.chunked, None)
    }
}

impl Rereading {
    /// The run `block` read from its first statement under `ctx`, each block
    /// it records opened by `opening`, drawing on `ctx`'s ledger.
    pub(super) fn new(
        ctx: &ReadContext<'_>,
        block: &Block,
        opening: Opening,
        declared: Option<Vec<DeclaredColumn>>,
        group_size: Option<u64>,
    ) -> Box<Self> {
        let RowSyntax::Insert { strings } = block.syntax else {
            unreachable!("a run's re-read is handed a run");
        };
        let address = block.address;
        let data = address.header().at(address.data_offset);
        let scanner = Scanner::resume(data, None, strings, address.line);
        // To the source's end, not the recorded one: where the run ends is the
        // first line after it that does not continue it, which a run grown past
        // its record continues.
        let chunked = ChunkedScanner::to_source_end(scanner, ctx.extent, ctx.scan.read);
        let (block, holder) = (block.clone(), ctx.ledger.holder());
        Box::new(Self { chunked, block, run: None, opening, declared, group_size, holder })
    }

    /// **Scan `bytes` on the run's thread, and on into each next chunk whose
    /// draw waits on nothing**: [`scan`](Self::scan) until its events run
    /// out, then the next chunk read through `read`, its source's read on
    /// this thread, and drawn for here ([`ChunkedScanner::draw_here`]) where
    /// `cancel` has not fired — one job until the run ends, the source's,
    /// a declined read or a draw that would wait, park or give up
    /// (`docs/design/decisions.md`, "D281").
    fn scan_on(
        self: &mut Box<Self>,
        mut bytes: Bytes,
        read: Option<&dyn BlockingRead>,
        cancel: &CancellationToken,
    ) -> Result<Scanned> {
        loop {
            let scanned = self.scan(bytes)?;
            if !matches!(scanned, Scanned::Out) || self.chunked.at_end() {
                return Ok(scanned);
            }
            ChunkedScanner::read_here(self, read, true);
            if cancel.is_cancelled() {
                return Ok(scanned);
            }
            let Self { chunked, holder, .. } = &mut **self;
            match chunked.draw_here(Drawing::held(holder).parking()) {
                Some(drawn) => bytes = drawn,
                None => return Ok(scanned),
            }
        }
    }

    /// **Scan `bytes` on the run's thread**, read and drawn for, until its
    /// events run out or the run ends.
    fn scan(&mut self, bytes: Bytes) -> Result<Scanned> {
        let Self { chunked, block, run, opening, declared, group_size, .. } = self;
        let address = block.address;
        let mut chunk = chunked.feed(bytes, None);
        while let Some(event) = chunk.next_event()? {
            match event {
                Event::RunStart(start) => {
                    let named = (start.schema.as_ref(), &start.table);
                    let header = (block.header.schema.as_ref(), &block.header.table);
                    if run.is_some() || start.offset != address.data_offset || named != header {
                        return Ok(Scanned::Moved);
                    }
                    if let Some(size) = *group_size {
                        chunk.gather_run(size);
                    }
                    chunk.declare_run(declared.take());
                    *run = Some(OpenRun::new(&start, &address.header()));
                }
                Event::RunTuple(tuple) => {
                    if let (Some(run), Some(row)) = (run.as_mut(), chunk.run_row()) {
                        run.tuple(&tuple, row, || chunk.run_columns(), &**opening);
                    }
                }
                Event::RunStatementEnd(end) => {
                    if let Some(run) = run {
                        run.statement_end(&end)?;
                    }
                }
                Event::RunEnd(end) => {
                    let Some(run) = run.take().filter(|_| reads_as_recorded(block, &end)) else {
                        return Ok(Scanned::Moved);
                    };
                    let record = run.finish(&end, &**opening)?;
                    let (data, line) = (address.data_offset, address.line);
                    let checkpoints =
                        end.checkpoints.iter().map(|checkpoint| checkpoint.in_block(data, line));
                    let record = BlockRecord { checkpoints: checkpoints.collect(), ..record };
                    return Ok(Scanned::Read(Box::new(record)));
                }
                // The bytes at its address open no run.
                _ => return Ok(Scanned::Moved),
            }
        }
        Ok(Scanned::Out)
    }
}

/// Whether the run `end` closes reads as `block`'s record says it did: what
/// the pass that mapped it measured of its bytes, which a re-read finding
/// otherwise is reading other bytes than its map describes.
fn reads_as_recorded(block: &Block, end: &RunEnd) -> bool {
    let (data, line, record) = (block.address.data_offset, block.address.line, &block.record);
    let in_block = |at: StatementStart| at.in_block(data, line);
    let unread =
        end.unread.map(|(at, construct)| UnreadStatement { line: in_block(at), construct });
    end.end_offset == block.address.end_offset
        && end.row_count == record.row_count
        && end.columns.as_ref() == Some(&block.header.columns)
        && end.longest_line.map(|line| line.in_block(data)) == record.longest_line
        && end.row_excess.map(|excess| excess.in_block(data)) == record.row_excess
        && unread == record.unread_statement
        && end.vertical_tab.map(in_block) == record.vertical_tab_statement
}
