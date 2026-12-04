//! **An `INSERT` run the map holds, read again** (`docs/design/decisions.md`,
//! "D184"): from its first statement, under the setting its tag records and
//! numbering lines from its address's, its rows recorded as the pass that
//! mapped it recorded them ([`OpenRun`], "D182"), and its checkpoints placed
//! by the size the read gathers at ("D181").

use pgdt_core::{BlockHeader, Error, Result};
use pgdt_dump::internal::Drawing;
use pgdt_dump::{ChunkedScanner, Event, RunEnd, Scanner, StatementStart};
use pgdt_model::{Block, BlockRecord, DumpMetadata, RowSyntax, UnreadStatement};

use crate::context::ReadContext;
use crate::forward::cancelled_read;
use crate::open::{OpenBlock, OpenRun, Policy, Reread, open, open_run};

/// **Read every row of the run `block` again**, as a mapping pass reads it —
/// on one loop, never offered to the interior — from its first `INSERT INTO`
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
/// a run no longer reading as its record says — its statement elsewhere, its
/// end, its tuples, its columns, its longest hold, its largest row excess or
/// its first statement a read cannot take — is `moved`'s refusal. A field PostgreSQL refuses fails
/// the read at its statement's end, as it fails the pass ("D183").
pub(super) async fn reread_run(
    ctx: &ReadContext<'_>,
    (metadata, database): (Option<&DumpMetadata>, Option<&str>),
    block: &Block,
    reread: Reread<'_>,
    moved: impl Fn() -> Error,
) -> Result<Option<BlockRecord>> {
    let RowSyntax::Insert { strings } = block.syntax else {
        unreachable!("a run's re-read is handed a run");
    };
    let address = block.address;
    let opening =
        |header: &BlockHeader, at| open(header, at, metadata, database, Policy::Rereads(reread));
    if address.end_offset == address.data_offset {
        let OpenBlock { recorder, .. } =
            opening(&block.header, (address.data_offset, address.line));
        return recorder.finish(&block.header, 0, address.end_offset, None).map(Some);
    }
    let group_size = match reread {
        Reread::Gathers(plan, _) => Some(plan.group_size),
        Reread::Checks(_) | Reread::Censuses => None,
    };
    let scanner = Scanner::resume(address.data_offset, None, strings, address.line);
    // To the source's end, not the recorded one: where the run ends is the
    // first line after it that does not continue it, which a run grown past
    // its record continues.
    let mut chunked = ChunkedScanner::to_source_end(scanner, ctx.extent, ctx.scan.read);
    #[cfg(feature = "introspect")]
    chunked.place(pgdt_core::internal::Reader::Backfill);
    let mut holder = ctx.ledger.holder();
    let mut run: Option<OpenRun> = None;
    loop {
        if ctx.cancel.is_cancelled() {
            return Ok(None);
        }
        let drawing = Some(Drawing::held(&mut holder).parking());
        let mut chunk = match chunked.next_chunk_folding(ctx.source, None, drawing).await {
            Ok(chunk) => chunk,
            // The check above, reached through the read ([`cancelled_read`]).
            Err(e) if cancelled_read(&e, ctx.cancel) => return Ok(None),
            Err(e) => return Err(e),
        };
        while let Some(event) = chunk.next_event()? {
            match event {
                Event::RunStart(start) => {
                    let named = (start.schema.as_ref(), &start.table);
                    let header = (block.header.schema.as_ref(), &block.header.table);
                    if run.is_some() || start.offset != address.data_offset || named != header {
                        return Err(moved());
                    }
                    let declared = open_run(&start.qualified_name(), metadata, database);
                    if let Some(size) = group_size {
                        chunk.gather_run(size);
                    }
                    chunk.declare_run(declared);
                    run = Some(OpenRun::new(&start));
                }
                Event::RunTuple(tuple) => {
                    if let (Some(run), Some(row)) = (&mut run, chunk.run_row()) {
                        run.tuple(&tuple, row, || chunk.run_columns(), opening);
                    }
                }
                Event::RunStatementEnd(end) => {
                    if let Some(run) = &mut run {
                        run.statement_end(&end)?;
                    }
                }
                Event::RunEnd(end) => {
                    let Some(run) = run.take().filter(|_| reads_as_recorded(block, &end)) else {
                        return Err(moved());
                    };
                    let record = run.finish(&end, opening)?;
                    let (data, line) = (address.data_offset, address.line);
                    let checkpoints =
                        end.checkpoints.iter().map(|checkpoint| checkpoint.in_block(data, line));
                    return Ok(Some(BlockRecord { checkpoints: checkpoints.collect(), ..record }));
                }
                // The bytes at its address open no run.
                _ => return Err(moved()),
            }
        }
        if chunked.at_end() {
            return Err(moved());
        }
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
