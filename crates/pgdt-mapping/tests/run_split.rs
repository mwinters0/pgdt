//! **A mapping pass reading an `INSERT` run in pieces maps what its serial
//! read does** (`docs/design/decisions.md`, "D199"): each run offered whole at
//! its start, read a window of pieces at a time on workers, guessed, settled
//! and folded in file order — its map, record and findings, or the refusal
//! that fails it, the serial pass's at every worker count, under each value
//! mode and level. `crates/pgdt/tests/determinism.rs` holds every generated
//! fixture's cache to the serial one byte for byte; this holds the
//! hand-written runs, a refusal among them, and that the split is taken.

use std::future::Future;
use std::ops::Range;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use bytes::Bytes;
use pgdt_core::Result;
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::CacheMode;
use pgdt_fixtures::HAND_WRITTEN_INSERTS;
use pgdt_io::{
    ByteRangeSource, CompressionIndex, Extent, LocalFileSource, Parallelism, Partitioning,
    WaitPolicy,
};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::{
    RowGroupSize, StatisticsRequest, StatisticsSelection, StatisticsSizing,
};
use pgdt_model::PostgresInvalidValues;
use tokio_util::sync::CancellationToken;

/// `jobs` workers stated under no allowance, as `checkpoints.rs` writes it.
fn arranged(jobs: usize) -> pgdt_io::Arrangement {
    let request = pgdt_io::ArrangementRequest {
        jobs: pgdt_io::Jobs::Stated(jobs),
        ..pgdt_io::ArrangementRequest::recommended(jobs, None)
    };
    pgdt_io::Arrangement::resolve(&pgdt_io::Allowance::NoneFound, request)
}

/// A local file, each read's offset recorded in the order it was asked for.
struct Recording {
    inner: LocalFileSource,
    reads: Mutex<Vec<u64>>,
}

impl ByteRangeSource for Recording {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        self.reads.lock().unwrap().push(offset);
        self.inner.read_range(offset, len)
    }
    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        self.inner.extent()
    }
    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        self.inner.modified()
    }
    fn stored_size(&self) -> Pin<Box<dyn Future<Output = Result<u64>> + Send + '_>> {
        self.inner.stored_size()
    }
    fn hint_read_size(&self, len: usize) {
        self.inner.hint_read_size(len);
    }
    fn compression_index(&self) -> Option<CompressionIndex> {
        self.inner.compression_index()
    }
    fn partitions(&self, range: Range<u64>) -> Partitioning {
        self.inner.partitions(range)
    }
    fn default_workers(&self) -> pgdt_io::Recommendation {
        self.inner.default_workers()
    }
    fn hint_parallelism(&self, parallelism: Parallelism) {
        self.inner.hint_parallelism(parallelism);
    }
    fn hint_wait_policy(&self, policy: WaitPolicy) {
        self.inner.hint_wait_policy(policy);
    }
    fn hint_cancellation(&self, cancel: CancellationToken) {
        self.inner.hint_cancellation(cancel);
    }
}

/// The file at `path` mapped at `jobs` workers, reading `chunk` bytes a read,
/// under `statistics` and `invalid`: its map, or the refusal that failed it,
/// as text, and whether a read went back behind one before it — which a
/// serial pass does too, attaching its spans' text after the scan
/// (`attach_text`) and back-filling a run that keeps nothing, so it alone
/// does not show a run was read in pieces.
async fn mapped(
    path: &Path,
    jobs: usize,
    chunk: usize,
    (statistics, invalid): (&StatisticsRequest, PostgresInvalidValues),
) -> (String, bool) {
    let recording = Arc::new(Recording {
        inner: LocalFileSource::open(path).unwrap(),
        reads: Mutex::default(),
    });
    let source: Arc<dyn ByteRangeSource> = recording.clone();
    let opened = CacheMode::DISABLED.open_source(source).await.unwrap();
    let read = ReadOptions::default().with_chunk_size(chunk);
    let cancel = CancellationToken::new();
    let run = map_file(opened, read, &arranged(jobs), invalid, statistics, &cancel).await;
    let shown = match run {
        Ok(run) => format!("{:?}", run.index),
        Err(error) => format!("Err({error})"),
    };
    let reads = recording.reads.lock().unwrap();
    (shown, reads.windows(2).any(|pair| pair[1] < pair[0]))
}

/// A dump of two runs of `public.t`'s, written as `--rows-per-insert=5` and
/// as `--inserts` write them, holding a value across lines, a `\v` and, where
/// `refusing`, a field `int4in` refuses, after the DDL declaring it.
fn runs(refusing: bool) -> String {
    let mut file = String::from(
        "SET standard_conforming_strings = on;\n\n\
         CREATE TABLE public.t (\n    a integer,\n    b text\n);\n\n\
         CREATE TABLE public.u (\n    a integer,\n    b text\n);\n\n",
    );
    for statement in 0..40 {
        file.push_str("INSERT INTO public.t VALUES\n");
        for place in 0..5 {
            let i = statement * 5 + place;
            let value = match i {
                _ if i % 13 == 0 => format!("'x\n{i}\ny'"),
                _ if i % 31 == 0 => format!("E'a\\v{i}'"),
                _ => format!("'v{i}'"),
            };
            let a = if refusing && i == 151 { "'w'".to_owned() } else { i.to_string() };
            let end = if place == 4 { ";" } else { "," };
            file.push_str(&format!("\t({a}, {value}){end}\n"));
        }
    }
    file.push_str("\n\n");
    for i in 0..120 {
        let value = if i % 17 == 0 { format!("'p\n{i}'") } else { format!("'q{i}'") };
        file.push_str(&format!("INSERT INTO public.u VALUES ({i}, {value});\n"));
    }
    file.push_str("\n\n--\n-- end\n--\n\n");
    file
}

/// The passes a run is mapped under: a data-level parse gathering at a small
/// size under each value mode, and a metadata-level one.
fn passes() -> Vec<(StatisticsRequest, PostgresInvalidValues)> {
    let data = StatisticsRequest {
        selection: StatisticsSelection::DATA,
        sizing: StatisticsSizing::Stated(RowGroupSize::new(64).unwrap()),
    };
    vec![
        (data.clone(), PostgresInvalidValues::Default),
        (data.clone(), PostgresInvalidValues::Ignore),
        (data, PostgresInvalidValues::Strict),
        (StatisticsRequest::METADATA, PostgresInvalidValues::Default),
    ]
}

/// **Each dump at `paths` maps at every worker count as it maps serially**,
/// read 8 and 64 bytes at a time under each of [`passes`]: how many of those
/// maps cut a run.
async fn hold(paths: &[&Path]) -> usize {
    let mut cut = 0;
    for path in paths {
        for (statistics, invalid) in passes() {
            for chunk in [8, 64] {
                let pass = (&statistics, invalid);
                let (serial, _) = mapped(path, 1, chunk, pass).await;
                for jobs in [2, 3, 8] {
                    let (split, reread) = mapped(path, jobs, chunk, pass).await;
                    let at =
                        format!("{}: {jobs} jobs, {chunk} a read, {invalid:?}", path.display());
                    assert_eq!(split, serial, "{at}");
                    cut += usize::from(reread);
                }
            }
        }
    }
    cut
}

/// **A run read in pieces maps as it maps serially**, cut inside its
/// multi-line values and its statements, a refusal failing the pass where the
/// serial pass fails, and a `\v` kept apart — and its pieces are read by
/// workers, not by the serial pass.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_run_mapped_in_pieces_maps_as_it_maps_serially() {
    let dir = tempfile::tempdir().unwrap();
    let mut paths = Vec::new();
    for refusing in [false, true] {
        let path = dir.path().join(format!("refusing-{refusing}.sql"));
        std::fs::write(&path, runs(refusing)).unwrap();
        paths.push(path);
    }
    let paths: Vec<&Path> = paths.iter().map(|path| path.as_path()).collect();
    assert!(hold(&paths).await > 0, "no map cut a run");
}

/// **Every hand-written `INSERT` dump maps in pieces as it maps serially**:
/// the ceiling's forms, a refusal, a dump with no DDL and one under
/// `standard_conforming_strings = off`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_hand_written_insert_dump_maps_in_pieces_as_it_maps_serially() {
    let paths: Vec<_> =
        HAND_WRITTEN_INSERTS.iter().map(|name| pgdt_fixtures::inserts(name).0).collect();
    let paths: Vec<&Path> = paths.iter().map(|path| path.as_path()).collect();
    assert!(hold(&paths).await > 0, "no map cut a run");
}
