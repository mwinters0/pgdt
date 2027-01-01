//! **A piece reading its last line past its own rows draws for a decode it
//! makes there, and for none it does not**, over an indexed stream whose
//! parcels its neighbour is to decode (`docs/design/decisions.md`, "D348").

use std::time::Duration;

use pgdt_io::internal::{settled_poll, waiting_ledger, zstd_indexed_in_memory};
use pgdt_io::{Admission, CompressedFileSource, CompressionIndex, Draw};

use super::*;

/// What each read asks for, of a parcel of 128 KiB.
const CHUNK: usize = 1 << 10;

/// The room beside the earlier line, which any line held here fits and no
/// decode does.
const ROOM: u64 = 64 << 10;

/// A stream of a block's rows or a run's statements, its parcels whole decodes,
/// and a row of it running from inside one into the next.
struct Straddled {
    text: String,
    /// Where the row begins that crosses.
    line: u64,
    /// The first parcel start past the row's own.
    own_end: u64,
    source: OwnedSource,
    /// The plain text, and what holds both files.
    plain: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

/// `opens`, rows as `row` writes them, and `ends`: one of `long` bytes of a value
/// beginning a little before the third parcel does.
fn straddled(opens: &str, row: impl Fn(&str) -> String, long: usize, ends: &str) -> Straddled {
    let cross = 2 * (128 << 10);
    let mut text = opens.to_owned();
    let mut line = 0;
    while text.len() < 5 * (128 << 10) {
        let crosses = line == 0 && text.len() + 200 > cross;
        if crosses {
            line = text.len() as u64;
        }
        let value = if crosses { "y".repeat(long) } else { format!("{:08}", text.len()) };
        text.push_str(&row(&value));
    }
    text.push_str(ends);
    let dir = tempfile::tempdir().unwrap();
    let (plain, path) = (dir.path().join("plain.sql"), dir.path().join("dump.sql.zst"));
    std::fs::write(&plain, &text).unwrap();
    let file = pgdt_fixtures::compressed_as(text.as_bytes(), ".zst");
    std::fs::write(&path, &file).unwrap();
    // A parcel a block of the frame, and one pallet of them all.
    let index = CompressionIndex::Zstd(zstd_indexed_in_memory(&file, 1, 2 << 20));
    let source = CompressedFileSource::with_index(&path, index).unwrap();
    let source = OwnedSource::built(Arc::new(source));
    let own_end = cross as u64;
    Straddled { text, line, own_end, source, plain, _dir: dir }
}

impl Straddled {
    /// How a piece ending at `own_end` reads, and what past it is drawn for by.
    fn how(&self) -> (PartitionRead, PastOwn) {
        let advice = self.source.partitions(0..self.text.len() as u64, CHUNK, u64::MAX);
        let how = advice.partition_read().clone();
        let PartitionRead::Whole { starts } = &how else { panic!("read by whole parcels") };
        assert!(starts.contains(&self.own_end), "{starts:?}");
        let decoded = advice.decoded().expect("an indexed stream says").clone();
        assert!(decoded.bytes() > ROOM);
        assert_eq!(
            decoded.bytes() + CHUNK as u64,
            advice.partition_bytes(),
            "a reader's but its chunk"
        );
        (how, PastOwn { decoded, from: self.own_end })
    }

    /// **`piece` waits for a decode of its own past its rows, its neighbour's
    /// parcel in no memory, and for nothing where it is**: what each reading of it,
    /// on a ledger with room for no decode, answers.
    /// The one waiting is keyed at `at`.
    async fn draws<P, F>(&self, piece: impl Fn(PastOwn, Ledger) -> F, at: u64, arm: &str) -> [P; 2]
    where
        F: Future<Output = P>,
    {
        let (_, past) = self.how();
        let (ledger, earlier) = waiting_ledger(ROOM);
        let mut reading = Box::pin(piece(past.clone(), ledger.clone()));
        assert!(settled_poll(reading.as_mut()).is_pending(), "{arm}: it waits on its draw");
        assert_eq!(ledger.waiting(), [Position::in_file(at)], "{arm}: under its line's key");
        // As many parcels as the list keeps, so its own last is held by it or by none.
        for other in [0, 2, 3, 4] {
            self.source.read_range(other * (128 << 10), 1).await.unwrap();
        }
        let own = past.decoded.at_hand(self.own_end - 1..self.own_end);
        assert!(own.is_none(), "{arm}: it waits holding a parcel");
        drop(earlier);
        let drew = reading.await;
        assert_eq!(ledger.drawn(), 0, "{arm}: returned as it ended");

        // Its neighbour's first parcel, held as a reader in it holds it.
        let (ledger, _earlier) = waiting_ledger(ROOM);
        let _held = self.source.read_range(self.own_end, 1).await.unwrap();
        let reading = tokio::time::timeout(Duration::from_secs(60), piece(past, ledger));
        [drew, reading.await.expect("it draws nothing, so waits for nothing")]
    }
}

/// **A block's piece draws for the parcel it decodes past its own rows**, and
/// draws none another holds; and one whose last line ends in a parcel of its own
/// reads nothing past it.
#[tokio::test]
async fn a_piece_s_last_line_draws_for_a_decode_of_its_own() {
    // Its field held whole, longer than a chunk and within one, and streamed: the
    // first draws for its line beside the decode, and the others for that alone.
    let held = |kept| -> Arc<dyn FieldCount> {
        Arc::new(ScannedOn { tested: vec![(0, kept)], threads: std::sync::Mutex::default() })
    };
    let head = Kept::Head(8);
    for (long, kept) in [(5 * CHUNK, Kept::Whole), (400, Kept::Whole), (5 * CHUNK, head)] {
        let opens = "COPY public.t (a) FROM stdin;\n";
        let row = |value: &str| format!("{value}\n");
        let file = straddled(opens, row, long, "\\.\n\n");
        let (from, size) = (opens.len() as u64, file.text.len() as u64);
        let rows = |to: u64| file.text[opens.len()..to as usize].lines().count() as u64;
        let options = ScanOptions {
            read: ReadOptions::default().with_chunk_size(CHUNK),
            parallelism: Parallelism::default(),
        };
        let how = file.how().0;
        let scan = async |file: &Straddled, past, ledger: Ledger, to| {
            let cancel = CancellationToken::new();
            let ctx = reads(&file.source, &options, &ledger, &cancel, size);
            let recorder = Recorder::new(Position::in_file(from), FileLine::FIRST);
            let recorder = recorder.with_census(1, held(kept));
            let (scans, read) = scan_partition(
                &ctx,
                (how.clone(), past),
                PieceEntry::RowStart,
                (&Position::in_file(0), from..to),
                Extent::Exact(size),
                recorder.piece(),
                OwnRead(None),
            )
            .await;
            read.unwrap();
            scans.iter().map(|scan| scan.rows).sum::<u64>()
        };
        let arm = format!("a row of {long}, {kept:?}");
        let at = if kept == Kept::Whole { file.line } else { file.own_end };
        let read = file
            .draws(|past, ledger| scan(&file, Some(past), ledger, file.own_end), at, &arm)
            .await;
        assert_eq!(read, [rows(file.own_end); 2], "{arm}");

        // Ended inside a parcel of its own, its last row in that parcel too.
        let (ledger, _earlier) = waiting_ledger(ROOM);
        let (file, end) = (straddled(opens, row, long, "\\.\n\n"), file.line - 4 * CHUNK as u64);
        let past = PastOwn { from: end, ..file.how().1 };
        let scan = scan(&file, Some(past), ledger, end);
        let read = tokio::time::timeout(Duration::from_secs(60), scan).await;
        assert_eq!(read.expect("its parcel is its own"), rows(end), "{arm}");
    }
}

/// **A run's piece draws for one so too**, its last statement longer than a chunk
/// and within it.
#[tokio::test]
async fn a_run_piece_s_last_statement_draws_for_a_decode_of_its_own() {
    for long in [5 * CHUNK, 400] {
        let row = |value: &str| format!("INSERT INTO public.u (a) VALUES ('{value}');\n");
        let opens = "SET standard_conforming_strings = on;\n\n";
        let file = straddled(opens, row, long, "\n\n--\n-- end\n--\n\n");
        let size = file.text.len() as u64;
        let read = ReadOptions::default().with_chunk_size(CHUNK);
        let options = ScanOptions { read, parallelism: Parallelism::default() };
        let scan = async |past, ledger: Ledger| {
            let cancel = CancellationToken::new();
            let ctx = reads(&file.source, &options, &ledger, &cancel, size);
            let (start, entry, run) = opened_run(&file.plain, size, Infinities::new());
            let piece = pgdt_dump::internal::ChunkedRunPiece::cut(
                &entry,
                (Position::in_file(start.offset), start.line),
                file.own_end + 1,
                ctx.extent,
                options.read,
            )
            .own_reads_to(file.own_end);
            let recorder = run.piece(start.line).expect("an opened run");
            let thread = ReaderThread::new(ctx.source, "a test's run piece");
            let drawn = (ctx.ledger.holder(), Some(past));
            let (_, end) = run::read_piece(&thread, piece, recorder, drawn, OwnRead(None)).await;
            end.unwrap().exit.expect("it ends at the statement past the long one").at()
        };
        let past = file.line + row(&"y".repeat(long)).len() as u64;
        let arm = format!("a statement of {long}");
        assert_eq!(file.draws(scan, file.line, &arm).await, [past; 2], "{arm}");
    }
}

/// **A leader seats two readers where the allowance holds their line beside them**,
/// and not a byte short of it (`docs/design/decisions.md`, "D340").
#[tokio::test]
async fn two_readers_are_seated_where_their_line_is_afforded_too() {
    // Longer than a reader's charge, which a region is cut from, and of many pallets.
    let text = "1234567\n".repeat(4 << 20);
    let file = pgdt_fixtures::compressed_as(text.as_bytes(), ".zst");
    let (dir, size) = (tempfile::tempdir().unwrap(), text.len() as u64);
    let path = dir.path().join("dump.sql.zst");
    std::fs::write(&path, &file).unwrap();
    let index = CompressionIndex::Zstd(zstd_indexed_in_memory(&file, 1, 2 << 20));
    let source = CompressedFileSource::with_index(&path, index).unwrap();
    let source = OwnedSource::built(Arc::new(source));
    let two = source.partitions(0..size, CHUNK, u64::MAX).worker_memory().at(2) + CHUNK as u64;
    let seated = |budget| {
        let options = ScanOptions {
            read: ReadOptions::default().with_chunk_size(CHUNK),
            parallelism: Parallelism::workers(2, budget),
        };
        let (ledger, cancel) = (Ledger::unlimited(), CancellationToken::new());
        let ctx = reads(&source, &options, &ledger, &cancel, size);
        let (arrangement, delivery) = arranged(&ctx, 0);
        (arrangement.map(|arrangement| arrangement.workers), delivery)
    };
    assert_eq!(seated(two), (Some(2), Delivery::Full));
    let bound_by = BoundBy::Budget;
    let short = Shortfall { asked: 2, delivered: 1, bound_by, would_hold_bytes: Some(two) };
    assert_eq!(seated(two - 1), (None, Delivery::Short(short)));
}

/// **A line given up past a piece's own rows is read again by a decode drawn for**,
/// though every parcel of it was in memory as it was read first: with room for the
/// line again and for no decode, it waits (`docs/design/decisions.md`, "D348").
#[tokio::test]
async fn a_line_given_up_past_its_own_rows_draws_for_its_read_again() {
    let opens = "COPY public.t (a) FROM stdin;\n";
    let file = straddled(opens, |value| format!("{value}\n"), 5 * CHUNK, "\\.\n\n");
    let (from, size) = (opens.len() as u64, file.text.len() as u64);
    let options = ScanOptions {
        read: ReadOptions::default().with_chunk_size(CHUNK),
        parallelism: Parallelism::default(),
    };
    let (how, past) = file.how();
    // The parcel its last line ends in, held as its neighbour holds it.
    let _held = file.source.read_range(file.own_end, 1).await.unwrap();
    let (ledger, mut earlier) = waiting_ledger(ROOM);
    let capacity = ledger.capacity().unwrap();
    let polled = |draw: &mut Draw| settled_poll(std::pin::pin!(draw));
    let mut draws = |at: u64, bytes: u64| {
        earlier.begin(Position::in_file(at), std::num::NonZeroU64::new(bytes).unwrap())
    };

    let mut most = draws(0, capacity - 2 * CHUNK as u64);
    assert_eq!(polled(&mut most), std::task::Poll::Ready(Admission::Held));
    let cancel = CancellationToken::new();
    let ctx = reads(&file.source, &options, &ledger, &cancel, size);
    let recorder = Recorder::new(Position::in_file(from), FileLine::FIRST);
    let count: Arc<dyn FieldCount> =
        Arc::new(ScannedOn { tested: vec![(0, Kept::Whole)], threads: Default::default() });
    let recorder = recorder.with_census(1, count);
    let header = Position::in_file(0);
    let mut scan = Box::pin(scan_partition(
        &ctx,
        (how, Some(past)),
        PieceEntry::RowStart,
        (&header, from..file.own_end),
        Extent::Exact(size),
        recorder.piece(),
        OwnRead(None),
    ));
    assert!(settled_poll(scan.as_mut()).is_pending(), "two chunks of its line and no more");
    assert_eq!(ledger.waiting(), [Position::in_file(file.line)]);

    // Asked for all of it, it gives up what it holds, and then the earlier goes on.
    let mut all = draws(0, capacity);
    assert!(polled(&mut all).is_pending());
    assert!(settled_poll(scan.as_mut()).is_pending());
    assert_eq!(polled(&mut all), std::task::Poll::Ready(Admission::Held), "it gave up its line");
    let mut next = draws(1, 1);
    assert_eq!(polled(&mut next), std::task::Poll::Ready(Admission::Held));
    assert!(settled_poll(scan.as_mut()).is_pending(), "its line fits, and a decode does not");
    assert_eq!(ledger.waiting(), [Position::in_file(file.line)]);

    drop((most, all, next, earlier));
    let (scans, read) = scan.await;
    read.unwrap();
    let rows = file.text[opens.len()..file.own_end as usize].lines().count() as u64;
    assert_eq!(scans.iter().map(|scan| scan.rows).sum::<u64>(), rows);
}

/// **A job reading on past its piece's own rows ends where the next read is a decode
/// to draw for**, its neighbour's first parcel in memory and the one after in none:
/// the line it streams runs through the first, and waits at the second.
#[tokio::test]
async fn a_job_reading_on_ends_at_a_decode_to_draw_for() {
    let opens = "COPY public.t (a) FROM stdin;\n";
    let parcel = 128 << 10;
    let file = straddled(opens, |value| format!("{value}\n"), parcel + 5 * CHUNK, "\\.\n\n");
    let (from, size) = (opens.len() as u64, file.text.len() as u64);
    let options = ScanOptions {
        read: ReadOptions::default().with_chunk_size(CHUNK),
        parallelism: Parallelism::default(),
    };
    let (how, past) = file.how();
    let _held = file.source.read_range(file.own_end, 1).await.unwrap();
    let (ledger, earlier) = waiting_ledger(ROOM);
    let cancel = CancellationToken::new();
    let ctx = reads(&file.source, &options, &ledger, &cancel, size);
    let count: Arc<dyn FieldCount> =
        Arc::new(ScannedOn { tested: vec![(0, Kept::Head(8))], threads: Default::default() });
    let recorder = Recorder::new(Position::in_file(from), FileLine::FIRST).with_census(1, count);
    let header = Position::in_file(0);
    let mut scan = Box::pin(scan_partition(
        &ctx,
        (how, Some(past)),
        PieceEntry::RowStart,
        (&header, from..file.own_end),
        Extent::Exact(size),
        recorder.piece(),
        OwnRead(None),
    ));
    assert!(settled_poll(scan.as_mut()).is_pending());
    assert_eq!(ledger.waiting(), [Position::in_file(file.own_end + parcel as u64)]);
    drop(earlier);
    scan.await.1.unwrap();
}

/// What each frame of [`Wide`]'s first rows holds, a pallet of one parcel.
const FRAME: usize = 4 << 10;

/// The room beside the earlier line, which the lines of every piece out fit and no
/// decode does.
const WIDE_ROOM: u64 = 1 << 20;

/// A file cut every [`FRAME`] of its first rows, the rest in one, a row of them
/// running on through a dozen.
struct Wide {
    /// Where its rows begin.
    from: u64,
    text: String,
    source: OwnedSource,
    dir: tempfile::TempDir,
}

/// `opens`, rows as `row` writes them, one through a dozen frames, and `ends`, behind
/// a frame whose window makes a decode dear.
fn wide(opens: &str, row: impl Fn(&str) -> String, ends: &str) -> Wide {
    let mut text = "-- a comment\n".repeat(300_000);
    text.push_str(opens);
    let from = text.len();
    let crosses = from + 3 * FRAME - 200;
    while text.len() < crosses {
        text.push_str(&row(&format!("{:08}", text.len())));
    }
    text.push_str(&row(&"y".repeat(12 * FRAME)));
    // Rows enough after it that a region of them is cut at all.
    let filler = row(&"z".repeat(1000));
    text.push_str(&filler.repeat((24 << 20) / filler.len()));
    text.push_str(ends);
    let (head, rows) = text.as_bytes().split_at(from);
    let (cut, rest) = rows.split_at(40 * FRAME);
    let mut file = pgdt_fixtures::compressed_as(head, ".zst");
    for frame in cut.chunks(FRAME).chain([rest]) {
        file.extend(pgdt_fixtures::compressed_as(frame, ".zst"));
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dump.sql.zst");
    std::fs::write(&path, &file).unwrap();
    let index = CompressionIndex::Zstd(zstd_indexed_in_memory(&file, 1, 1));
    let source = CompressedFileSource::with_index(&path, index).unwrap();
    let source = OwnedSource::built(Arc::new(source));
    Wide { from: from as u64, text, source, dir }
}

impl Wide {
    /// **`scan`, a leader's over it, waits for a decode**: two pieces read rows of
    /// their own and one more is out, so the first's last line runs through frames no
    /// piece reads until it is folded.
    async fn waits<T>(&self, scan: impl Future<Output = T>, ledger: &Ledger, earlier: Holder) -> T {
        let mut scan = std::pin::pin!(scan);
        assert!(settled_poll(scan.as_mut()).is_pending(), "it waits for a decode of its own");
        assert!(!ledger.waiting().is_empty());
        drop(earlier);
        let read = tokio::time::timeout(Duration::from_secs(60), scan).await;
        read.expect("no piece waits on one folded after it")
    }

    /// Two readers of it, a kibibyte a read.
    fn options(&self) -> ScanOptions {
        let advice = self.source.partitions(self.from..self.text.len() as u64, CHUNK, u64::MAX);
        assert!(advice.decoded().expect("an indexed stream says").bytes() > WIDE_ROOM);
        ScanOptions {
            read: ReadOptions::default().with_chunk_size(CHUNK),
            parallelism: Parallelism::workers(2, 1 << 30),
        }
    }
}

/// **A leader's pieces draw for a decode of their own**, a block's here: its line is
/// streamed and draws nothing, so what waits is the decode.
#[tokio::test]
async fn a_split_block_s_piece_draws_for_a_decode_of_its_own() {
    let opens = "COPY public.t (a) FROM stdin;\n";
    let file = wide(opens, |value| format!("{value}\n"), "\\.\n\n");
    let (options, size) = (file.options(), file.text.len() as u64);
    let (ledger, earlier) = waiting_ledger(WIDE_ROOM);
    let cancel = CancellationToken::new();
    let ctx = reads(&file.source, &options, &ledger, &cancel, size);
    let count: Arc<dyn FieldCount> =
        Arc::new(ScannedOn { tested: vec![(0, Kept::Head(8))], threads: Default::default() });
    let mut recorder =
        Recorder::new(Position::in_file(file.from), FileLine::FIRST).with_census(1, count);
    let region = Region {
        table: "public.t",
        header: Position::in_file(file.from - opens.len() as u64),
        data_offset: file.from,
        end: None,
        recorder: &mut recorder,
        scanning: None,
    };
    let scan = file.waits(scan_region(&ctx, region, || false), &ledger, earlier).await.unwrap();
    let RegionScan::Closed { .. } = scan.scan else { panic!("{:?}", scan.scan) };
}

/// **And a run's**, the statements every piece out holds fitting the room.
#[tokio::test]
async fn a_split_run_s_piece_draws_for_a_decode_of_its_own() {
    let row = |value: &str| format!("INSERT INTO public.u (a) VALUES ('{value}');\n");
    let opens = "SET standard_conforming_strings = on;\n\n";
    let file = wide(opens, row, "\n\n--\n-- end\n--\n\n");
    let (options, size) = (file.options(), file.text.len() as u64);
    let (ledger, earlier) = waiting_ledger(WIDE_ROOM);
    let cancel = CancellationToken::new();
    let ctx = reads(&file.source, &options, &ledger, &cancel, size);
    let plain = file.dir.path().join("plain.sql");
    std::fs::write(&plain, &file.text).unwrap();
    let (start, entry, _) = opened_run(&plain, size, Infinities::new());
    assert_eq!(start.offset, file.from);
    let opening: crate::open::Opening =
        Arc::new(|header: &BlockHeader, (offset, line)| crate::open::OpenBlock {
            recorder: Recorder::new(offset, line)
                .with_census(header.columns.len(), Infinities::new()),
            streams: true,
            offers_interior: true,
        });
    let run = crate::open::OpenRun::new(&start, &Position::in_file(0));
    let thread = ReaderThread::new(ctx.source, "a test's leader");
    let arrangement = arrange(&ctx, start.offset).await.unwrap().0.expect("a run to cut");
    let region = run::RunRegion {
        start: &start,
        end: None,
        entry,
        run,
        opening,
        thread: &thread,
        scanning: None,
    };
    let scan = file.waits(run::scan_run(&ctx, &arrangement, region), &ledger, earlier).await;
    let run::RunScan::Closed(end, _) = scan.unwrap() else { panic!("not cancelled") };
    assert_eq!(end.row_count, file.text.matches("INSERT").count() as u64);
}
