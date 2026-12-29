//! **What several readers read of a block whose end is stated before it is
//! read**, by its map where it is read again and by its entry where an archive
//! holds it unread: it is entered at the width, no piece of it is cut past that
//! end (`docs/design/decisions.md`, "D341"), and one no longer ending there is
//! refused as one reader refuses it.

use std::future::Future;
use std::ops::Range;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use pgdt_core::Error;
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::{CacheMode, colocated_path};
use pgdt_fixtures::{
    WideRows, WideStored, arranged, sandboxed, tar_fixture, tar_members, wide_archive,
};
use pgdt_io::{ByteRangeSource, Extent, LocalFileSource, OwnedSource, Partitioning};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_mapping::{MapRun, map_file};
use pgdt_model::PostgresInvalidValues;
use tokio_util::sync::CancellationToken;
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt};

/// What each read asks for.
const CHUNK: usize = 64;

/// The bytes a piece of a plain file holds, at a chunk this short.
const PIECE: u64 = 512;

/// The readers of each split.
const JOBS: usize = 4;

/// A file whose reads are recorded, by the bytes each asked for.
struct Recorded {
    inner: Arc<dyn ByteRangeSource>,
    reads: Mutex<Vec<Range<u64>>>,
}

impl ByteRangeSource for Recorded {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = pgdt_core::Result<Bytes>> + Send + '_>> {
        self.reads.lock().unwrap().push(offset..offset + len as u64);
        self.inner.read_range(offset, len)
    }
    fn extent(&self) -> Pin<Box<dyn Future<Output = pgdt_core::Result<Extent>> + Send + '_>> {
        self.inner.extent()
    }
    fn partitions(&self, range: Range<u64>, chunk: usize, budget: u64) -> Partitioning {
        self.inner.partitions(range, chunk, budget)
    }
}

/// Each lap a pass's probe timed (`interior/width.rs`): the pieces it held,
/// and whether it held its block's end.
#[derive(Clone, Default)]
struct Laps(Arc<Mutex<Vec<(u64, bool)>>>);

impl Visit for Laps {
    fn record_u64(&mut self, field: &Field, value: u64) {
        if field.name() == "pieces" {
            self.0.lock().unwrap().last_mut().unwrap().0 = value;
        }
    }
    fn record_bool(&mut self, field: &Field, value: bool) {
        if field.name() == "closes" {
            self.0.lock().unwrap().last_mut().unwrap().1 = value;
        }
    }
    fn record_debug(&mut self, _: &Field, _: &dyn std::fmt::Debug) {}
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Laps {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        if event.metadata().target() == "pgdt::probe" {
            self.0.lock().unwrap().push((0, false));
            event.record(&mut self.clone());
        }
    }
}

/// A parse of `path` over the cache beside it by `jobs` readers, with the reads
/// it made of that file and the laps its split was read in.
async fn parsed(
    path: &Path,
    request: &StatisticsRequest,
    jobs: usize,
) -> (pgdt_core::Result<MapRun>, Vec<Range<u64>>, Vec<(u64, bool)>) {
    let laps = Laps::default();
    let subscriber = tracing_subscriber::registry().with(laps.clone());
    let _default = tracing::subscriber::set_default(subscriber);
    let source = OwnedSource::from(LocalFileSource::open(path).unwrap());
    let reads = Mutex::default();
    let (recorded, source) = source.wrapped(|inner| Recorded { inner, reads });
    let opened = CacheMode::enabled(colocated_path(path)).open_source(source).await.unwrap();
    recorded.reads.lock().unwrap().clear();
    let read = ReadOptions::default().with_chunk_size(CHUNK);
    let (invalid, cancel) = (PostgresInvalidValues::Default, CancellationToken::new());
    let run = map_file(opened, read, &arranged(jobs), invalid, request, &cancel).await;
    let (reads, laps) = (recorded.reads.lock().unwrap().clone(), laps.0.lock().unwrap().clone());
    (run, reads, laps)
}

/// The laps of each block, whose last holds its end.
fn blocks(laps: &[(u64, bool)]) -> impl Iterator<Item = &[(u64, bool)]> {
    laps.split_inclusive(|(_, closes)| *closes)
}

/// **A block read again is entered at the width and cut no further than its map
/// says it ends**: its opening lap holds as many pieces as any, and no read
/// begins past its terminator, though the file goes on.
#[tokio::test]
async fn a_block_read_again_is_cut_to_the_end_its_map_states() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("again.sql");
    let mut file = String::from(
        "CREATE TABLE public.t (\n    a integer\n);\n\nCOPY public.t (a) FROM stdin;\n",
    );
    (1000..4000).for_each(|i| file.push_str(&format!("{i}\n")));
    file.push_str("\\.\n\n");
    file.push_str(&"SELECT 1;\n".repeat(1000));
    std::fs::write(&path, &file).unwrap();

    let (first, ..) = parsed(&path, &StatisticsRequest::METADATA, 1).await;
    let end = first.unwrap().index.blocks().next().unwrap().address.end_offset;
    assert!(end + 4 * PIECE < file.len() as u64);
    let (again, reads, laps) = parsed(&path, &StatisticsRequest::DATA, JOBS).await;
    assert!(again.unwrap().index.blocks().all(|block| block.record.statistics.is_some()));
    assert!(!reads.is_empty() && reads.iter().all(|read| read.start < end), "{reads:?}, {end}");
    assert_eq!(laps[0], (JOBS as u64, false), "{laps:?}");
}

/// **An archive's unread block is entered at the width and read no further than
/// its entry**: every member of a tar holding rows, of a `COPY` block or of an
/// `INSERT` run, none being cut past its end into the member after it.
#[tokio::test]
async fn an_archive_s_unread_block_is_cut_to_the_end_of_its_entry() {
    let (_dir, blocks) = sandboxed(&tar_fixture(16, "statistics", "tar"), "a.tar");
    cut_to_the_end_of_its_entry(&blocks, b"\\.\n", 4).await;
    let dir = tempfile::tempdir().unwrap();
    let run = wide_archive(dir.path(), WideStored::Tar, (WideRows::Inserts, 2000), |text| text);
    cut_to_the_end_of_its_entry(&run.await, b"INSERT INTO ", 1).await;
}

/// The members of the tar at `path` holding `holds` and long enough to be cut,
/// `least` of them or more, are each entered at the width and cut to their ends.
async fn cut_to_the_end_of_its_entry(path: &Path, holds: &[u8], least: usize) {
    let bytes = std::fs::read(path).unwrap();
    let members: Vec<Range<u64>> = tar_members(&bytes)
        .into_iter()
        .filter(|(name, held)| {
            name.ends_with(".dat") && held.windows(holds.len()).any(|w| w == holds)
        })
        .filter(|(_, held)| held.len() as u64 > 2 * PIECE * JOBS as u64)
        .map(|(_, held)| {
            let at = bytes.windows(held.len()).position(|w| w == held).unwrap() as u64;
            at..at + held.len() as u64
        })
        .collect();
    assert!(members.len() >= least, "{members:?}");
    let (run, reads, laps) = parsed(path, &StatisticsRequest::METADATA, JOBS).await;
    assert_eq!(run.unwrap().index.unread().count(), 0);
    for member in &members {
        let within = |read: &&Range<u64>| member.contains(&read.start);
        assert!(reads.iter().filter(within).count() > 0, "{member:?}");
        assert!(reads.iter().filter(within).all(|read| read.end <= member.end), "{member:?}");
    }
    let opening: Vec<_> = blocks(&laps).map(|laps| laps[0]).filter(|(_, closes)| !closes).collect();
    assert!(opening.len() >= members.len(), "{laps:?}");
    assert!(opening.iter().all(|(pieces, _)| *pieces == JOBS as u64), "{opening:?}");
}

/// **A block no longer ending where its map says is a changed one at any number
/// of readers**, its terminator gone from the file as well as moved past that
/// end, where no piece looks for it.
#[tokio::test]
async fn a_block_ending_nowhere_near_its_map_s_end_is_refused_as_changed() {
    let ddl = "CREATE TABLE public.t (\n    a integer\n);\n\n";
    let rows = format!("COPY public.t (a) FROM stdin;\n{}", "1000\n".repeat(2000));
    let after = "11\n".repeat(2000);
    for (closes, moved) in [("11\n", String::new()), ("11\n", "\\.\n".to_owned())] {
        let mapped = format!("{ddl}{rows}\\.\n{after}");
        let mut changed = format!("{ddl}{rows}{closes}{after}");
        changed.truncate(changed.len() - moved.len());
        changed.push_str(&moved);
        assert_eq!(mapped.len(), changed.len());
        for jobs in [1, JOBS] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("changed.sql");
            std::fs::write(&path, &mapped).unwrap();
            parsed(&path, &StatisticsRequest::METADATA, 1).await.0.unwrap();
            std::fs::write(&path, &changed).unwrap();
            let (read, ..) = parsed(&path, &StatisticsRequest::DATA, jobs).await;
            let refused = read.map(|_| ()).expect_err("the block changed");
            let named = matches!(
                &refused,
                Error::CachedBlockChanged { path: Some(_), header_offset }
                    if header_offset.offset() == ddl.len() as u64
            );
            assert!(named, "{jobs} readers, moved {moved:?}: {refused}");
        }
    }
}

/// **So is one whose `\.` has lost its LF to the file's end**, which its map says
/// it had, at any number of readers.
#[tokio::test]
async fn a_block_whose_terminator_lost_its_newline_is_refused_as_changed() {
    let header = "COPY public.t (a) FROM stdin;\n";
    let rows = "1000\n".repeat(2000);
    let (mapped, changed) = (format!("{header}{rows}\\.\n"), format!("{header}1{rows}\\."));
    assert_eq!(mapped.len(), changed.len());
    for jobs in [1, JOBS] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("changed.sql");
        std::fs::write(&path, &mapped).unwrap();
        parsed(&path, &StatisticsRequest::METADATA, 1).await.0.unwrap();
        std::fs::write(&path, &changed).unwrap();
        let (read, ..) = parsed(&path, &StatisticsRequest::DATA, jobs).await;
        let refused = read.map(|_| ()).expect_err("the block changed");
        assert!(matches!(refused, Error::CachedBlockChanged { .. }), "{jobs} readers: {refused}");
    }
}
