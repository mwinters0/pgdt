//! **psql's line count in the map** (I102, `docs/design/decisions.md`,
//! "D180"): every block's address on the line psql numbers its header, every
//! map's frontier on the one psql numbers it, from the eager pass and a
//! serial metadata-level mapping pass alike, and an
//! offset inside a run turned into its line from there — each held to the
//! file's own LFs, counted naively.

use std::path::Path;
use std::sync::Arc;

use pgdt_dump::cache::CacheMode;
use pgdt_dump::internal::{Preamble, Prepass, line_at, scan_preamble};
use pgdt_dump::{ReadOptions, ScanOptions};
use pgdt_fixtures::{
    HAND_WRITTEN_INSERTS, all_fixtures, arranged, build_index, edge_cases, inserts,
};
use pgdt_io::{ByteRangeSource, LocalFileSource, Parallelism, ReadingRun};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::{DumpIndex, FileLine, PostgresInvalidValues};
use tokio_util::sync::CancellationToken;

/// The line psql numbers `offset` of `file` on: one past each LF before it.
fn psql_line(file: &[u8], offset: u64) -> FileLine {
    let lfs = file[..offset as usize].iter().filter(|&&b| b == b'\n').count();
    FileLine::FIRST.after(lfs as u64)
}

/// Assert that `index`, a map of `file`, numbers every block and its
/// frontier as psql does, and each run's first unread and first `\v`
/// statement's line, which its offset reads back from `source` as.
async fn assert_numbered(
    file: &[u8],
    source: &dyn ByteRangeSource,
    index: &DumpIndex,
    label: &str,
) {
    assert_eq!(index.line, psql_line(file, index.scanned_through), "{label}: frontier");
    for block in index.blocks() {
        let address = &block.address;
        let at = address.header_offset;
        assert_eq!(address.line, psql_line(file, at), "{label}: block at {at}");
        let record = &block.record;
        let statements = record.unread_statement.iter().map(|unread| unread.line);
        for relative in statements.chain(record.vertical_tab_statement) {
            let offset = address.data_offset + relative.offset;
            let line = address.line.after(relative.lines);
            assert_eq!(line, psql_line(file, offset), "{label}: statement at {offset}");
            for chunk in [1, 7, 1 << 20] {
                let read = line_at(source, address, offset, chunk).await.unwrap();
                assert_eq!(read, line, "{label}: statement at {offset}, {chunk}B chunk");
            }
        }
    }
}

/// **Every block of every fixture stands on the line psql numbers its
/// header**, and every map on the one it numbers the map's frontier: the
/// eager pass's over the whole file, and the prepass's where it stops, a
/// pending TOC comment's start where one precedes the first block or run.
#[tokio::test]
async fn every_fixture_s_blocks_stand_on_the_line_psql_numbers() {
    let hand_written = HAND_WRITTEN_INSERTS.iter().map(|name| inserts(name).0);
    for path in all_fixtures().into_iter().chain([edge_cases()]).chain(hand_written) {
        let label = path.display().to_string();
        let file = std::fs::read(&path).unwrap();
        let source = LocalFileSource::open(&path).unwrap();
        let index = build_index(&source, &ScanOptions::default()).await.unwrap();
        assert_numbered(&file, &source, &index, &label).await;
        let preamble = plain(prepass(&source).await.unwrap());
        assert_eq!(preamble.line, psql_line(&file, preamble.end), "{label}: prepass");
    }
}

/// The prepass over `source`, a run of its own.
async fn prepass(source: &dyn ByteRangeSource) -> pgdt_core::Result<Prepass> {
    let run = ReadingRun::new(Parallelism::default());
    scan_preamble(source, &pgdt_io::Holdings::new(), ReadOptions::default(), &run).await
}

/// A plain dump's preamble, which every file here holds.
fn plain(prepass: Prepass) -> Preamble {
    match prepass {
        Prepass::Preamble(preamble) => preamble,
        Prepass::Archive(_) => panic!("a plain dump met as an archive"),
    }
}

/// `text` mapped whole by `map_file` — its prepass, then the forward pass
/// resuming where it stopped — in `chunk`-byte reads.
async fn mapped(path: &Path, chunk: usize) -> DumpIndex {
    let local_file = LocalFileSource::open(path).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    let opened = CacheMode::DISABLED.open_source(source, &holdings).await.unwrap();
    let read = ReadOptions::default().with_chunk_size(chunk);
    let request = &StatisticsRequest::METADATA;
    let invalid = PostgresInvalidValues::Default;
    let token = CancellationToken::new();
    map_file(opened, read, &arranged(1), invalid, request, &token).await.unwrap().index
}

/// **A prepass stopping at a pending TOC comment numbers the line the
/// comment begins**, which the forward pass resuming there numbers on from:
/// ahead of a `COPY` header, of a run's first statement, and of a run of no
/// rows — addressed past its entry's last `--` line, ahead of the blank lines
/// before the next entry's — the file's end with no LF after it included.
#[tokio::test]
async fn a_prepass_stopping_at_a_comment_numbers_the_line_it_begins() {
    let preamble = "SET standard_conforming_strings = on;\n\n\
        CREATE TABLE public.t (id integer);\n\
        CREATE TABLE public.e (id integer);\n\n";
    let entry = |table: &str| {
        format!("--\n-- Data for Name: {table}; Type: TABLE DATA; Schema: public; Owner: o\n--\n\n")
    };
    let copy = format!("{}COPY public.t (id) FROM stdin;\n1\n2\n\\.\n\n", entry("t"));
    let run = format!(
        "{}INSERT INTO public.t VALUES (1);\n\nINSERT INTO public.t VALUES (2);\n",
        entry("t")
    );
    let files = [
        format!("{preamble}{copy}{run}"),
        format!("{preamble}{run}\n{copy}"),
        format!("{preamble}{}\n\n{copy}", entry("e")),
        format!("{preamble}{copy}{}", entry("e").trim_end()),
        format!("{preamble}{}", entry("e").trim_end()),
    ];
    let dir = tempfile::tempdir().unwrap();
    for (i, text) in files.iter().enumerate() {
        let path = dir.path().join(format!("{i}.sql"));
        std::fs::write(&path, text).unwrap();
        let source = LocalFileSource::open(&path).unwrap();
        let file = text.as_bytes();
        for chunk in [5, 64, 1 << 20] {
            let label = format!("file {i}, {chunk}B chunk");
            let index = mapped(&path, chunk).await;
            assert!(index.blocks().count() > 0, "{label}: a block");
            assert_numbered(file, &source, &index, &label).await;
        }
        let preamble = plain(prepass(&source).await.unwrap());
        assert_eq!(preamble.line, psql_line(file, preamble.end), "file {i}: prepass");
    }
}

/// **A run's first unread and first `\v` statement stand on the line psql
/// numbers each begins on**, whatever lines a literal or a tuple list spans
/// before it, a statement after a `;` on its line named by that line, in
/// every read size (`docs/design/decisions.md`, "D177").
#[tokio::test]
async fn a_run_s_unread_and_vertical_tab_statements_stand_on_their_lines() {
    let text = "SET standard_conforming_strings = on;\n\n\
        CREATE TABLE public.t (id integer, name text);\n\n\
        --\n-- Data for Name: t; Type: TABLE DATA; Schema: public; Owner: o\n--\n\n\
        INSERT INTO public.t VALUES (1, 'a\nb');\n\n\
        INSERT INTO public.t VALUES (2, 'c'); INSERT INTO public.t VALUES\n\t(3, E'\\v'),\n\t(4, 'd');\n\
        INSERT INTO public.t VALUES (5, 'e');\n\
        INSERT INTO public.t VALUES\n\t(6, 'f'),\n\t(7, 1 + 1);\n\
        INSERT INTO public.t VALUES (8, 2 * 2);\n";
    let file = text.as_bytes();
    let line_of = |start: &str| text.find(start).unwrap() as u64;
    let vertical_tab = line_of("INSERT INTO public.t VALUES (2, 'c');");
    let unread = line_of("INSERT INTO public.t VALUES\n\t(6");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lines.sql");
    std::fs::write(&path, text).unwrap();
    let source = LocalFileSource::open(&path).unwrap();
    for chunk in [5, 64, 1 << 20] {
        let label = format!("{chunk}B chunk");
        let index = mapped(&path, chunk).await;
        let [run] = &index.blocks().collect::<Vec<_>>()[..] else { panic!("{label}: one run") };
        let (address, record) = (&run.address, &run.record);
        let named = |line: pgdt_model::StatementLine| {
            let offset = address.data_offset + line.offset;
            (offset, address.line.after(line.lines))
        };
        let numbered = |offset| (offset, psql_line(file, offset));
        let read = record.unread_statement.map(|unread| named(unread.line));
        assert_eq!(read, Some(numbered(unread)), "{label}: unread");
        let read = record.vertical_tab_statement.map(named);
        assert_eq!(read, Some(numbered(vertical_tab)), "{label}: `\\v`");
        assert_numbered(file, &source, &index, &label).await;
    }
}
