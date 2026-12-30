//! How a replay is cut into sub-streams: the pieces a caller's parallelism
//! and the source allow, and their grouping into byte-balanced runs.

use std::collections::BTreeMap;
use std::ops::Range;

use pgdt_dump::internal::block_source;
use pgdt_io::{
    BatchSpan, DEFAULT_MEMORY_BUDGET, OpenedDump, OwnedSource, Parallelism, Partitioning,
    RetainedUnit, RowWork,
    internal::{cut, worker_count},
};
use pgdt_model::{Archive, Block, BlockId};

use super::segment::{Segment, on_checkpoints};
use crate::stream::note::PlanNote;

/// **What each block of a plan is read through**, its own source
/// ([`block_source`]), settled once so every piece of a block reads the one
/// its advice was asked of (`docs/design/decisions.md`, "D299") — and the
/// file's, which the arrangement was carved by, each paired with the owner of
/// what the readers of all of them hold, which every sub-stream registers
/// with.
#[derive(Clone)]
pub(in crate::stream) struct BlockSources {
    file: OwnedSource,
    pub(super) blocks: BTreeMap<BlockId, OwnedSource>,
    /// Whether the dump is a plain one: no archive, and its file not
    /// compressed.
    plain: bool,
}

impl BlockSources {
    /// What each of `matches` is read through in the dump `file` reads,
    /// `archive` its map's where it is one, or why one is not read.
    pub(in crate::stream) fn new(
        file: &OwnedSource,
        archive: Option<&Archive>,
        matches: &[Block],
    ) -> pgdt_core::Result<Self> {
        let own = |block: &Block| {
            let start = block.address.start();
            Ok((start.id(), block_source(file, archive, &start)?))
        };
        let blocks = matches.iter().map(own).collect::<pgdt_core::Result<_>>()?;
        let plain = archive.is_none() && !file.dump().is_compressed();
        Ok(Self { file: file.clone(), blocks, plain })
    }

    /// The file's.
    pub(in crate::stream) fn file(&self) -> &OwnedSource {
        &self.file
    }

    /// The source `block` is read through, one of the plan's.
    pub(in crate::stream) fn of(&self, block: &BlockId) -> &OwnedSource {
        self.blocks.get(block).expect("a block read is one its plan was made over")
    }

    /// How each of `matches`, the plan's blocks, may be cut for a replay
    /// reading `chunk` bytes at a time under `budget`, as its own source
    /// advises. Nothing is announced to one, a plan leaving the source as the
    /// runs reading it have it (`docs/design/decisions.md`, "D7").
    fn advice(&self, matches: &[Block], chunk: usize, budget: u64) -> Vec<Partitioning> {
        let of = |block: &Block| {
            let address = &block.address;
            let data = address.data_offset..address.end_offset;
            self.of(&address.id()).partitions(data, chunk, budget)
        };
        matches.iter().map(of).collect()
    }

    /// **The span a replay of these blocks reading `chunk` bytes at a time
    /// holds through each batch, stated at `stated`**: the one the arrangement
    /// is carved holding ([`span_term`]) and the plan derives its own from
    /// ([`plan_partitions`]), so both narrow a lone reader over a plain dump
    /// and over nothing else (`docs/design/decisions.md`, "D84").
    fn batch_span(&self, chunk: usize, stated: usize) -> BatchSpan {
        BatchSpan::new(chunk as u64, stated as u64).narrowing_one(self.plain)
    }
}

/// Whether this source is a compressed one that *could* be read a
/// block at a time and is not, because the budget in force leaves no room to
/// hold a whole block ([`pgdt_io::Partitioning`], and
/// `docs/design/decisions.md`, "D15").
///
/// **Read off `partitions()`, asked under the plan's own chunk and
/// budget**: a source holding a compression index with more than one pallet
/// and still advising a *single* partition over the whole of it has declined.
/// The recourse the message names is the source's to state too
/// ([`pgdt_io::ByteRangeSource::parcel_decode_bytes`]). **Asked over the
/// whole file**, since a query whose rows all sit inside one compressed block
/// would be advised one partition on the parcel path too. `None` for every
/// plain source, for a file of one pallet, which either path reads with one
/// reader, for one whose writer or whose first pass's budget left it few places
/// to read from (`pgdt_io::CompressionIndex::few_places`), which is already
/// `DiagnosticKind::NonSeekableCompressedSource`, so the two never fire
/// together, and for an incomplete index, whose source is a first
/// pass advising one partition whatever the budget ([`compressed_first_pass`]).
fn compressed_parcel_path_declined(
    source: &OwnedSource,
    chunk: usize,
    parallelism: Parallelism,
) -> Option<PlanNote> {
    let index = source.dump().compression_index()?;
    if !index.is_complete() || !index.is_seekable() || index.pallet_count() < 2 {
        return None;
    }
    // The budget the replay will read under, which is what the source compares
    // its reader against: a caller that stated no number leaves every pool on
    // this one.
    let memory_bytes = parallelism.budget_bytes();
    let advice = source.partitions(0..index.uncompressed_size(), chunk, memory_bytes);
    if advice.max_partitions() != Some(1) {
        return None;
    }
    Some(PlanNote::compressed_parcel_path_declined(
        index.codec(),
        index.pallet_count(),
        index.largest_parcel(),
        // What a reader of this file would have held on the path it declined.
        // The fallback is unreachable, but nothing in the trait obliges the
        // two answers to agree.
        source.parcel_decode_bytes(chunk).unwrap_or(0),
        memory_bytes,
        Parallelism::allowance_raises_budget(
            source.default_worker_memory(chunk, RowWork::Replayed),
            memory_bytes,
        ),
    ))
}

/// Whether this dump is a compressed one still building its index — a
/// gzip, lz4 or zstd first pass, its index stopping short of the file's end — and so read
/// with one reader until a read reaches it, whatever the budget
/// (`PlanNoteKind::CompressedFirstPass`). Read off the index the dump
/// answers when the plan is made, so a cold query whose mapping pass reached
/// the end, the pass having handed over to the indexed source, says nothing.
fn compressed_first_pass(dump: &OpenedDump) -> Option<PlanNote> {
    dump.in_first_pass().map(PlanNote::compressed_first_pass)
}

/// Split `matches` into the pieces `parallelism` and the source between them
/// allow, then group those pieces into sub-streams — each internally in file
/// order, and the groups themselves in file order, so concatenating them is
/// the serial replay (`docs/design/decisions.md`, "D51").
///
/// Never empty: a table with no blocks at all is one sub-stream that yields
/// nothing, as a serial replay of it does.
///
/// **`max_source_span` is the second term the stated budget is solved against,
/// not a separate cap of its own** (`docs/design/decisions.md`, "D4"). What one
/// sub-stream costs the caller is its held
/// batch's pin (`max_source_span`, rounded out to the retained unit) *on top
/// of* what the source charges a concurrent reader for decoding
/// (`partition_bytes`) — a discovery worker pays only the second, but a
/// query's sub-stream is handed its batch and pays both, which is why this
/// charge is not `worker_count`'s own to know and is computed here rather
/// than folded into that function. A caller who left the span unbounded
/// (`None`) has already opted out of a batch-size bound, so the charge falls
/// back to the decode footprint alone — the same answer a discovery worker's
/// call gets.
///
/// **And that second term is derived, not taken** ([`BatchSpan::derived`];
/// `docs/design/decisions.md`, "D84"): the stated span is a ceiling, and a
/// budget that cannot seat `jobs` readers beside it narrows the span before it
/// cuts the count, stopping at `chunk_size` — the length this caller's replay
/// will announce to the source, and so the unit a batch actually pins. One
/// reader is narrowed so over a plain dump alone. The
/// arrangement handed in was carved holding that span already
/// ([`span_term`]), so the span narrows only where the allowance itself is
/// short of the readers at whole spans. The
/// third return value is the span charged — the stated one where none was,
/// every block's advice retaining by partition — which the caller writes back onto
/// the sub-streams' own `QueryOptions` so the batches are the size the plan
/// was solved for.
///
/// **The span is charged per source, not universally**, because the second
/// term is honest for one source shape and double-counts for the other: a
/// source retaining by the read chunk pins bytes `partition_bytes` never
/// charged for, and one retaining by the partition pins bytes it did
/// (`pgdt_io::RetainedUnit`). So the term is added only where the advice
/// says [`pgdt_io::RetainedUnit::ReadChunk`], and where it is not, the note
/// below reads back `None` rather than a number that was never charged. An
/// **empty** `matches` has no advice to read, so it keeps the charge: nothing
/// runs either way, and the arm that says nothing is the one that charges
/// more.
///
/// **The second return value is the plan's own notes: at most one naming why
/// `workers` came up short of `parallelism.jobs()`, at most one naming a
/// compressed source still building its index ([`compressed_first_pass`]) or
/// else one that declined the parcel path under this budget
/// ([`compressed_parcel_path_declined`]), at most one naming a budget that
/// affords less than a single reader ([`PlanNoteKind::AllocationBelowFloor`](crate::stream::note::PlanNoteKind::AllocationBelowFloor)),
/// and at most one naming a batch span narrowed below what the caller stated
/// ([`PlanNoteKind::BatchSpanNarrowed`](crate::stream::note::PlanNoteKind::BatchSpanNarrowed)).**
/// Empty on every path that limits nothing, so a caller need not special-case
/// "nothing to say" — though an empty `matches`, still charged its span, can
/// name a count the budget cut. The fourth is each block's advice, which a cut
/// made again at a dynamic filter's first poll cuts by ([`cut_blocks`]).
///
/// **What these sub-streams buy is the caller's to collect**: they run
/// concurrently only where every one is polled, as a DataFusion scan polls its
/// partitions, and `pgdt query`'s in-order merge reads one at a time past its
/// first round (`KD57`).
///
/// Deficiency register: `deficiency: KD23` — a piece here is wider than one
/// parcel, so a held batch's `max_source_span` can pin several decoded
/// parcels where [`pgdt_io::RetainedUnit::Partition`] bills one, whatever the
/// pallets: across pallets, the cut being over a whole `Block` rather than
/// as the leader cuts its pieces, so `BOUNDARIED_PARTITION_PALLETS` does not
/// bound it, and inside a pallet of several parcels, where a first pass's
/// budget left its checkpoints out. **(c) unowned**; promoted by a phase taking
/// up query-path memory. Charging the span on a parcel-path source closes it,
/// reversing `docs/design/decisions.md`, "D46"; cutting as the leader
/// does closes only the part across pallets.
pub(super) fn plan_partitions(
    sources: &BlockSources,
    matches: &[Block],
    kept: &BTreeMap<BlockId, Vec<Range<u64>>>,
    parallelism: Parallelism,
    max_source_span: Option<usize>,
    chunk_size: usize,
) -> (Vec<Vec<Segment>>, Vec<PlanNote>, Option<usize>, Vec<Partitioning>) {
    // **Asked under the chunk and the budget each sub-stream will read its
    // sources under** (`pgdt_dump::internal::announce_read_loop`), since a
    // compressed source decides from them whether it can decode a whole block
    // at all (`ByteRangeSource::partitions`), and a source sizing a reader from
    // its chunk prices this plan's own.
    // A block's own advice is read once per block: the largest per-worker
    // charge among them decides the sub-stream count (`charge` below), the
    // widest footprint what the notes say.
    let advice = sources.advice(matches, chunk_size, parallelism.budget_bytes());
    // What the arrangement was carved by, and what the notes say of the file.
    let source = sources.file();
    let widest = advice.iter().max_by_key(|advice| advice.partition_bytes());
    let footprint = widest.map_or(0, Partitioning::partition_bytes);
    // What the notes below offer, read off the source's cost and the budget
    // it was carved by: both callers carve with this recommendation
    // (`pgdt_io::Arrangement::resolve`).
    let chunk_sized = widest.is_some_and(Partitioning::sized_by_read_chunk);
    let recommended = source.default_worker_memory(chunk_size, RowWork::Replayed);
    let raises = |budget| Parallelism::allowance_raises_budget(recommended, budget);
    let stated_span = charged_span(&advice, max_source_span);
    // The charge the count is solved against: the largest per-worker footprint
    // above, carrying that source's shared pool term, plus this caller's span.
    let charge = advice
        .iter()
        .map(Partitioning::worker_memory)
        .max_by_key(|memory| memory.bytes_per_worker())
        .unwrap_or_default();
    // The span is derived from what the budget leaves once the readers asked
    // for are paid for, so `jobs` readers cost batch size rather than being
    // declined (`docs/design/decisions.md`, "D84").
    let charged_span = stated_span.map(|span| {
        let span = sources.batch_span(chunk_size, span).derived(charge, parallelism);
        usize::try_from(span).unwrap_or(usize::MAX)
    });
    // A span is on the chunk floor where it equals the chunk: the derived span
    // is the stated one where the budget affords it or a lone reader is over
    // anything but a plain dump, else
    // `min(stated, max(room, chunk))`, which is the chunk only where the room
    // is at most the chunk and the stated span at least it, or where the
    // stated span is the chunk, so a smaller
    // chunk lowers it wherever the count note below fires, the room being
    // below the chunk there. A span stated below the chunk is charged as
    // stated, and a smaller chunk moves nothing of it.
    let span_on_chunk = charged_span == Some(chunk_size);
    let charge = match charged_span {
        Some(span) => charge.plus_per_worker(span as u64),
        None => charge,
    };
    let workers = worker_count(parallelism, charge).max(1);
    let requested = parallelism.jobs();
    // A first pass, or else the decline, comes first because it is the wider
    // fact: how every read of this file is served, where the count below is
    // how many readers there are. The two never fire together.
    let mut notes: Vec<PlanNote> = compressed_first_pass(source.dump())
        .or_else(|| compressed_parcel_path_declined(source, chunk_size, parallelism))
        .into_iter()
        .collect();
    // **Below one reader's worth the floors decide**, and say so in this note,
    // the count note below firing beside it only where fewer readers are planned
    // than `requested`: a compressed file read in pieces can still seat several
    // over several blocks, each block's own advice costing less.
    // Charged against one reader's whole charge as its source recommends it,
    // its decode included ("D288"), or the footprint where it recommends none,
    // rather than the whole charge: the span term puts an ordinary plain
    // `query` at the default budget over the line (`docs/design/decisions.md`,
    // "D3").
    let one_reader =
        recommended.filter(|memory| !memory.is_zero()).map_or(footprint, |memory| memory.at(1));
    if let Some(memory_bytes) = parallelism.memory_bytes()
        && one_reader > 0
        && memory_bytes < one_reader
    {
        notes.push(PlanNote::allocation_below_floor(
            one_reader,
            memory_bytes,
            raises(memory_bytes),
            chunk_sized,
        ));
    }
    // **Said whenever the span moved, not only where the count fell short**:
    // the span is a number the caller stated on its own `QueryOptions`, so a
    // plan that charged a smaller one has not delivered what was asked for.
    if let (Some(memory_bytes), Some(stated), Some(planned)) =
        (parallelism.memory_bytes(), stated_span, charged_span)
        && planned < stated
    {
        notes.push(PlanNote::batch_span_narrowed(
            stated as u64,
            planned as u64,
            workers,
            memory_bytes,
            raises(memory_bytes),
            chunk_sized,
            requested > 1,
        ));
    }
    if let Some(memory_bytes) = parallelism.memory_bytes()
        && workers < requested
    {
        notes.push(PlanNote::parallelism_budget_limited(
            requested,
            workers,
            footprint,
            charged_span.map(|span| span as u64),
            memory_bytes,
            raises(memory_bytes),
            // The chunk moves the charge through either term: the reader's
            // cost where the source sizes it from the chunk, and the span
            // where it sits on the chunk floor. A span stated below the chunk
            // is charged as stated and moves with nothing here.
            chunk_sized || span_on_chunk,
        ));
    }

    let groups = cut_blocks(matches, kept, &advice, workers);
    (groups, notes, charged_span.or(max_source_span), advice)
}

/// Cut `matches` — each whole, or the runs of row groups `kept` holds of it —
/// into the pieces each block's `advice` permits, and group them into at most
/// `workers` sub-streams ([`distribute`]), byte-balanced over what they read.
/// An `INSERT` run is cut at its checkpoints ([`on_checkpoints`]); a block
/// whose statistics keep none of its groups is not read
/// ([`crate::prune::BlockPruning::kept`]), and what is read of one its source
/// advises for one reader goes to one sub-stream
/// ([`Partitioning::by_one_reader`]).
pub(in crate::stream) fn cut_blocks(
    matches: &[Block],
    kept: &BTreeMap<BlockId, Vec<Range<u64>>>,
    advice: &[Partitioning],
    workers: usize,
) -> Vec<Vec<Segment>> {
    // What one sub-stream reads together: a piece, or every piece of a block
    // that is one reader's.
    let mut shares: Vec<Vec<Segment>> = Vec::new();
    for (block, advice) in matches.iter().zip(advice) {
        let mut segments = Vec::new();
        let want = match advice.max_partitions() {
            Some(max) => workers.min(max),
            None => workers,
        };
        // A pruned block's runs are cut instead of its data, each into a
        // share of `want` proportional to its bytes, so the readers are
        // balanced over what remains to be read.
        let Some(runs) = kept.get(&block.address.id()) else {
            // The **data** range is what is cut, not `[header_offset, …)`: a
            // cut inside the header line would give the first piece no rows.
            // The first piece is then extended back over the header, its
            // schema's source.
            let data = block.address.data_offset..block.address.end_offset;
            let pieces = on_checkpoints(block, cut(data, advice, want));
            for (i, piece) in pieces.into_iter().enumerate() {
                let start = if i == 0 { block.address.header_offset } else { piece.start };
                segments.push(Segment::over(block, start..piece.end));
            }
            share(&mut shares, segments, advice);
            continue;
        };
        let remaining: u64 = runs.iter().map(|run| run.end - run.start).sum();
        for run in runs {
            let share = (want as u64 * (run.end - run.start)).div_ceil(remaining.max(1));
            let share = usize::try_from(share).unwrap_or(want).clamp(1, want);
            // A run starting on the header's LF is cut from the first data
            // byte, for the reason the whole block's data range is.
            let from = run.start.max(block.address.data_offset);
            for piece in on_checkpoints(block, cut(from..run.end, advice, share)) {
                let start = if piece.start == from { run.start } else { piece.start };
                segments.push(Segment::over(block, start..piece.end));
            }
        }
        share(&mut shares, segments, advice);
    }
    distribute(shares, workers)
}

/// Add a block's `segments` to `shares`: one share where its `advice` is one
/// reader's, and one each otherwise.
fn share(shares: &mut Vec<Vec<Segment>>, segments: Vec<Segment>, advice: &Partitioning) {
    match advice.is_one_readers() {
        true if segments.is_empty() => {}
        true => shares.push(segments),
        false => shares.extend(segments.into_iter().map(|segment| vec![segment])),
    }
}

/// **The span a sub-stream's batch is charged beside its reader, where the
/// advice says it is charged at all**: the stated span over a source
/// retaining by the read chunk, which pins bytes `partition_bytes` never
/// charged, and none where every block's advice retains by the partition,
/// which did (`pgdt_io::RetainedUnit`). `all` over an empty advice would be
/// vacuously true, so an empty one keeps the stated span, the arm charging
/// more ([`plan_partitions`]).
fn charged_span(advice: &[Partitioning], max_source_span: Option<usize>) -> Option<usize> {
    let retains_partitions =
        !advice.is_empty() && advice.iter().all(|a| a.retained_unit() == RetainedUnit::Partition);
    if retains_partitions { None } else { max_source_span }
}

/// **The span a replay of `matches` carves beside each reader's charge**
/// (`pgdt_io::ArrangementRequest::span`): its floor the read chunk `chunk`
/// the replay will read by, or the span where that is stated below it, and its
/// ceiling `max_source_span` — by [`charged_span`]'s rule, so nothing where
/// every block's advice retains by the partition, and nothing where the
/// caller left the span unbounded (`docs/design/decisions.md`, "D84"). One
/// reader's is narrowed over a plain dump alone.
///
/// **The advice is asked under the source's one-reader recommendation**:
/// whether a compressed source decodes whole blocks is read off the budget
/// asked under, and one reader of what it recommends is the parcel path's own
/// price (`pgdt_io::ByteRangeSource::parcel_decode_bytes`), so a source with a
/// block path states no span and one without, or a plain file, states it. A
/// source recommending no cost is asked under the library's default.
pub(in crate::stream) fn span_term(
    file: &OwnedSource,
    archive: Option<&Archive>,
    matches: &[Block],
    max_source_span: Option<usize>,
    chunk: usize,
) -> pgdt_core::Result<BatchSpan> {
    let sources = BlockSources::new(file, archive, matches)?;
    let one =
        file.default_worker_memory(chunk, RowWork::Replayed).filter(|memory| !memory.is_zero());
    let budget = one.map_or(DEFAULT_MEMORY_BUDGET, |memory| memory.at(1));
    Ok(charged_span(&sources.advice(matches, chunk, budget), max_source_span)
        .map_or_else(BatchSpan::default, |span| sources.batch_span(chunk, span)))
}

/// Group `shares`, each one sub-stream's whole, into at most `streams`
/// contiguous, byte-balanced runs, dropping the empty ones. **Contiguous
/// rather than round-robin**, so concatenating the sub-streams in order equals
/// the serial replay (`docs/design/decisions.md`, "D51"). The group is chosen
/// from a share's **midpoint** in the running total, so one huge piece beside
/// many small ones does not push everything after it into the last group.
fn distribute(shares: Vec<Vec<Segment>>, streams: usize) -> Vec<Vec<Segment>> {
    let streams = streams.max(1).min(shares.len().max(1));
    if streams == 1 {
        return vec![shares.into_iter().flatten().collect()];
    }
    let weight = |share: &Vec<Segment>| share.iter().map(Segment::weight).sum::<u64>();
    let total: u64 = shares.iter().map(weight).sum();
    let mut groups: Vec<Vec<Segment>> = vec![Vec::new(); streams];
    let mut walked = 0u64;
    for share in shares {
        let weight = weight(&share);
        // Zero total is every piece empty, which is one group's worth of work
        // however many pieces there are.
        let group = ((walked + weight / 2) * streams as u64)
            .checked_div(total)
            .and_then(|g| usize::try_from(g).ok())
            .unwrap_or(0);
        groups[group.min(streams - 1)].extend(share);
        walked += weight;
    }
    groups.retain(|group| !group.is_empty());
    if groups.is_empty() {
        groups.push(Vec::new());
    }
    groups
}

#[cfg(test)]
mod tests;
