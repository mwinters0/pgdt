//! A fixture copied out of the tree and mapped into a colocated cache, as a
//! parse leaves one, behind `mapping`: what every test reading a map starts
//! from, each stating the request it maps at; and the arrangement a test's
//! mapping pass reads under.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use pgdt_dump::ReadOptions;
use pgdt_dump::cache::{self, CacheMode, Held};
use pgdt_io::{
    Allowance, Arrangement, ArrangementRequest, ByteRangeSource, Jobs, LocalFileSource, Parallelism,
};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::{Block, DataBlock, PostgresInvalidValues, SpanBody, UnreadBlock};
use tokio_util::sync::CancellationToken;

/// `jobs` workers stated under no allowance: what a test's mapping pass
/// (`pgdt_mapping::map_file`) reads under where it states no allowance of
/// its own — the serial path stating no budget at one, the library's default
/// budget above it, and a statistics allowance declining nothing
/// (`docs/design/decisions.md`, "D1"). Outside test support the
/// arrangement's only constructor is its resolution, so this is one, of
/// `Allowance::NoneFound`.
pub fn arranged(jobs: usize) -> Arrangement {
    let request = ArrangementRequest {
        jobs: Jobs::Stated(jobs),
        ..ArrangementRequest::recommended(jobs, None)
    };
    Arrangement::resolve(&Allowance::NoneFound, request).expect("nothing found refuses nothing")
}

/// One reader stated under a gibibyte other scans drew enough of: **a ledger
/// refusing a line past `holds` bytes** — its floor
/// (`docs/design/decisions.md`, "D161") — its room `holds` less the cap's
/// lead over the margin's ceiling, none at the `holds` a test states, so
/// every line it admits is the earliest, alone. `holds` is at most what the
/// gibibyte leaves one reader with nothing drawn.
pub fn floored(holds: u64) -> Arrangement {
    let allowance = Allowance::Stated(1 << 30);
    let stated =
        ArrangementRequest { jobs: Jobs::Stated(1), ..ArrangementRequest::recommended(1, None) };
    let resolved = |request| Arrangement::resolve(&allowance, request).expect("nothing decodes");
    let alone = resolved(stated).ledger().floor().unwrap().holds;
    let drawn = alone - holds;
    let arrangement = resolved(ArrangementRequest { drawn, ..stated });
    assert_eq!(arrangement.ledger().floor().map(|floor| floor.holds), Some(holds));
    arrangement
}

/// `parallelism` stated under no allowance, at the budget it states, a ledger
/// without limit: what a test plans a replay's cut under
/// (`pgdt_query::Table::plan`), stating the count and budget the cut is
/// solved against, as a mapping pass's `ScanOptions` state them.
pub fn arranged_as(parallelism: Parallelism) -> Arrangement {
    pgdt_io::internal::arrangement_of(parallelism)
}

/// `fixture` copied into a directory of its own under `dir`, beside the
/// complete cache a parse gathering `request` leaves, so the committed tree is
/// never written into. One directory per copy: every major has a
/// `default.sql`, and a cache left by another's copy describes another file.
pub async fn parsed_copy(fixture: &Path, dir: &Path, request: &StatisticsRequest) -> PathBuf {
    let dir = tempfile::tempdir_in(dir).unwrap().keep();
    let copy = dir.join(fixture.file_name().unwrap());
    std::fs::copy(fixture, &copy).unwrap();
    let local_file = LocalFileSource::open(&copy).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    let cache = CacheMode::enabled(cache::colocated_path(&copy));
    let run = map_file(
        cache.open_source(Arc::clone(&source), &holdings).await.unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        request,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(run.interrupted.is_none());
    copy
}

/// The complete cache beside `dump` keeping no statistics: the census a typed
/// plan needs and nothing gathered, as a query's own mapping pass leaves a
/// cache (`docs/design/decisions.md`, "D35").
pub async fn ungathered(dump: &Path) {
    rewritten(dump, |mut block| {
        Arc::make_mut(&mut block.record).statistics = None;
        Some(DataBlock::Rows(block))
    })
    .await;
}

/// **The complete cache beside `dump` listing each block unread as `listed`
/// answers**, or leaving it read where it answers nothing: what an archive's
/// map lists of every one at its open (`docs/design/decisions.md`, "D302").
pub async fn unread(dump: &Path, listed: impl Fn(&Block) -> Option<UnreadBlock>) {
    rewritten(dump, |block| listed(&block).map(DataBlock::Unread)).await;
}

/// The complete cache beside `dump` saved again, each block `rewrite` answers
/// for replaced by its answer.
async fn rewritten(dump: &Path, rewrite: impl Fn(Block) -> Option<DataBlock>) {
    let local_file = LocalFileSource::open(dump).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    let mode = CacheMode::enabled(cache::colocated_path(dump));
    let opened = mode.open_source(Arc::clone(&source), &holdings).await.unwrap();
    let Held::Loaded(loaded) = opened.cache else { panic!("the parse left a cache") };
    assert!(loaded.is_complete(), "the parse left a complete cache");
    let mut index = loaded.index;
    for span in &mut index.spans {
        if let SpanBody::Data(DataBlock::Rows(block)) = &span.body
            && let Some(replaced) = rewrite(block.clone())
        {
            span.body = SpanBody::Data(replaced);
        }
    }
    opened.writer.finish(&opened.watch, source.as_ref(), &index).await.unwrap();
}
