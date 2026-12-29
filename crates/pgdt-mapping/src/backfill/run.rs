//! **An `INSERT` run the map holds, read again** (`docs/design/decisions.md`,
//! "D184"), **or one it lists, read for the first time** ("D302"): from its
//! first statement, under the setting its tag records and numbering lines
//! from its address's, its rows recorded as the mapping pass records a run's
//! ([`OpenRun`], "D182"), and its checkpoints placed by the size the read
//! gathers at ("D181").

use std::sync::Arc;

use bytes::Bytes;
use pgdt_core::{Error, Result};
use pgdt_dump::internal::{DeclaredColumn, Drawing, FieldFold, ReadsChunks, finish_run};
use pgdt_dump::{ChunkedScanner, Event, RunEnd, Scanner, StatementStart};
use pgdt_io::internal::ReaderThread;
use pgdt_io::{BlockingRead, Holder};
use pgdt_model::{Block, BlockRecord, DumpMetadata, RowSyntax, UnreadBlock, UnreadStatement};
use tokio_util::sync::CancellationToken;

use crate::context::ReadContext;
use crate::forward::cancelled_read;
use crate::open::{
    OpenBlock, OpenRun, Opener, Opening, Pass, Reread, open_run, run_group_size, run_observed,
};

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
///
/// Deficiency register: `deficiency: KD268` — one reader reads it whatever the
/// run's count, over every dump, where a `COPY` block read again is offered to
/// the fold (`crate::interior`). **(c) unowned**; promoted by a back-fill of a
/// large `--inserts` dump. Closing it offers the run as the mapping pass does
/// (`scan_run`), what the fold answers then held to the record.
pub(super) async fn reread_run(
    ctx: &ReadContext<'_>,
    (metadata, database): (Option<&Arc<DumpMetadata>>, Option<&str>),
    block: &Block,
    reread: Reread<'_>,
    moved: impl Fn() -> Error,
) -> Result<Option<BlockRecord>> {
    let address = &block.address;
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
    let observed = !matches!(reread, Reread::Censuses);
    // Its start is refused unless it names the block's table.
    let declared = open_run(&block.header.qualified_name(), metadata.map(Arc::as_ref), database);
    let told = Told { opening, declared, group_size, observed };
    let reading = RunReading::new(ctx, &block.unread(), told).held_to(block.clone());
    Ok(match read_run(ctx, reading, moved).await? {
        Some(Read::Run(_, record)) => Some(*record),
        Some(Read::NoStatement) => unreachable!("a run held to its record reads as it says"),
        None => None,
    })
}

/// **Read every row of the run `block`, which no pass has read**, as
/// [`reread_run`] reads one again and as `pass` maps one: its block opened,
/// its rows observed and its checkpoints placed as the pass's are, its
/// columns those the read founds. A run at whose start no statement opens,
/// but blank lines to a comment or the source's end, holds no row, and its
/// block spans no bytes. `None` is the token stopping it; a start opening a
/// run of another table, or anything else, is `moved`'s refusal.
pub(super) async fn read_unread_run(
    ctx: &ReadContext<'_>,
    (metadata, database): (Option<&Arc<DumpMetadata>>, Option<&str>),
    block: &UnreadBlock,
    pass: Pass<'_>,
    moved: impl Fn() -> Error,
) -> Result<Option<Block>> {
    let opening = Opener::maps(pass).within(metadata.cloned(), database.map(str::to_owned));
    let table = block.header.qualified_name();
    let declared = open_run(&table, metadata.map(Arc::as_ref), database);
    let group_size = run_group_size(&block.header, declared.as_deref(), pass);
    let observed = run_observed(group_size, pass);
    let told = Told { opening: Arc::clone(&opening), declared, group_size, observed };
    let UnreadBlock { syntax, mut header, partition_root, start } = block.clone();
    let (end, record) = match read_run(ctx, RunReading::new(ctx, block, told), moved).await? {
        None => return Ok(None),
        Some(Read::Run(end, record)) => {
            header.columns = end.columns.unwrap_or(header.columns);
            (end.end_offset, *record)
        }
        Some(Read::NoStatement) => {
            let OpenBlock { recorder, .. } = opening(&header, (start.data(), start.line));
            (start.data_offset, recorder.finish(&header, 0, start.data_offset, None)?)
        }
    };
    let (address, record) = (start.ending(end, end), Arc::new(record));
    Ok(Some(Block { syntax, header, partition_root, address, record }))
}

/// **The run `reading` holds read, on a thread of its own**
/// (`docs/design/decisions.md`, "D281"): each chunk's events scanned there,
/// the next read and drawn for in the same job and scanned on where that
/// draw waits on nothing ([`RunReading::scan_on`]), a draw that waits awaited
/// here, `reading` carried to the thread with each job and back. `None` is
/// the token stopping it.
pub(super) async fn read_run(
    ctx: &ReadContext<'_>,
    mut reading: Box<RunReading>,
    moved: impl Fn() -> Error,
) -> Result<Option<Read>> {
    #[cfg(feature = "introspect")]
    reading.chunked.place(pgdt_core::internal::Reader::Backfill);
    let thread = ReaderThread::new(ctx.source, BACKFILL_READER);
    let _scanning = reading.told.observed.then(|| ctx.source.holdings().scanning());
    loop {
        if ctx.cancel.is_cancelled() {
            return Ok(None);
        }
        // Either failing as a cancelled read is the check above, reached
        // through the read ([`cancelled_read`]).
        let (read, mut bytes, absorbing) =
            match ChunkedScanner::read_on(reading, &thread, true).await {
                Ok(read) => read,
                Err(e) if cancelled_read(&e, ctx.cancel) => return Ok(None),
                Err(e) => return Err(e),
            };
        reading = read;
        let RunReading { chunked, holder, .. } = &mut *reading;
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
                let outcome = reading.scan_on(bytes, next, &cancel);
                (reading, outcome)
            })
            .await?;
        reading = scanned;
        match outcome? {
            Scanned::Out => {}
            Scanned::Read(read) => return Ok(Some(read)),
            Scanned::Moved => return Err(moved()),
        }
        if reading.chunked.at_end() {
            // Nothing but blank lines to the source's end.
            return match reading.holds_none() {
                true => Ok(Some(Read::NoStatement)),
                false => Err(moved()),
            };
        }
    }
}

/// What a read of a run finds at its start.
pub(super) enum Read {
    /// Its statements, read to the run's end: where that is, and the record
    /// its rows were finished into.
    Run(Box<RunEnd>, Box<BlockRecord>),
    /// No statement, where no record says there is one.
    NoStatement,
}

/// What a run's start is told, as the read's caller settled it.
pub(super) struct Told {
    /// What opens its block at its first row.
    pub(super) opening: Opening,
    /// What its table declares, handed to the scanner at its start.
    pub(super) declared: Option<Vec<DeclaredColumn>>,
    /// The size its rows are gathered at, which places its checkpoints.
    pub(super) group_size: Option<u64>,
    /// Whether its rows are gathered or checked, which its source's owner hears
    /// while they are scanned ([`Holdings::scanning`](pgdt_io::Holdings::scanning)).
    pub(super) observed: bool,
}

/// **What a run's read holds**, carried to its thread with each job and
/// back: its scanner, the run as the map lists it and, read again, as it
/// records it, what records its rows once its start opens it, what its start
/// is told, and its draws.
pub(super) struct RunReading {
    chunked: ChunkedScanner,
    block: UnreadBlock,
    /// The run as the map records it, which a read of it again is held to.
    recorded: Option<Block>,
    run: Option<OpenRun>,
    told: Told,
    holder: Holder,
}

/// Where a job scanning a run's chunk stopped.
enum Scanned {
    /// The chunk's events ran out.
    Out,
    /// The run ended, as its record says where it has one, recorded; or no
    /// statement opens at its start.
    Read(Read),
    /// The bytes no longer read as the record says.
    Moved,
}

impl ReadsChunks for Box<RunReading> {
    /// No row of a run is streamed.
    fn chunked(&mut self) -> (&mut ChunkedScanner, Option<&mut dyn FieldFold>) {
        (&mut self.chunked, None)
    }
}

impl RunReading {
    /// The run `block` read from its first statement under `ctx`, its start
    /// `told` what it is, drawing on `ctx`'s ledger.
    pub(super) fn new(ctx: &ReadContext<'_>, block: &UnreadBlock, told: Told) -> Box<Self> {
        let RowSyntax::Insert { strings } = block.syntax else {
            unreachable!("a run's read is handed a run");
        };
        let scanner = Scanner::resume(block.start.data(), None, strings, block.start.line);
        // To the source's end, not a recorded one: where the run ends is the
        // first line after it that does not continue it, which a run grown past
        // its record continues.
        let chunked = ChunkedScanner::to_source_end(scanner, ctx.extent, ctx.options);
        let (block, holder) = (block.clone(), ctx.ledger.holder());
        Box::new(Self { chunked, block, recorded: None, run: None, told, holder })
    }

    /// This read held to `recorded`, the run as the pass that read it
    /// recorded it: one reading otherwise is moved.
    pub(super) fn held_to(mut self: Box<Self>, recorded: Block) -> Box<Self> {
        self.recorded = Some(recorded);
        self
    }

    /// Whether nothing read so far opens a run no record says is there.
    fn holds_none(&self) -> bool {
        self.recorded.is_none() && self.run.is_none()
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
        let Self { chunked, block, recorded, run, told, .. } = self;
        let Told { opening, declared, group_size, .. } = told;
        let (start, listed) = (block.start.clone(), recorded.is_none());
        let mut chunk = chunked.feed(bytes, None);
        while let Some(event) = chunk.next_event()? {
            match event {
                Event::RunStart(opens) => {
                    let named = (opens.schema.as_ref(), &opens.table);
                    let header = (block.header.schema.as_ref(), &block.header.table);
                    if run.is_some() || opens.offset != start.data_offset || named != header {
                        return Ok(Scanned::Moved);
                    }
                    if let Some(size) = *group_size {
                        chunk.gather_run(size);
                    }
                    chunk.declare_run(declared.take());
                    *run = Some(OpenRun::new(&opens, &start.header()));
                }
                Event::RunTuple(tuple) => {
                    let mut reads = None;
                    if let (Some(run), Some(row)) = (run.as_mut(), chunk.run_row()) {
                        reads = run.tuple(&tuple, row, || chunk.run_columns(), &**opening);
                    }
                    if let Some(reads) = reads {
                        chunk.write_run_rows(reads);
                    }
                }
                Event::RunStatementEnd(end) => {
                    if let Some(run) = run {
                        run.statement_end(&end)?;
                    }
                }
                Event::RunEnd(end) => {
                    let as_recorded =
                        recorded.as_ref().is_none_or(|block| reads_as_recorded(block, &end));
                    let Some(run) = run.take().filter(|_| as_recorded) else {
                        return Ok(Scanned::Moved);
                    };
                    let record = run.finish(&end, &**opening)?;
                    let record = finish_run(record, &end, start.data_offset, start.line);
                    return Ok(Scanned::Read(Read::Run(end, Box::new(record))));
                }
                // Before its first statement, the blank lines a table of no
                // rows leaves; what follows them is another entry's.
                Event::Line(line) if listed && run.is_none() && line.raw.is_empty() => {}
                Event::Line(line) if listed && run.is_none() && line.raw.starts_with(b"--") => {
                    return Ok(Scanned::Read(Read::NoStatement));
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
