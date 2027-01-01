use super::block::BlockGatherer;
use super::charge::{grown_map_heap, map_heap, push_charged, reserve_charged};
use super::column::ColumnGatherer;
use super::gatherer::Sizing;
use crate::statistics::account::{Charge, StatisticsAccount, StatisticsTerms, Term};
use crate::statistics::test_support::{
    Rng, chosen_merges, chosen_merges_between, copy_escaped, join_type, long_value, value,
};
use pgdt_codec::compare::{CompareKind, ComparisonPlan};
use pgdt_codec::decode::render_bytea;
use pgdt_codec::internal::{ColumnTier, compare_keys, order_key, scalar_tier};
use pgdt_codec::pgtype::NestedPlan;
use pgdt_model::internal::{
    BlockObserver, ColumnStatisticsExt, Recorder, RowObserver, UnrepresentableExt, vec_heap,
};
use pgdt_model::{
    BlockGathered, BlockStatistics, Bounds, ColumnDef, ColumnStatistics, DatabaseMetadata,
    DumpMetadata, FieldRefusal, FileLine, GroupSizing, PostgresInvalidValues, RowGroup, Sortedness,
    TableDef, Unrepresentable, UnrepresentableTier,
};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, LazyLock};

/// **A row held whole, fed to an observer as a block's recorder feeds it**:
/// split once, each field folded whole with the tier it is past
/// (`pgdt_model::internal::Recorder`), its columns [`JOIN_KINDS`]'.
trait HeldRow {
    fn observe_row(&mut self, offset: u64, raw: &[u8]);
}

impl<O: RowObserver + ?Sized> HeldRow for O {
    fn observe_row(&mut self, offset: u64, raw: &[u8]) {
        self.begin_row(offset);
        let mut fields = 0;
        for (column, field) in pgdt_core::split_fields(raw).enumerate() {
            self.fold(column, field, true, join_tier(column, field));
            fields = column + 1;
        }
        self.end_row(fields);
    }
}

/// The kinds the join test's columns are compared by, a bytewise kind of
/// each canonical form and three keyed ones, two of whose types cannot
/// hold every value.
const JOIN_KINDS: [CompareKind; 6] = [
    CompareKind::Text { length: None, varying: false },
    CompareKind::PaddedText { length: None },
    CompareKind::Bytea,
    CompareKind::Int { bytes: 8 },
    CompareKind::Date,
    CompareKind::Timestamp { with_tz: false },
];

/// The tier `field`, one of column `column` of [`JOIN_KINDS`]', is past, as
/// its block's census tests it.
fn join_tier(column: usize, field: &[u8]) -> Option<UnrepresentableTier> {
    static TIERS: LazyLock<Vec<Option<ColumnTier>>> =
        LazyLock::new(|| JOIN_KINDS.iter().map(|kind| scalar_tier(&join_type(kind))).collect());
    let tier = TIERS.get(column)?.as_ref()?;
    tier.of(&pgdt_core::unescape_field(field).ok()??)
}

/// A block's columns: one per [`JOIN_KINDS`], each keeping bounds, a
/// dictionary and text bytes — the integer sums too, and the date and
/// the timestamp count what their types cannot hold — and an untracked
/// one.
fn join_columns() -> Vec<Option<ColumnGatherer>> {
    join_columns_under(PostgresInvalidValues::Default)
}

/// [`join_columns`], each told what to do with a field its type's `*_in`
/// refuses.
fn join_columns_under(invalid: PostgresInvalidValues) -> Vec<Option<ColumnGatherer>> {
    let plan =
        |kind: &CompareKind| ComparisonPlan::Compared { kind: kind.clone(), divergence: None };
    JOIN_KINDS
        .iter()
        .map(|kind| {
            let plan = plan(kind);
            let bounds = plan.bounds_kinds();
            let data_type = join_type(kind);
            Some(ColumnGatherer::new(
                None,
                None,
                bounds,
                &plan,
                &NestedPlan::Scalar,
                &data_type,
                scalar_tier(&data_type).is_some(),
                invalid,
            ))
        })
        .chain([None])
        .collect()
}

/// One field as `COPY` writes it: a backslash doubled.
fn escaped(text: &str) -> Vec<u8> {
    text.replace('\\', "\\\\").into_bytes()
}

/// One random block's rows as the mapping pass hands them over.
struct RandomBlock {
    group_size: u64,
    lines: Vec<Vec<u8>>,
    offsets: Vec<u64>,
    end: u64,
    short: bool,
}

/// A random block whose groups a row can straddle or skip, whose bytewise
/// values share heads past the cap, and which holds NULLs, values that do
/// not key or are not text, dictionaries on both sides of their cap, and
/// sorted columns. Every fourth round is short values in wide groups, so a
/// dictionary on each side of a cut can pass the count cap between them.
fn random_block(rng: &mut Rng, round: usize) -> RandomBlock {
    let short = round % 4 == 1;
    let group_size = if short { 4096 } else { [16u64, 64, 256, 700, 4096][rng.below(5) as usize] };
    let sorted = round.is_multiple_of(3);
    let rows = if short { 60 + rng.below(140) } else { rng.below(120) } as usize;
    // A small pool per column for some rounds, so dictionaries fit.
    let pool = 2 + rng.below(if round.is_multiple_of(2) { 6 } else { 200 });
    let columns: Vec<Vec<Option<Vec<u8>>>> = JOIN_KINDS
        .iter()
        .map(|kind| {
            let base = value(rng, kind);
            let values: Vec<String> = (0..pool)
                .map(|_| {
                    let v = match kind {
                        CompareKind::Bytea if short => {
                            render_bytea(&(rng.below(1 << 16) as u16).to_be_bytes())
                        }
                        CompareKind::Date | CompareKind::Timestamp { .. } => value(rng, kind),
                        _ if short => rng.below(1000).to_string(),
                        _ => value(rng, kind),
                    };
                    match kind {
                        CompareKind::Text { .. } | CompareKind::PaddedText { .. }
                            if rng.below(2) == 0 =>
                        {
                            format!("{base}{v}")
                        }
                        _ => v,
                    }
                })
                .collect();
            let mut drawn: Vec<String> =
                (0..rows).map(|_| values[rng.below(pool) as usize].clone()).collect();
            if sorted {
                // A value that does not key sorts last.
                let key = |v: &String| order_key(kind, v);
                drawn.sort_by(|a, b| match (key(a), key(b)) {
                    (Some(a), Some(b)) => compare_keys(&a, &b),
                    (a, b) => a.is_none().cmp(&b.is_none()),
                });
                if rng.below(2) == 0 {
                    drawn.reverse();
                }
            }
            drawn
                .into_iter()
                .map(|v| match rng.below(40) {
                    0..=4 => None,
                    5 if !sorted && !short => Some(vec![0xff, b'a']),
                    // Read by `int8in`, a blank around the number, and
                    // keyed by no reader here.
                    6 if !sorted && matches!(kind, CompareKind::Int { .. }) => Some(b" 7".to_vec()),
                    // Read by `byteain`, and placed by no bound here.
                    6 if !sorted && matches!(kind, CompareKind::Bytea) => Some(escaped("\\xAB")),
                    _ => Some(escaped(&v)),
                })
                .collect()
        })
        .collect();
    let lines: Vec<Vec<u8>> = (0..rows)
        .map(|r| {
            let mut line = Vec::new();
            for column in &columns {
                line.extend(column[r].clone().unwrap_or_else(|| b"\\N".to_vec()));
                line.push(b'\t');
            }
            line.extend(b"untracked");
            line
        })
        .collect();
    let mut offsets = Vec::with_capacity(rows);
    let mut end = 0u64;
    for line in &lines {
        offsets.push(end);
        end += line.len() as u64 + 1;
    }
    RandomBlock { group_size, lines, offsets, end, short }
}

/// Every observer's charge is released into the block it became, pieces
/// included, and nothing else is left in the account.
fn assert_only_retained(account: &StatisticsAccount, statistics: &BlockStatistics, at: &str) {
    let retained = statistics.heap_bytes();
    let expected = StatisticsTerms { retained, ..StatisticsTerms::default() };
    assert_eq!(account.held().now, expected, "{at}");
}

/// Gathering at `group_size`, merging past `cap` and short of `min_rows`,
/// every block recording the same request so that only its statistics
/// tell two apart.
fn sized(group_size: u64, cap: Option<usize>, min_rows: Option<u64>) -> Sizing {
    bounded(group_size, cap, min_rows, None)
}

/// [`sized`], under a density maximum as well.
fn bounded(
    group_size: u64,
    cap: Option<usize>,
    min_rows: Option<u64>,
    max_rows: Option<u64>,
) -> Sizing {
    Sizing { group_size, cap, min_rows, max_rows, record: GroupSizing::Stated }
}

/// `block` handed to one observer sized by `sizing`.
fn gathered_serially(block: &RandomBlock, sizing: Sizing) -> BlockStatistics {
    let account = Arc::new(StatisticsAccount::default());
    let charge = Charge::new(Arc::clone(&account), Term::Gathering);
    let mut serial = BlockGatherer::new(sizing, join_columns(), None, charge);
    for (line, &offset) in block.lines.iter().zip(&block.offsets) {
        serial.observe_row(offset, line);
    }
    let statistics = Box::new(serial)
        .close(block.end)
        .gathered
        .gathered()
        .expect("an unbounded account declines nothing");
    assert_only_retained(&account, &statistics, "serial");
    statistics
}

/// What [`gathered_in_pieces`] made of a block.
struct InPieces {
    statistics: BlockStatistics,
    /// How many cuts fell inside a group.
    straddles: usize,
    /// How many pieces the block folded in having merged past the size they
    /// gathered at.
    merged_up: usize,
}

/// `block` handed to pieces cut at random, sized by `sizing`, folded in file
/// order — a window of them at a time, made before any of them is folded, or
/// the oldest alone while the rest stay out — with an empty piece now and
/// then, and now and then one left unfolded past the block's end. **The block
/// is within its cap after every fold.**
fn gathered_in_pieces(rng: &mut Rng, block: &RandomBlock, sizing: Sizing) -> InPieces {
    let group_size = sizing.group_size;
    let account = Arc::new(StatisticsAccount::default());
    let charge = Charge::new(Arc::clone(&account), Term::Gathering);
    let mut observer = Box::new(BlockGatherer::new(sizing, join_columns(), None, charge));
    let mut merged_up = 0;
    let mut fold = |observer: &mut BlockGatherer, (piece, size): (Box<dyn RowObserver>, u64)| {
        merged_up += usize::from(observer.groups.group_size > size);
        observer.absorb(piece);
        let closed = observer.groups.groups.len();
        assert!(sizing.cap.is_none_or(|cap| closed <= cap), "{closed} groups past {sizing:?}");
    };
    let made = |observer: &BlockGatherer| (observer.piece(), observer.groups.group_size);
    let cut_odds = 1 + rng.below(30);
    let window_pieces = 1 + rng.below(4) as usize;
    let rolling = rng.below(2) == 0;
    let mut window = VecDeque::from([made(&observer)]);
    let mut straddles = 0;
    for (r, (line, &offset)) in block.lines.iter().zip(&block.offsets).enumerate() {
        if r > 0 && rng.below(cut_odds) == 0 {
            if window.len() == window_pieces {
                let folded = if rolling { 1 } else { window_pieces };
                for piece in window.drain(..folded) {
                    fold(&mut observer, piece);
                }
                if window.is_empty() && rng.below(4) == 0 {
                    let empty = made(&observer);
                    fold(&mut observer, empty);
                }
            }
            window.push_back(made(&observer));
            // Only the rows' own groups say where a cut fell; the block
            // may since have merged, which moves no row between groups
            // it straddled at the base size.
            if block.offsets[r - 1] / group_size == offset / group_size {
                straddles += 1;
            }
        }
        window.back_mut().expect("a window holds a piece").0.observe_row(offset, line);
    }
    for piece in window {
        fold(&mut observer, piece);
    }
    let past_the_end = (rng.below(2) == 0).then(|| observer.piece());
    let statistics = observer
        .close(block.end)
        .gathered
        .gathered()
        .expect("an unbounded account declines nothing");
    drop(past_the_end);
    assert_only_retained(&account, &statistics, "pieces");
    InPieces { statistics, straddles, merged_up }
}

/// **A block observed in pieces, joined in file order, gathers exactly what
/// one observer handed every row gathers** — over [`random_block`]'s
/// blocks, whose groups straddle the cuts. The fixture sweep does not
/// guard a join's order step, a block of `pg_dump` output rarely turning
/// on it: this test does.
#[test]
fn pieces_joined_in_file_order_gather_what_one_pass_gathers() {
    let mut rng = Rng(0x0001_0105);
    let (mut straddles, mut ordered, mut inexact, mut dictionaries, mut overflowed) =
        (0, 0, 0, 0, 0);
    let (mut summed, mut unsummed, mut measured) = (0, 0, 0);
    let mut views = [0; 2];
    for round in 0..600 {
        let block = random_block(&mut rng, round);
        let exact = sized(block.group_size, None, None);
        let serial = gathered_serially(&block, exact);
        let pieces = gathered_in_pieces(&mut rng, &block, exact);
        straddles += pieces.straddles;
        let joined = pieces.statistics;
        assert_eq!(joined, serial, "round {round}");

        for (kind, column) in JOIN_KINDS.iter().zip(&joined.columns) {
            let Some(column) = column else { continue };
            let column = column.clone().into_parts();
            let bounds = column.bounds.as_ref().unwrap();
            if bounds.sortedness != Sortedness::Unsorted && block.lines.len() > 10 {
                ordered += 1;
            }
            inexact += bounds.groups.iter().flatten().filter(|b| !b.max_exact).count();
            if let Some(dictionary) = &column.dictionary {
                dictionaries += dictionary.groups.iter().flatten().filter(|g| g.len() > 1).count();
                if block.short {
                    overflowed += dictionary.groups.iter().filter(|g| g.is_none()).count();
                }
            }
            if let Some(counts) = &column.unrepresentable {
                assert_eq!(counts.len(), joined.groups.len(), "round {round}: a count a group");
                views[0] += usize::from(bounds.every.is_some());
                views[1] += usize::from(bounds.displayable.is_some());
            }
            match &column.sums {
                Some(sums) if sums.iter().any(|&sum| sum != 0) => summed += 1,
                None if matches!(kind, CompareKind::Int { .. }) => unsummed += 1,
                _ => {}
            }
            measured += usize::from(column.value_bytes.iter().any(|&bytes| bytes > 0));
        }
    }
    assert!(summed > 100, "only {summed} columns summed");
    assert!(views[0] > 300, "only {} columns kept every value apart", views[0]);
    assert!(views[1] > 300, "only {} columns kept the displayable apart", views[1]);
    assert!(unsummed > 20, "only {unsummed} columns lost their sums to a value not their type");
    assert!(measured > 500, "only {measured} columns measured");
    assert!(straddles > 500, "only {straddles} cuts fell inside a group");
    assert!(ordered > 200, "only {ordered} columns ordered");
    assert!(inexact > 500, "only {inexact} truncated upper bounds");
    assert!(dictionaries > 500, "only {dictionaries} dictionaries of several entries");
    assert!(overflowed > 50, "only {overflowed} dictionaries past their count cap");
}

/// **A block past its cap gathers exactly what gathering at the size it
/// reaches gathers**, handed its rows by one observer or by pieces folded
/// in file order, and holds no more groups than the cap — over
/// [`random_block`]'s blocks at caps of a handful of groups, so a block
/// merges many times, with an odd count mid-scan, while pieces gathering at
/// a finer size are out and while a row skips groups.
#[test]
fn a_capped_block_gathers_what_the_size_it_reaches_gathers() {
    let mut rng = Rng(0x0020_0003);
    let (mut coarsened, mut dropped_entries, mut overflowed, mut merged_up) = (0, 0, 0, 0);
    for round in 0..600 {
        let block = random_block(&mut rng, round);
        let cap = 1 + rng.below(6) as usize;
        let sizing = sized(block.group_size, Some(cap), None);
        let capped = gathered_serially(&block, sizing);
        assert!(capped.groups.len() <= cap, "round {round}: {} groups", capped.groups.len());
        let exact = gathered_serially(&block, sized(capped.group_size, None, None));
        assert_eq!(capped, exact, "round {round}: serial at cap {cap}");
        let pieces = gathered_in_pieces(&mut rng, &block, sizing);
        assert_eq!(pieces.statistics, capped, "round {round}: pieces at cap {cap}");
        merged_up += pieces.merged_up;

        if capped.group_size > block.group_size {
            coarsened += 1;
            let base = gathered_serially(&block, sized(block.group_size, None, None));
            for (fine, coarse) in base.columns.iter().zip(&capped.columns) {
                let (Some(fine), Some(coarse)) = (fine, coarse) else { continue };
                let entries = |c: &ColumnStatistics| c.dictionary.as_ref().unwrap().entries.len();
                if entries(coarse) < entries(fine) {
                    dropped_entries += 1;
                }
                let lost = |c: &ColumnStatistics| {
                    c.dictionary.as_ref().unwrap().groups.iter().filter(|g| g.is_none()).count()
                };
                if lost(coarse) > 0 && lost(fine) == 0 {
                    overflowed += 1;
                }
            }
        }
    }
    assert!(coarsened > 300, "only {coarsened} blocks merged");
    assert!(merged_up > 300, "only {merged_up} pieces were merged up to their block's size");
    assert!(dropped_entries > 30, "only {dropped_entries} dictionaries let entries go");
    assert!(overflowed > 20, "only {overflowed} merged groups passed the count cap");
}

/// **A block sized by its density minimum gathers exactly what gathering
/// at the size it reaches gathers**, handed its rows by one observer or by
/// pieces folded in file order, with or without a cap ahead of it — and
/// uncapped, that size is the one the ladder over the gathered size's rows
/// chooses, so a block no merge reached is at the size it was gathered at.
///
/// **Capped, the size is the coarser of the cap's and that one**, which is
/// the guarantee the monotone predicate buys: a block the cap coarsened
/// past the size its own base distribution reached keeps the cap's size,
/// and one the cap left finer reaches exactly the size it would have
/// uncapped.
#[test]
fn a_block_sized_by_its_minimum_gathers_what_the_size_it_reaches_gathers() {
    let mut rng = Rng(0x0020_0005);
    let (mut coarsened, mut after_cap, mut finer_than_cap) = (0, 0, 0);
    for round in 0..600 {
        let block = random_block(&mut rng, round);
        let min_rows = rng.below(40);
        let cap = (rng.below(2) == 0).then(|| 1 + rng.below(6) as usize);
        let sizing = sized(block.group_size, cap, Some(min_rows));
        let chosen = gathered_serially(&block, sizing);
        let exact = gathered_serially(&block, sized(chosen.group_size, None, None));
        assert_eq!(chosen, exact, "round {round}: serial at {min_rows} rows, cap {cap:?}");
        let joined = gathered_in_pieces(&mut rng, &block, sizing).statistics;
        assert_eq!(joined, chosen, "round {round}: pieces at {min_rows} rows, cap {cap:?}");

        let base = gathered_serially(&block, sized(block.group_size, None, None));
        let rows: Vec<u64> = base.groups.iter().map(|g| g.rows).collect();
        match cap {
            None => {
                let merges = chosen_merges(&rows, min_rows);
                assert_eq!(chosen.group_size, block.group_size << merges, "round {round}");
                coarsened += usize::from(merges > 0);
            }
            Some(cap) => {
                let capped = gathered_serially(&block, sized(block.group_size, Some(cap), None));
                let uncapped = block.group_size << chosen_merges(&rows, min_rows);
                assert_eq!(
                    chosen.group_size,
                    uncapped.max(capped.group_size),
                    "round {round}: cap {cap}, {min_rows} rows"
                );
                after_cap += usize::from(chosen.group_size > capped.group_size);
                finer_than_cap += usize::from(uncapped < capped.group_size);
            }
        }
    }
    assert!(coarsened > 100, "only {coarsened} uncapped blocks coarsened");
    assert!(after_cap > 30, "only {after_cap} capped blocks coarsened past their cap");
    assert!(finer_than_cap > 30, "only {finer_than_cap} capped blocks reached it finer");
}

/// **A block sized between its bounds gathers exactly what gathering at
/// the size it reaches gathers**, serially and by pieces, and that size is
/// the one the ladder over its base distribution chooses — the maximum
/// stopping where the minimum would have gone further.
#[test]
fn a_block_sized_between_its_bounds_gathers_what_the_size_it_reaches_gathers() {
    let mut rng = Rng(0x0020_0051);
    let (mut stopped, mut coarsened) = (0, 0);
    for round in 0..600 {
        let block = random_block(&mut rng, round);
        let (min_rows, max_rows) = (rng.below(40), 1 + rng.below(30));
        let sizing = bounded(block.group_size, None, Some(min_rows), Some(max_rows));
        let chosen = gathered_serially(&block, sizing);
        let exact = gathered_serially(&block, sized(chosen.group_size, None, None));
        assert_eq!(chosen, exact, "round {round}: serial between {min_rows} and {max_rows}");
        let joined = gathered_in_pieces(&mut rng, &block, sizing).statistics;
        assert_eq!(joined, chosen, "round {round}: pieces");

        let base = gathered_serially(&block, sized(block.group_size, None, None));
        let rows: Vec<u64> = base.groups.iter().map(|g| g.rows).collect();
        let merges = chosen_merges_between(&rows, min_rows, max_rows);
        assert_eq!(chosen.group_size, block.group_size << merges, "round {round}: {rows:?}");
        stopped += usize::from(merges < chosen_merges(&rows, min_rows));
        coarsened += usize::from(merges > 0);
    }
    assert!(stopped > 50, "only {stopped} blocks were stopped by their maximum");
    assert!(coarsened > 50, "only {coarsened} blocks coarsened at all");
}

/// Every row of `block` handed to one observer bounded by `allowance`,
/// answering what it finished with and the account it charged.
fn gathered_within(
    block: &RandomBlock,
    sizing: Sizing,
    allowance: Option<u64>,
) -> (BlockGathered, Arc<StatisticsAccount>) {
    let account = Arc::new(StatisticsAccount::bounded_by(allowance));
    let charge = Charge::new(Arc::clone(&account), Term::Gathering);
    let mut serial = BlockGatherer::new(sizing, join_columns(), None, charge);
    for (line, &offset) in block.lines.iter().zip(&block.offsets) {
        serial.observe_row(offset, line);
    }
    (Box::new(serial).close(block.end).gathered, account)
}

/// **A block whose statistics pass the pass's allowance declines**: it
/// answers the allowance rather than statistics, frees what it had
/// gathered — the account is empty after it, and never reached the peak
/// an unbounded pass over the block reaches — and the scan reads on
/// (`docs/design/decisions.md`, "D85").
///
/// **Not vacuous**: the same block, the same rows and an allowance that
/// fits gathers exactly what an unbounded account gathers, so the bound
/// and nothing else is what declined it.
#[test]
fn a_block_past_its_allowance_declines_and_frees_what_it_held() {
    let mut rng = Rng(0x0020_0071);
    let (mut declined, mut gathered) = (0, 0);
    for round in 0..200 {
        let block = random_block(&mut rng, round);
        let sizing = sized(block.group_size, None, None);
        // The unbounded run is the control: what the block gathers, and
        // the peak the account reaches gathering it — the interning maps
        // included, which the retained heap alone does not carry.
        let (control, free) = gathered_within(&block, sizing, None);
        let whole = control.gathered().expect("an unbounded account declines nothing");
        let peak = free.held().peak;

        let allowance = peak / 4;
        let (short, account) = gathered_within(&block, sizing, Some(allowance));
        assert_eq!(short, BlockGathered::Declined { allowance }, "round {round}");
        assert_eq!(
            account.held().now,
            StatisticsTerms::default(),
            "round {round}: a decline holds nothing"
        );
        assert!(
            account.held().peak < peak,
            "round {round}: {} reached the unbounded peak, {peak}",
            account.held().peak
        );
        declined += 1;

        // Room for the block and its interning maps several times over.
        let (roomy, _) = gathered_within(&block, sizing, Some(peak * 64 + (1 << 20)));
        assert_eq!(
            roomy.gathered().as_ref(),
            Some(&whole),
            "round {round}: an allowance that fits"
        );
        gathered += 1;
    }
    assert_eq!((declined, gathered), (200, 200));
}

/// **A piece that declined declines its block**, the block having lost
/// that piece's rows; and a block that declined while a window ran drops
/// every piece it is handed, a piece made after the decline gathering
/// nothing
/// (`docs/design/decisions.md`, "D85").
#[test]
fn a_declined_piece_declines_its_block_and_a_declined_block_its_pieces() {
    let mut rng = Rng(0x0020_0072);
    let block = random_block(&mut rng, 2);
    let sizing = sized(block.group_size, None, None);
    let whole = gathered_serially(&block, sizing);
    let allowance = whole.heap_bytes() / 4;

    let account = Arc::new(StatisticsAccount::bounded_by(Some(allowance)));
    let charge = Charge::new(Arc::clone(&account), Term::Gathering);
    let mut observer: Box<dyn BlockObserver> =
        Box::new(BlockGatherer::new(sizing, join_columns(), None, charge));
    // One piece a row, folded a window of four at a time, as the leader
    // folds them.
    let mut window: Vec<Box<dyn RowObserver>> = Vec::new();
    for (line, &offset) in block.lines.iter().zip(&block.offsets) {
        window.push(observer.piece());
        window.last_mut().expect("just pushed").observe_row(offset, line);
        if window.len() == 4 {
            for piece in window.drain(..) {
                observer.absorb(piece);
            }
        }
    }
    for piece in window.drain(..) {
        observer.absorb(piece);
    }
    // A piece made after the block declined holds nothing, whatever it is
    // handed.
    let mut late = observer.piece();
    for (line, &offset) in block.lines.iter().zip(&block.offsets) {
        late.observe_row(offset, line);
    }
    let before = account.held().now;
    drop(late);
    assert_eq!(account.held().now, before, "a piece of a declined block holds nothing");

    assert_eq!(observer.close(block.end).gathered, BlockGathered::Declined { allowance });
    assert_eq!(account.held().now, StatisticsTerms::default());
}

/// A block of `rows` rows, `refused` holding a `date` its month lacks,
/// which `date_in` refuses (I61), and every other row a day it holds: the
/// lines, and where each starts.
fn refusing_block(rows: usize, refused: &[usize]) -> (Vec<Vec<u8>>, Vec<u64>) {
    let lines: Vec<Vec<u8>> = (0..rows)
        .map(|r| {
            let day = if refused.contains(&r) { "2020-02-30" } else { "2020-02-28" };
            format!("\\N\t\\N\t\\N\t{r}\t{day}\t\\N\tuntracked").into_bytes()
        })
        .collect();
    let mut offsets = Vec::with_capacity(rows);
    let mut end = 0u64;
    for line in &lines {
        offsets.push(end);
        end += line.len() as u64 + 1;
    }
    (lines, offsets)
}

/// The refusal `gathered` answers, as its line, offset, column and value.
fn refusal(gathered: BlockGathered) -> (u64, u64, usize, String) {
    match gathered {
        BlockGathered::Refused(FieldRefusal { line, offset, column, value, .. }) => {
            (line, offset, column, value.expect("a value, not a NULL"))
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// **A refused field's line is `COPY`'s number for its row however the
/// block was cut**: the block observes a prefix of its rows itself and
/// pieces cut at random the rest, folded a window at a time, and the
/// first of two refused rows is named by its place among all the block's
/// rows, `1` being the first.
///
/// **Told to ignore them, the block records the same first and counts
/// every one**, the two rows being one when they coincide.
#[test]
fn a_refusal_is_numbered_by_its_row_in_the_block_however_it_was_cut() {
    let mut rng = Rng(0x0031_0122);
    for round in 0..600 {
        let invalid = match round % 2 {
            0 => PostgresInvalidValues::Default,
            _ => PostgresInvalidValues::Ignore,
        };
        let rows = 1 + rng.below(150) as usize;
        let first = rng.below(rows as u64) as usize;
        let second = first + rng.below((rows - first) as u64) as usize;
        let (lines, offsets) = refusing_block(rows, &[first, second]);
        let account = Arc::new(StatisticsAccount::default());
        let charge = Charge::new(Arc::clone(&account), Term::Gathering);
        let columns = join_columns_under(invalid);
        let mut observer: Box<dyn BlockObserver> =
            Box::new(BlockGatherer::new(sized(64, None, None), columns, None, charge));
        let prefix = rng.below(rows as u64 + 1) as usize;
        for (line, &offset) in lines.iter().zip(&offsets).take(prefix) {
            observer.observe_row(offset, line);
        }
        let cut_odds = 1 + rng.below(20);
        let window_pieces = 1 + rng.below(4) as usize;
        let mut window = vec![observer.piece()];
        for (line, &offset) in lines.iter().zip(&offsets).skip(prefix) {
            if rng.below(cut_odds) == 0 {
                if window.len() == window_pieces {
                    for piece in window.drain(..) {
                        observer.absorb(piece);
                    }
                }
                window.push(observer.piece());
            }
            window.last_mut().expect("a window holds a piece").observe_row(offset, line);
        }
        for piece in window {
            observer.absorb(piece);
        }
        let end = offsets[rows - 1] + lines[rows - 1].len() as u64 + 1;
        let expected = (first as u64 + 1, offsets[first], 4, "2020-02-30".to_string());
        let closed = observer.close(end);
        if invalid == PostgresInvalidValues::Default {
            assert_eq!(closed.ignored_refusals, None, "round {round}");
            assert_eq!(refusal(closed.gathered), expected, "round {round}");
            continue;
        }
        let ignored = closed.ignored_refusals.expect("the block went past one");
        let [recorded] = &ignored.columns[..] else {
            panic!("round {round}: one column refuses, recorded {ignored:?}");
        };
        let FieldRefusal { line, offset, column, value, .. } = recorded.first.clone();
        assert_eq!((line, offset, column, value.unwrap()), expected, "round {round}");
        assert_eq!(recorded.count, 1 + u64::from(second != first), "round {round}");
        assert!(closed.gathered.gathered().is_some(), "round {round}");
    }
}

/// **A piece made before its block declined refuses, numbered past every
/// row before it**, the rows of the pieces that declined among them: a
/// declined observer checking nothing reads no field, and counts its rows all
/// the same.
#[test]
fn a_refusal_past_a_decline_counts_the_declined_rows() {
    let (lines, offsets) = refusing_block(10, &[8]);
    let account = Arc::new(StatisticsAccount::bounded_by(Some(0)));
    let charge = Charge::new(Arc::clone(&account), Term::Gathering);
    let mut observer: Box<dyn BlockObserver> =
        Box::new(BlockGatherer::new(sized(64, None, None), join_columns(), None, charge));
    // Three pieces made before any is handed a row, as the leader makes a
    // window's: three rows, five, then the refused row and one after it.
    let mut window: Vec<Box<dyn RowObserver>> = (0..3).map(|_| observer.piece()).collect();
    for (r, (line, &offset)) in lines.iter().zip(&offsets).enumerate() {
        let piece = match r {
            0..3 => 0,
            3..8 => 1,
            _ => 2,
        };
        window[piece].observe_row(offset, line);
    }
    let mut pieces = window.into_iter();
    observer.absorb(pieces.next().expect("three pieces"));
    let mut late = observer.piece();
    late.observe_row(offsets[8], &lines[8]);
    drop(late);
    for piece in pieces {
        observer.absorb(piece);
    }
    let end = offsets[9] + lines[9].len() as u64 + 1;
    assert_eq!(refusal(observer.close(end).gathered), (9, offsets[8], 4, "2020-02-30".to_string()));
    assert_eq!(account.held().now, StatisticsTerms::default());
}

/// **A full map grows into the table [`grown_map_heap`] charges**, and
/// every table's size follows from its capacity as [`map_heap`] reads it:
/// the arithmetic the account's interned term is, against the capacities
/// the standard library's map actually reports as it fills. That the
/// arithmetic is the allocation is the instrument build's to show
/// (`crates/pgdt/tests/statistics_account.rs`).
#[test]
fn a_full_map_grows_into_the_table_it_is_charged() {
    let mut map: HashMap<String, u32> = HashMap::new();
    let mut growths = 0;
    for i in 0..100_000u32 {
        let capacity = map.capacity();
        let full = map.len() == capacity;
        map.insert(i.to_string(), i);
        if full {
            growths += 1;
            assert_eq!(
                map_heap::<String, u32>(map.capacity()),
                grown_map_heap::<String, u32>(capacity)
            );
        } else {
            assert_eq!(map.capacity(), capacity, "a map grew before it was full");
        }
    }
    assert!(growths > 10, "only {growths} growths");
}

/// **A map made to hold `k` entries allocates the table a full map of
/// `k − 1` grows into**, which is what [`DictionaryGatherer::renumber`]
/// charges ahead of rebuilding its interning map, and reports a capacity
/// [`map_heap`] reads back as that table. A map pruned in place does not,
/// which is why the map is rebuilt: whether an erase hands its slot back
/// depends on the hash seeding, so a pruned map's capacity may fall or
/// stand, but under every seeding the table [`map_heap`] reads from it is
/// larger than the one a rebuild allocates for the entries it kept.
#[test]
fn a_map_made_to_hold_its_entries_allocates_the_table_it_is_charged() {
    for k in 1..5000usize {
        let map: HashMap<String, u32> = HashMap::with_capacity(k);
        let table = grown_map_heap::<String, u32>(k - 1);
        assert_eq!(map_heap::<String, u32>(map.capacity()), table, "{k} entries");
    }
    let mut pruned: HashMap<String, u32> = (0..100).map(|i| (i.to_string(), i)).collect();
    pruned.retain(|_, id| *id % 10 == 0);
    assert!(
        map_heap::<String, u32>(pruned.capacity())
            > grown_map_heap::<String, u32>(pruned.len() - 1),
        "a pruned table is no larger than the table its entries are rebuilt into"
    );
    pruned.retain(|_, _| false);
    assert!(map_heap::<String, u32>(pruned.capacity()) > 0, "an emptied map lets its table go");
}

/// **A vector pushed or extended through [`push_charged`] and
/// [`reserve_charged`] grows into exactly the capacity it was charged**,
/// the charge ahead of each growth being the capacity after it
/// (`docs/design/runtime-invariants.md`, "RT12").
#[test]
fn a_vector_grows_into_the_capacity_it_is_charged() {
    let mut charge = Charge::new(Arc::default(), Term::Gathering);
    let (mut groups, mut bounds): (Vec<RowGroup>, Vec<Option<Bounds>>) = (vec![], vec![]);
    let mut growths = 0;
    for i in 0..100_000u64 {
        let before = groups.capacity();
        if i % 7 == 0 {
            reserve_charged(&mut groups, (i % 13) as usize, &mut charge);
            groups.extend((0..i % 13).map(|rows| RowGroup { rows, bytes: 0 }));
        } else {
            push_charged(&mut groups, RowGroup { rows: i, bytes: i }, &mut charge);
        }
        push_charged(&mut bounds, None, &mut charge);
        growths += usize::from(groups.capacity() != before);
        assert_eq!(charge.charged().0, vec_heap(&groups) + vec_heap(&bounds), "push {i}");
    }
    assert!(growths > 10, "only {growths} growths");
}

/// **A block of long escaped fields gathers what it gathers written with no
/// escape** (`docs/design/decisions.md`, "D142"): the plain fields are
/// unescaped whole, borrowed, and the escaped ones read off their bytes —
/// over text columns with and without a typmod, `character` ones long only
/// by their blanks among them, so dictionaries, refusals and row orders are
/// all reached.
#[test]
fn long_escaped_fields_gather_what_they_gather_written_plain() {
    let kinds = [
        CompareKind::Text { length: None, varying: true },
        CompareKind::Text { length: Some(1500), varying: true },
        CompareKind::PaddedText { length: None },
        CompareKind::PaddedText { length: Some(1500) },
    ];
    let columns = || -> Vec<Option<ColumnGatherer>> {
        kinds
            .iter()
            .map(|kind| {
                let plan = ComparisonPlan::Compared { kind: kind.clone(), divergence: None };
                let data_type = join_type(kind);
                Some(ColumnGatherer::new(
                    None,
                    None,
                    plan.bounds_kinds(),
                    &plan,
                    &NestedPlan::Scalar,
                    &data_type,
                    scalar_tier(&data_type).is_some(),
                    PostgresInvalidValues::Ignore,
                ))
            })
            .collect()
    };
    let gathered = |lines: &[Vec<u8>], offsets: &[u64], end: u64, group_size: u64| {
        let charge = Charge::new(Arc::default(), Term::Gathering);
        let mut gatherer =
            BlockGatherer::new(sized(group_size, None, None), columns(), None, charge);
        for (line, &offset) in lines.iter().zip(offsets) {
            gatherer.observe_row(offset, line);
        }
        Box::new(gatherer)
            .close(end)
            .gathered
            .gathered()
            .expect("an unbounded account declines nothing")
    };
    let mut rng = Rng(0x10f7);
    let mut dictionaries = 0;
    for round in 0..40 {
        let rows = 1 + rng.below(60) as usize;
        let values: Vec<Vec<String>> = (0..rows)
            .map(|_| kinds.iter().map(|kind| long_value(&mut rng, kind)).collect())
            .collect();
        let line = |row: &[String], field: fn(&str) -> Vec<u8>| {
            row.iter().map(|v| field(v)).collect::<Vec<_>>().join(&b'\t')
        };
        let plain: Vec<Vec<u8>> =
            values.iter().map(|row| line(row, |v| v.as_bytes().to_vec())).collect();
        let escaped: Vec<Vec<u8>> = values.iter().map(|row| line(row, copy_escaped)).collect();
        let mut offsets = Vec::with_capacity(rows);
        let mut end = 0u64;
        for line in &plain {
            offsets.push(end);
            end += line.len() as u64 + 1;
        }
        let group_size = [4096u64, 16384, 1 << 20][rng.below(3) as usize];
        let expected = gathered(&plain, &offsets, end, group_size);
        dictionaries += expected
            .columns
            .iter()
            .flatten()
            .filter(|c| c.dictionary.as_ref().is_some_and(|d| d.groups.iter().any(Option::is_some)))
            .count();
        assert_eq!(gathered(&escaped, &offsets, end, group_size), expected, "round {round}");
    }
    assert!(dictionaries > 5, "{dictionaries} dictionaries kept");
}

/// **A group counts each value by the tier its block's census found it
/// past** (`docs/design/decisions.md`, "D169"), a long escaped one as it is
/// written plain ("D142"): a `date[]` past a tier, past the other, past none
/// or no value of its type, its worst element last, short and long, beside a
/// `date` past each, one padded past the head a count keeps of it. Opened as
/// a parse opens the block, and handed each row whole, written plain and with
/// escapes, and its fields in runs of each length, the block gathers the
/// same, its groups counting what its census does.
#[test]
fn a_block_s_groups_count_the_tiers_its_census_found() {
    use crate::context::Gathering;
    use crate::open::{OpenBlock, Pass, Policy, open};
    use crate::statistics::StatisticsRequest;
    use pgdt_core::{BlockHeader, Position};
    let header = BlockHeader {
        schema: Some("public".to_owned()),
        table: "t".to_owned(),
        columns: vec!["a".to_owned(), "b".to_owned()],
    };
    let metadata = declaring("public.t", &[("a", "date[]"), ("b", "date")]);
    let opened = || {
        let (request, account) = (StatisticsRequest::DATA, Arc::default());
        let invalid = PostgresInvalidValues::Default;
        let gathering = Gathering { request: &request, account: &account, invalid };
        let at = (Position::in_file(0), FileLine::FIRST);
        let OpenBlock { recorder, .. } =
            open(&header, at, Some(&metadata), None, Policy::Maps(Pass::Parse(gathering)));
        recorder
    };
    let padded = format!("{}2024-01-01", " ".repeat(5000));
    let lasts = [
        ("infinity}", "infinity"),
        ("262143-01-01}", "262143-01-01"),
        ("NULL}", "2024-01-01"),
        ("2024-01-01}", padded.as_str()),
        ("infinity", "-infinity"),
    ];
    let rows: Vec<[String; 2]> = [1, 60, 400, 5000, 20_000]
        .into_iter()
        .flat_map(|elements| {
            let dates = "2024-01-01,".repeat(elements);
            lasts.map(|(last, date)| [format!("{{{dates}{last}"), date.to_owned()])
        })
        .collect();
    let apart = 1u64 << 20;
    let finished = |recorder: Recorder| {
        let count = rows.len() as u64;
        let record = recorder.finish(&header, count, count * apart, None).expect("no refusal");
        (record.census.clone().expect("censused"), record.statistics.clone().expect("gathered"))
    };
    let held = |written: fn(&str) -> Vec<u8>| {
        let mut recorder = opened();
        for (i, [a, b]) in rows.iter().enumerate() {
            recorder.row(i as u64 * apart, &[written(a), written(b)].join(&b'\t'));
        }
        finished(recorder)
    };
    let (census, statistics) = held(|text| text.as_bytes().to_vec());
    let counted = |column: usize| {
        let column = statistics.columns[column].clone().expect("a tracked column").into_parts();
        let mut sum = Unrepresentable::default();
        column.unrepresentable.expect("a date's is counted").iter().for_each(|of| sum.merge(of));
        sum
    };
    assert_eq!(counted(0), Unrepresentable::counted(5, 5));
    assert_eq!(counted(1), Unrepresentable::counted(10, 5));
    assert_eq!(census.unrepresentable, [counted(0), counted(1)]);
    let escaped = held(copy_escaped);
    assert_eq!(escaped.0.unrepresentable, census.unrepresentable);
    assert_eq!(escaped.1, statistics, "written with escapes");
    for run in [1usize, 700, 64 << 10] {
        let mut recorder = opened();
        for (i, row) in rows.iter().enumerate() {
            recorder.begin_row(i as u64 * apart);
            for (column, text) in row.iter().enumerate() {
                let field = copy_escaped(text);
                let run = if recorder.holds(column) { field.len() } else { run };
                let mut runs = field.chunks(run).peekable();
                while let Some(bytes) = runs.next() {
                    recorder.fold(column, bytes, runs.peek().is_none());
                }
            }
            recorder.end_row(row.len());
        }
        let folded = finished(recorder);
        assert_eq!(folded.0.unrepresentable, census.unrepresentable, "runs of {run}");
        assert_eq!(folded.1, statistics, "runs of {run}");
    }
}

/// A plain dump's DDL declaring `table` with `columns`, each a name and a
/// type.
fn declaring(table: &str, columns: &[(&str, &str)]) -> DumpMetadata {
    let columns = columns.iter().map(|(name, of)| ColumnDef::new(*name, *of)).collect();
    let database = DatabaseMetadata {
        name: None,
        preamble_complete: true,
        server_version: None,
        pg_dump_version: None,
        collation: None,
        encoding: None,
        extensions: Vec::new(),
        types: Vec::new(),
        collations: Vec::new(),
        tables: [(table.to_owned(), TableDef::with_columns(columns))].into_iter().collect(),
    };
    DumpMetadata { databases: vec![database] }
}
