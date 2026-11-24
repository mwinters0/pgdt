//! **Each `INSERT` run's checkpoints are recorded by every pass that maps it**
//! (`docs/design/decisions.md`, "D181"): at the metadata and the data level,
//! at one job and at four, and by `build_map`'s eager pass, each relative to
//! the run's data as the record's offsets are, and each held to the tuples
//! found in the file it writes.

use std::sync::Arc;

use pgdt_dump::cache::CacheMode;
use pgdt_dump::internal::with_checkpoint_spacing;
use pgdt_dump::{ReadOptions, ScanOptions};
use pgdt_fixtures::build_map;
use pgdt_io::{ByteRangeSource, LocalFileSource};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::{Block, DataBlock, PostgresInvalidValues, RunCheckpoint, Span, SpanBody};
use tokio_util::sync::CancellationToken;

/// The chunk every pass here reads in, which the runs outgrow.
const CHUNK: usize = 1 << 10;

/// The bytes the checkpoints are spaced by.
const SPACING: u64 = 300;

/// `jobs` workers stated under no allowance, as `longest_line.rs` writes it.
fn arranged(jobs: usize) -> pgdt_io::Arrangement {
    let request = pgdt_io::ArrangementRequest {
        jobs: pgdt_io::Jobs::Stated(jobs),
        ..pgdt_io::ArrangementRequest::recommended(jobs, None)
    };
    pgdt_io::Arrangement::resolve(&pgdt_io::Allowance::NoneFound, request)
}

/// A tuple a run's statement holds: its `(`, the line it is on, its
/// statement's start and head, and its place in it.
struct Placed {
    offset: usize,
    lines: u64,
    statement: usize,
    head: usize,
    place: u64,
}

/// A dump of two runs, written as `--rows-per-insert=7` and as `--inserts`
/// write them, a value across lines among them, and each run's data offset
/// with every tuple it holds.
fn inserts() -> (Vec<u8>, Vec<(usize, Vec<Placed>)>) {
    let mut file = b"SET standard_conforming_strings = on;\n\n".to_vec();
    let lines = |file: &[u8], from: usize| file[from..].iter().filter(|&&b| b == b'\n').count();
    let mut runs = Vec::new();

    let data = file.len();
    let mut tuples = Vec::new();
    for statement in 0..20 {
        let start = file.len();
        file.extend_from_slice(b"INSERT INTO public.many VALUES\n");
        let head = "INSERT INTO public.many VALUES".len();
        for place in 0..7 {
            let i = statement * 7 + place;
            file.push(b'\t');
            let offset = file.len();
            let value = if i % 11 == 0 { format!("x\n{i}") } else { format!("v{i}") };
            let lines = lines(&file, data) as u64;
            tuples.push(Placed { offset, lines, statement: start, head, place: place as u64 });
            let end = if place == 6 { ";" } else { "," };
            file.extend_from_slice(format!("({i}, '{value}'){end}\n").as_bytes());
        }
    }
    runs.push((data, tuples));
    file.push(b'\n');

    let data = file.len();
    let mut tuples = Vec::new();
    for i in 0..60 {
        let start = file.len();
        let head = "INSERT INTO public.single VALUES".len();
        let offset = start + head + 1;
        let lines = lines(&file, data) as u64;
        tuples.push(Placed { offset, lines, statement: start, head, place: 0 });
        file.extend_from_slice(
            format!("INSERT INTO public.single VALUES ({i}, 'w');\n").as_bytes(),
        );
    }
    runs.push((data, tuples));
    (file, runs)
}

/// The checkpoints a run whose data is at `data` holds, its tuples
/// `tuples`: the first at least `SPACING` past the last, or the data.
fn expected(data: usize, tuples: &[Placed]) -> Vec<RunCheckpoint> {
    let mut since = data as u64;
    let mut checkpoints = Vec::new();
    for (row, tuple) in tuples.iter().enumerate() {
        if tuple.offset as u64 >= since + SPACING {
            since = tuple.offset as u64;
            checkpoints.push(RunCheckpoint {
                offset: (tuple.offset - data) as u64,
                lines: tuple.lines,
                row: row as u64,
                statement: (tuple.statement - data) as u64,
                head: tuple.head as u64,
                place: tuple.place,
            });
        }
    }
    checkpoints
}

/// The runs `spans` holds, in file order.
fn runs(spans: &[Span]) -> Vec<&Block> {
    spans
        .iter()
        .filter_map(|span| match &span.body {
            SpanBody::Data(DataBlock::Rows(block)) if block.syntax.is_insert() => Some(block),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_pass_records_each_run_s_checkpoints() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inserts.sql");
    let (file, placed) = inserts();
    std::fs::write(&path, &file).unwrap();
    let want: Vec<Vec<RunCheckpoint>> =
        placed.iter().map(|(data, tuples)| expected(*data, tuples)).collect();
    assert!(want.iter().all(|checkpoints| checkpoints.len() > 5), "{want:?}");
    let read = with_checkpoint_spacing(ReadOptions::default().with_chunk_size(CHUNK), SPACING);
    let check = |spans: &[Span], pass: &str| {
        let got: Vec<Vec<RunCheckpoint>> =
            runs(spans).iter().map(|block| block.record.checkpoints.clone()).collect();
        assert_eq!(got, want, "{pass}");
    };

    for (level, statistics) in
        [("metadata", StatisticsRequest::METADATA), ("data", StatisticsRequest::DATA)]
    {
        for jobs in [1usize, 4] {
            let source: Arc<dyn ByteRangeSource> = Arc::new(LocalFileSource::open(&path).unwrap());
            let opened = CacheMode::DISABLED.open_source(source).await.unwrap();
            let run = map_file(
                opened,
                read,
                &arranged(jobs),
                PostgresInvalidValues::Default,
                &statistics,
                &CancellationToken::new(),
            )
            .await
            .unwrap();
            check(&run.index.spans, &format!("{level} level, {jobs} jobs"));
        }
    }

    let source = LocalFileSource::open(&path).unwrap();
    let options = ScanOptions { read, ..ScanOptions::default() };
    check(&build_map(&source, &options).await.unwrap(), "build_map");
}
