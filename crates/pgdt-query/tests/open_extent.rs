//! A source whose extent is open until a read reaches its end
//! ([`pgdt_io::Extent::Open`]) — what a single gzip member is before its
//! first pass ends, built over a plain file ([`OpenUntilEnd`]) so every site
//! reading an extent meets one with no decoder beneath it.
//!
//! **The claim**: an open extent changes how a pass learns where the file
//! ends, never what it maps. A pass over one writes the map a pass over the
//! plain file writes, at any worker count, the interior split never cutting
//! it; a pass stopped short saves a map ending at its watermark, an open
//! extent beside it, which a dump refuses as incomplete and a later pass
//! finishes into the same map. **An archive's map is whole from its open
//! whether its end is known or not** (`docs/design/decisions.md`, "D315"): a
//! parse over one writes the plain file's map, or refuses as it does, and a
//! cold query reads its table and saves a map a dump reads through, its end
//! still open. **Nor does it lose a last line no newline ends**, wherever the
//! chunks fall.

use std::path::{Path, PathBuf};

use pgdt_codec::SchemaMode;
use pgdt_core::{Error, Result};
use pgdt_dump::cache::{self, CacheMode, CacheStatus, LoadedCache, Opened};
use pgdt_dump::{ReadOptions, ScanOptions, preamble_only};
use pgdt_fixtures::{
    EntryMethod, OpenUntilEnd, archive_fixture, arranged, compressed_as, recompressed_archive,
    remove_cache, tar_fixture, unplaced_archive,
};
use pgdt_io::OwnedSource;
use pgdt_io::{BuiltOver, Extent, LocalFileSource, Origin};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::{DiagnosticKind, DumpIndex, EntryData, PostgresInvalidValues, SpanBody};
use pgdt_query::{Dump, Inheritance};
use tokio_util::sync::CancellationToken;

mod common;

/// `source` mapped whole at the data level under `jobs` and `read`, its cache
/// beside `dump`.
async fn mapped(dump: &Path, source: OwnedSource, jobs: usize, read: ReadOptions) -> DumpIndex {
    parsed(dump, source, jobs, read).await.unwrap()
}

/// [`mapped`], or its refusal.
async fn parsed(
    dump: &Path,
    source: OwnedSource,
    jobs: usize,
    read: ReadOptions,
) -> Result<DumpIndex> {
    let mode = CacheMode::enabled(cache::colocated_path(dump));
    let run = map_file(
        mode.open_source(source).await?,
        read,
        &arranged(jobs),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await?;
    assert!(run.interrupted.is_none());
    Ok(run.index)
}

/// The cache beside `dump`, loaded against the plain file.
async fn loaded(dump: &Path) -> LoadedCache {
    let plain = LocalFileSource::open(dump).unwrap();
    match pgdt_dump::internal::load(&cache::colocated_path(dump), plain.dump()).await.unwrap() {
        CacheStatus::Loaded(loaded) => loaded,
        other => panic!("a saved cache loads, got {other:?}"),
    }
}

/// **The map does not depend on when the end became known.** At one worker
/// and at four, which the interior split would cut a plain file at, and in a
/// chunk that ends nowhere in particular, a pass over the open source writes
/// the plain file's map, and saves the exact extent it reached.
#[tokio::test]
async fn a_pass_over_an_open_extent_maps_what_the_plain_file_maps() {
    for (schema, flag_set) in [("types", "default"), ("statistics", "default")] {
        let fixture = common::fixture(16, schema, flag_set);
        let (_dir, dump) = common::sandboxed(&fixture, "dump.sql");
        let len = std::fs::metadata(&dump).unwrap().len();
        let plain = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
        let expected = mapped(&dump, plain, 1, ReadOptions::default()).await;

        let odd = ReadOptions::default().with_chunk_size(977);
        for (jobs, read) in [(1, ReadOptions::default()), (4, ReadOptions::default()), (4, odd)] {
            std::fs::remove_file(cache::colocated_path(&dump)).unwrap();
            let label = format!("{schema}/{flag_set} at {jobs} job(s), {read:?}");
            let index = mapped(&dump, OpenUntilEnd::over(&dump), jobs, read).await;
            assert_eq!(index, expected, "{label}");
            let saved = loaded(&dump).await;
            assert_eq!(saved.extent, Extent::Exact(len), "{label}");
            assert!(saved.is_complete(), "{label}");
            assert_eq!(saved.index, expected, "{label}");
        }
    }
}

/// **A last line no newline ends is read whatever the chunk**, one the text is
/// a whole number of among them, where the empty read meeting the end comes
/// after the last full chunk: a last statement mapped, and a last `COPY`
/// block cut off refused, as the plain file has them, over a gzip, a zstd and
/// an lz4 file. Real ones: a plain file this short has its end met by its
/// open's first read.
#[tokio::test]
async fn a_last_line_with_no_newline_is_read_over_an_open_extent() {
    let rows = "SET x = 1;\nCOPY public.t (a) FROM stdin;\n1\n2";
    let run = "SET x = 1;\nINSERT INTO public.t VALUES (1);\nINSERT INTO public.t VALUES (2);";
    let whole = format!("{rows}\n\\.\nSELECT 1;");
    let mut refused = 0;
    for text in [rows, run, &whole] {
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("dump.sql");
        std::fs::write(&plain, text).unwrap();
        let opened = CacheMode::DISABLED.open(&Origin::local(&plain)).await.unwrap();
        let expected = unsaved(opened, ReadOptions::default()).await;
        refused += usize::from(matches!(expected, Err(Error::UnterminatedCopyBlock { .. })));
        let wrapped = [".gz", ".zst", ".lz4"].map(|suffix| {
            let path = dir.path().join(format!("dump.sql{suffix}"));
            std::fs::write(&path, compressed_as(text.as_bytes(), suffix)).unwrap();
            path
        });
        for chunk in 1..=text.len() {
            let read = ReadOptions::default().with_chunk_size(chunk);
            for path in &wrapped {
                let opened = CacheMode::DISABLED.open(&Origin::local(path)).await.unwrap();
                assert_eq!(opened.source.extent().await.unwrap().exact(), None);
                let name = path.extension().unwrap().display();
                let label = format!("{text:?} as {name} in chunks of {chunk}");
                let mapped = unsaved(opened, read).await;
                assert_eq!(refusal(&mapped), refusal(&expected), "{label}");
                if let (Ok(mapped), Ok(expected)) = (&mapped, &expected) {
                    assert_eq!(mapped.spans, expected.spans, "{label}");
                }
            }
        }
    }
    assert_eq!(refused, 1, "the cut block alone is refused");
}

/// `opened` mapped whole at the data level by one reader under `read`, no
/// cache kept, or its refusal.
async fn unsaved(opened: Opened, read: ReadOptions) -> Result<DumpIndex> {
    let run = map_file(
        opened,
        read,
        &arranged(1),
        PostgresInvalidValues::Default,
        &StatisticsRequest::DATA,
        &CancellationToken::new(),
    )
    .await?;
    Ok(run.index)
}

/// **A first pass stopped short saves what it knows and no more**: its map
/// ends at its watermark with no span claiming the bytes after it, and its
/// extent is open — a cache no dump reads through, coverage stated without a
/// total — and a later pass finishes it into the map a single pass writes.
#[tokio::test]
async fn a_pass_stopped_short_saves_an_open_extent_and_resumes() {
    let fixture = common::fixture(16, "types", "default");
    let (_dir, dump) = common::sandboxed(&fixture, "dump.sql");
    let plain = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
    let expected = mapped(&dump, plain, 1, ReadOptions::default()).await;
    std::fs::remove_file(cache::colocated_path(&dump)).unwrap();

    // The preamble alone, read in chunks far shorter than the file, so the
    // scan stops before any read meets the end.
    let small = ReadOptions::default().with_chunk_size(512);
    let mode = CacheMode::enabled(cache::colocated_path(&dump));
    preamble_only(
        mode.open_source(OpenUntilEnd::over(&dump)).await.unwrap(),
        &ScanOptions { read: small, ..ScanOptions::default() },
    )
    .await
    .unwrap();

    let partial = loaded(&dump).await;
    let Extent::Open { at_least } = partial.extent else {
        panic!("a pass that never read the end records an open extent: {:?}", partial.extent);
    };
    let through = partial.index.scanned_through;
    assert!(through > 0 && at_least >= through, "{through} of at least {at_least}");
    assert!(!partial.is_complete());
    assert_eq!(partial.index.spans.last().map(|span| span.end), Some(through));
    assert!(!partial.index.spans.iter().any(|span| matches!(span.body, SpanBody::Unscanned)));
    assert!(
        !partial
            .index
            .diagnostics
            .iter()
            .any(|d| matches!(d.kind(), DiagnosticKind::TilingBroken { .. })),
        "a map ending at its watermark tiles what it covers: {:?}",
        partial.index.diagnostics
    );

    let Err(refused) =
        Dump::opened(mode.open_source(OpenUntilEnd::over(&dump)).await.unwrap()).await
    else {
        panic!("a map short of the end is refused");
    };
    assert!(
        matches!(refused, Error::MapIncomplete { scanned_through, size: None } if scanned_through == through),
        "{refused}"
    );
    assert!(refused.to_string().contains("a source whose end has not been read yet"), "{refused}");

    let index = mapped(&dump, OpenUntilEnd::over(&dump), 4, small).await;
    assert_eq!(index, expected);
    assert!(loaded(&dump).await.is_complete());
}

/// Where the data of each entry `index`'s archive places starts.
fn places(index: &DumpIndex) -> Vec<u64> {
    let place = |entry: &pgdt_model::ArchiveEntry| match entry.data {
        EntryData::At(at) => Some(at),
        EntryData::None | EntryData::Unplaced | EntryData::Cut => None,
    };
    index.archive.as_ref().unwrap().entries.iter().filter_map(place).collect()
}

/// The map the archive at `path` opens with.
async fn stated(path: &Path) -> DumpIndex {
    let opened = CacheMode::DISABLED.open(&Origin::local(path)).await.unwrap();
    opened.contents.unwrap().index
}

/// The `statistics` schema's archives, longer than an open's first read, the
/// data of its first table near their start, copied into `dir`: a tar, and one
/// written uncompressed to a file and to a pipe.
async fn long_archives(dir: &Path) -> [PathBuf; 3] {
    let tar = dir.join("statistics.tar");
    std::fs::copy(tar_fixture(16, "statistics", "tar"), &tar).unwrap();
    let custom = archive_fixture(16, "statistics", "custom").0;
    let places = places(&stated(&custom).await);
    let row = |rest: &[u8]| rest.iter().position(|b| *b == b'\n').map_or(rest.len(), |at| at + 1);
    let uncompressed =
        recompressed_archive(&std::fs::read(&custom).unwrap(), &places, EntryMethod::None, row);
    let written = dir.join("statistics.dump");
    std::fs::write(&written, &uncompressed).unwrap();
    let places = self::places(&stated(&written).await);
    let piped = dir.join("statistics-piped.dump");
    std::fs::write(&piped, unplaced_archive(&uncompressed, &places)).unwrap();
    [tar, written, piped]
}

/// Each archive a test reads over an open extent, by the path it is copied
/// to: written to a file, to a pipe, cut, uncompressed, of `INSERT`s, and as
/// a tar, each at three majors; the large objects' at two, and written to a
/// pipe by hand, which states where none of them is; and those longer than an
/// open's first read ([`long_archives`]), each whole and the tar and the piped
/// one cut inside their second table's data.
async fn archives(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut copy = |from: &Path, name: String| {
        let to = dir.join(name);
        std::fs::copy(from, &to).unwrap();
        out.push(to);
    };
    for version in pgdt_fixtures::SAMPLED_VERSIONS {
        for set in ["custom", "custom-pipe", "custom-cut", "custom-uncompressed", "custom-inserts"]
        {
            copy(&archive_fixture(version, "edge_cases", set).0, format!("{version}-{set}.dump"));
        }
        for set in ["tar", "tar-inserts"] {
            copy(&tar_fixture(version, "edge_cases", set), format!("{version}-{set}.tar"));
        }
    }
    for version in [16, pgdt_fixtures::NEWEST_VERSION] {
        copy(&archive_fixture(version, "objects", "custom").0, format!("{version}-objects.dump"));
        copy(&tar_fixture(version, "objects", "tar"), format!("{version}-objects.tar"));
    }
    let written = dir.join("16-objects.dump");
    let places = places(&stated(&written).await);
    let piped = dir.join("16-objects-piped.dump");
    std::fs::write(&piped, unplaced_archive(&std::fs::read(&written).unwrap(), &places)).unwrap();
    out.push(piped);
    let [tar, written, piped] = long_archives(dir).await;
    for whole in [&tar, &piped] {
        let cut = whole.with_file_name(format!("cut-{}", whole.file_name().unwrap().display()));
        std::fs::write(&cut, &std::fs::read(whole).unwrap()[..600 * 1024]).unwrap();
        out.push(cut);
    }
    out.extend([tar, written, piped]);
    out
}

/// What a parse refused with, as a test compares it.
fn refusal(read: &Result<DumpIndex>) -> Option<String> {
    read.as_ref().err().map(ToString::to_string)
}

/// **A parse over an archive whose end is not known writes the plain file's
/// map, or refuses as it does**, saving the same cache, by one reader and by
/// four: its places found and its end learnt by the walk, and the end read on
/// to where nothing walked there (`docs/design/decisions.md`, "D315").
#[tokio::test]
async fn an_archive_over_an_open_extent_parses_as_the_plain_file_does() {
    let dir = tempfile::tempdir().unwrap();
    let (mut refused, mut open) = (0, 0);
    for dump in archives(dir.path()).await {
        let len = std::fs::metadata(&dump).unwrap().len();
        let opened = CacheMode::DISABLED.open_source(OpenUntilEnd::over(&dump)).await.unwrap();
        let open_end = opened.contents.unwrap().index.scanned_through;
        assert_eq!(open_end < len, len > 1 << 19, "{}: {open_end} of {len}", dump.display());
        open += usize::from(open_end < len);
        let plain = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
        let expected = parsed(&dump, plain, 1, ReadOptions::default()).await;
        let expected_cache = loaded(&dump).await;
        refused += usize::from(expected.is_err());
        for jobs in [1, 4] {
            remove_cache(&cache::colocated_path(&dump));
            let label = format!("{} at {jobs} job(s)", dump.display());
            let read = parsed(&dump, OpenUntilEnd::over(&dump), jobs, ReadOptions::default()).await;
            assert_eq!(refusal(&read), refusal(&expected), "{label}");
            if let (Ok(read), Ok(expected)) = (&read, &expected) {
                assert_eq!(read, expected, "{label}");
            }
            let saved = loaded(&dump).await;
            assert_eq!(saved.index, expected_cache.index, "{label}");
            assert!(saved.is_complete(), "{label}");
            if expected.is_ok() {
                assert_eq!(saved.extent, Extent::Exact(len), "{label}");
            }
        }
    }
    assert_eq!((refused, open), (5, 5), "the cut archives refuse, and the long ones open open");
}

/// **A cold query over an archive whose end is not known reads its table and
/// saves a map a dump reads through**, its end still open where nothing read
/// to it: the table's rows the plain file's, and every table the plain map
/// lists listed (`docs/design/decisions.md`, "D315"). Each archive is longer
/// than the open's first read, and the table's data lies near its start: a
/// tar, and one written uncompressed to a file and to a pipe.
#[tokio::test]
async fn a_cold_query_over_an_open_extent_keeps_a_whole_map() {
    let dir = tempfile::tempdir().unwrap();
    let table = "public.long_min";
    for dump in long_archives(dir.path()).await {
        let label = dump.display().to_string();
        assert!(std::fs::metadata(&dump).unwrap().len() > 1 << 19, "{label}");
        let plain = OwnedSource::from(LocalFileSource::open(&dump).unwrap());
        let whole = common::mapped(plain, &StatisticsRequest::default()).await;
        let expected = whole.table(&common::selector(table)).unwrap().unwrap();
        let expected = common::read(&expected, SchemaMode::Typed, Inheritance::default()).await;

        let mode = CacheMode::enabled(cache::colocated_path(&dump));
        let cold = common::Cold { cache: mode.clone(), ..common::Cold::default() };
        let read = cold.table(OpenUntilEnd::over(&dump), table, SchemaMode::Typed).await;
        let read = read.unwrap().unwrap();
        let rows = common::read(&read, SchemaMode::Typed, Inheritance::default()).await;
        assert_eq!(rows.unwrap(), expected.unwrap(), "{label}");
        let saved = loaded(&dump).await;
        assert!(matches!(saved.extent, Extent::Open { .. }), "{label}: {:?}", saved.extent);
        assert!(saved.is_complete(), "{label}");
        assert!(saved.index.scanned_through < whole.index().scanned_through, "{label}");
        let broken =
            |d: &pgdt_model::Diagnostic| matches!(d.kind(), DiagnosticKind::TilingBroken { .. });
        assert!(!saved.index.diagnostics.iter().any(broken), "{label}");
        let opened = Dump::opened(mode.open_source(OpenUntilEnd::over(&dump)).await.unwrap());
        assert_eq!(opened.await.unwrap().tables(), whole.tables(), "{label}");
    }
}
