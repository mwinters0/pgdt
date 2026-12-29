use super::*;
use crate::insert::DeclaredColumn;
use crate::scan::{Row, StreamedRow};
use pgdt_core::internal::{BareNumber, BitString};
use pgdt_core::{LINE_BOUND, LineOf};
use pgdt_io::{ByteRangeSource, OwnedSource, Ownerless, ParcelHold, SCAN_CHUNK_DEFAULT_SIZE_BYTES};
use std::sync::Arc;

/// What [`drive`] saw: the events rendered as text, the high-water mark of
/// the carry, and the bytes handed to the scanner over every pass.
struct Driven {
    events: Vec<String>,
    high_water: usize,
    scanned: usize,
}

/// Feed `file` to a [`ChunkedScanner`] over `scanner` in `read`'s chunks,
/// as its read (`ChunkedScanner::read_on`) reads them, each held to the line bound first,
/// handing every event to `on_event`.
fn feed_all(
    scanner: Scanner,
    file: &[u8],
    read: ReadOptions,
    mut on_event: impl FnMut(&ChunkEvents<'_>, Event<'_>),
) -> Result<()> {
    let mut chunked = ChunkedScanner::new(scanner, file.len() as u64, read);
    let mut read_pos = 0usize;
    loop {
        let want = read.chunk().min(file.len() - read_pos);
        let bytes = Bytes::copy_from_slice(&file[read_pos..read_pos + want]);
        chunked.hold_to_bound(&bytes)?;
        let mut chunk = chunked.feed(bytes, None);
        read_pos += want;
        while let Some(event) = chunk.next_event()? {
            on_event(&chunk, event);
        }
        if chunked.at_end() {
            return Ok(());
        }
    }
}

fn options(chunk_size: usize) -> ReadOptions {
    ReadOptions::default().with_chunk_size(chunk_size)
}

/// Drive [`ChunkedScanner`] over `file` in `chunk_size` pieces.
fn drive(file: &[u8], chunk_size: usize) -> Driven {
    let mut driven = Driven { events: Vec::new(), high_water: 0, scanned: 0 };
    let mut chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, options(chunk_size));
    let mut read_pos = 0usize;
    loop {
        let want = chunk_size.min(file.len() - read_pos);
        let mut chunk =
            chunked.feed(Bytes::copy_from_slice(&file[read_pos..read_pos + want]), None);
        read_pos += want;
        while let Some(event) = chunk.next_event().unwrap() {
            driven.events.push(format!("{event:?}"));
        }
        driven.scanned += chunk.scanned();
        driven.high_water = driven.high_water.max(chunked.carried());
        if chunked.at_end() {
            return driven;
        }
    }
}

/// A carry holding `line`, reached the way a read loop reaches one: a chunk
/// the scanner could not finish, whose tail it kept.
fn carrying(line: &[u8]) -> ChunkCarry {
    carrying_streamed(line, false)
}

/// [`carrying`], the line a row of a block whose rows are streamed where
/// `streams`.
fn carrying_streamed(line: &[u8], streams: bool) -> ChunkCarry {
    let mut carry = ChunkCarry::new(4);
    let mut passes = carry.absorb(line, false, 0, None);
    passes.streams(streams);
    passes.consumed(ChunkPass::Carry, 0);
    passes.consumed(ChunkPass::InPlace, 0);
    assert_eq!(carry.carried(), line.len());
    carry
}

fn control() -> Vec<u8> {
    let mut file = b"--\n-- A comment\n--\nCOPY public.t (a, b) FROM stdin;\n".to_vec();
    for i in 0..64u32 {
        file.extend_from_slice(format!("{i}\tvalue-{i}\n").as_bytes());
    }
    file.extend_from_slice(b"\\.\n\nSELECT 1;\n");
    file
}

/// The claim the whole mechanism rests on: what a chunk leaves unconsumed
/// is one unterminated line, but for an `INSERT`'s tuple held across lines, so the bytes a read loop copies are bounded
/// by the longest line and not by the chunk size.
#[test]
fn the_carry_is_bounded_by_the_longest_line_not_by_the_chunk() {
    let file = control();
    let longest = file.split(|&b| b == b'\n').map(<[u8]>::len).max().unwrap();
    for chunk_size in [1usize, 2, 3, 7, 13, 64, 511, 4096] {
        let high_water = drive(&file, chunk_size).high_water;
        assert!(
            high_water <= longest,
            "chunk_size {chunk_size} carried {high_water} bytes, longest line is {longest}"
        );
    }
}

/// Two buffers within one chunk are as good as one, because
/// `Scanner::base` is an absolute file offset — so every event,
/// offsets included, is the same wherever the boundaries fall.
#[test]
fn the_event_stream_does_not_depend_on_where_the_split_falls() {
    let file = control();
    let reference = drive(&file, 1 << 20).events;
    for chunk_size in [1usize, 2, 3, 7, 13, 64, 511, 4096] {
        let got = drive(&file, chunk_size).events;
        assert_eq!(got, reference, "chunk_size {chunk_size}");
    }
}

/// A file whose lines are many chunks long: a row inside a `COPY` block,
/// and an unterminated last line that only the end of the file finishes.
fn long_lines(len: usize) -> Vec<u8> {
    let value = "x".repeat(len);
    let mut file = b"COPY public.t (a, b) FROM stdin;\n1\tshort\n2\t".to_vec();
    file.extend_from_slice(value.as_bytes());
    file.extend_from_slice(b"\n3\tshort\n\\.\n");
    file.extend_from_slice(value.as_bytes());
    file
}

/// The start of an archive's entry, its own source's first byte.
fn entry_start() -> Position {
    let table = Some("public.t".into());
    let name = pgdt_core::EntryName { place: 3, dump_id: 41, kind: "TABLE DATA".into(), table };
    Position::in_entry(Arc::new(name), 0)
}

/// **Every position a scanner gives is in what it was resumed in**
/// (`docs/design/decisions.md`, "D298"): over an entry's own bytes, a line
/// refused, a marker with no line ending and where a chunk is read from are
/// each in that entry, at an offset counted from its start.
#[test]
fn a_scanner_s_positions_are_in_what_it_was_resumed_in() {
    let start = entry_start();
    let resumed = || Scanner::resume(start.clone(), None, StandardStrings::On, FileLine::FIRST);
    let long = long_lines(46);
    let row_start = long.windows(2).position(|w| w == b"2\t").unwrap() as u64;
    let unended: &[u8] = b"COPY public.t (a) FROM stdin;\n1\n\\.";
    for chunk_size in [1usize, 16, 4096] {
        match feed_all(resumed(), &long, bounded(chunk_size, 48), |_, _| {}) {
            Err(Error::LineTooLong { offset, .. }) => assert_eq!(offset, start.at(row_start)),
            other => panic!("chunk {chunk_size}: {other:?}"),
        }
        match feed_all(resumed(), unended, options(chunk_size), |_, _| {}) {
            Err(Error::UnendedCopyTerminator { offset, .. }) => assert_eq!(offset, start.at(32)),
            other => panic!("chunk {chunk_size}: {other:?}"),
        }
        let chunked = ChunkedScanner::new(resumed(), long.len() as u64, options(chunk_size));
        assert_eq!(chunked.read_pos(), start);
    }
}

/// A line many chunks long is handed to the scanner once, when the chunk
/// holding its newline — or the end of the file — arrives, so the bytes
/// scanned are linear in the file and not in the square of the line.
/// Counted, not timed: re-searching the carry at every chunk costs about
/// `len² / (2 × chunk)` bytes here, past the bound at every size and by
/// orders at the smaller.
#[test]
fn a_line_many_chunks_long_is_scanned_once() {
    let file = long_lines(1 << 16);
    let reference = drive(&file, 1 << 20).events;
    for chunk_size in [1usize, 7, 64, 4096] {
        let driven = drive(&file, chunk_size);
        assert_eq!(driven.events, reference, "chunk_size {chunk_size}");
        assert!(
            driven.scanned <= 2 * file.len(),
            "chunk_size {chunk_size} scanned {} bytes of a {}-byte file",
            driven.scanned,
            file.len()
        );
    }
}

/// `chunk_size`'s reads, each line held to `bound`.
fn bounded(chunk_size: usize, bound: usize) -> ReadOptions {
    with_line_bound(options(chunk_size), bound)
}

/// **A line is refused exactly where it is longer than the bound, its
/// terminator included** (`docs/design/decisions.md`, "D164"): a row of
/// exactly the bound is read and one a byte longer refused at its start,
/// naming its table, whatever the chunk — one past the bound reading in
/// chunks of it — and a line outside a block alike, naming none; a line the
/// file's end ends is measured to it.
#[test]
fn a_line_is_refused_exactly_past_the_bound() {
    let row_start = long_lines(1).windows(2).position(|w| w == b"2\t").unwrap() as u64;
    // `2\t`, the value and its LF: the bound's length at `len = bound - 3`.
    let bound = 48;
    for chunk_size in [1usize, 5, 16, 47, 48, 49, 64, 4096] {
        let read = bounded(chunk_size, bound);
        // The value after the block is a line too, three bytes shorter than
        // the row, ending the file unterminated.
        feed_all(Scanner::new(), &long_lines(bound - 3), read, |_, _| {})
            .unwrap_or_else(|e| panic!("chunk {chunk_size}: {e}"));
        match feed_all(Scanner::new(), &long_lines(bound - 2), read, |_, _| {}) {
            Err(Error::LineTooLong { offset, table, bound: 48 }) => {
                assert_eq!(offset, Position::in_file(row_start), "chunk {chunk_size}");
                assert_eq!(table, Some(LineOf::Copy("public.t".into())), "chunk {chunk_size}");
            }
            other => panic!("chunk {chunk_size}: {other:?}"),
        }

        // A comment of dashes after `SELECT 1;`, its LF included or the
        // file's end ending it.
        for (dashes, ending) in [(bound - 1, "\n"), (bound, "")] {
            let comment = |dashes: usize| format!("SELECT 1;\n{}{ending}", "-".repeat(dashes));
            feed_all(Scanner::new(), comment(dashes).as_bytes(), read, |_, _| {})
                .unwrap_or_else(|e| panic!("chunk {chunk_size}, {ending:?}: {e}"));
            match feed_all(Scanner::new(), comment(dashes + 1).as_bytes(), read, |_, _| {}) {
                Err(Error::LineTooLong { offset, table: None, bound: 48 })
                    if offset.offset() == 10 => {}
                other => panic!("chunk {chunk_size}, {ending:?}: {other:?}"),
            }
        }
    }
}

/// **A read is never longer than the bound**, so a line a read holds whole
/// is within it ([`ReadOptions::chunk`]).
#[test]
fn a_chunk_is_never_longer_than_the_bound() {
    assert_eq!(bounded(4096, 48).chunk(), 48);
    assert_eq!(bounded(16, 48).chunk(), 16);
    assert_eq!(ReadOptions::default().line_bound(), LINE_BOUND);
    assert_eq!(ReadOptions::default().chunk(), SCAN_CHUNK_DEFAULT_SIZE_BYTES);
}

/// **A row's offset less its span's start indexes the row in the span**, in
/// either pass: what a replay validating a span once and slicing each row
/// out of it relies on.
#[test]
fn a_row_sits_in_its_span_at_its_offset() {
    let file = control();
    for chunk_size in [1usize, 2, 7, 64, 4096] {
        let mut rows = 0;
        feed_all(Scanner::new(), &file, options(chunk_size), |chunk, event| {
            if let Event::Row(Row { offset, raw, .. }) = event {
                let (base, span) = chunk.span();
                let at = (offset - base) as usize;
                assert_eq!(&span[at..at + raw.len()], raw, "chunk_size {chunk_size}");
                rows += 1;
            }
        })
        .unwrap();
        assert_eq!(rows, 64);
    }
}

/// A scanner put down past bytes read elsewhere reads on from there, its
/// carry dropped: the events after `skip_to` are those of the file from
/// that line on, and its lines are numbered from the line it was put on.
#[test]
fn skip_to_reads_on_from_a_line_past_the_carry() {
    let file = control();
    let at = file.windows(3).position(|w| w == b"\\.\n").unwrap() as u64 + 3;
    let reference = drive(&file, 1 << 20).events;
    // The blank line and `SELECT 1;` after the block's `\.`.
    let reference = &reference[reference.len() - 2..];
    let mut chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, options(5));
    // Leave a line carried, as a chunk ends mid-row.
    let mut chunk = chunked.feed(Bytes::copy_from_slice(&file[..5]), None);
    while chunk.next_event().unwrap().is_some() {}
    assert!(chunked.carried() > 0);
    let line = FileLine::FIRST.past(&file[..at as usize]);
    chunked.skip_to(at, line);
    assert_eq!(chunked.carried(), 0);
    let mut events = Vec::new();
    let mut chunk = chunked.feed(Bytes::copy_from_slice(&file[at as usize..]), None);
    while let Some(event) = chunk.next_event().unwrap() {
        events.push(format!("{event:?}"));
    }
    assert!(chunked.at_end());
    assert_eq!(events, reference);
    // And numbers the lines on from the one it was put down on.
    assert_eq!(chunked.scanner().line(), FileLine::FIRST.past(&file));
}

/// **A chunk let go keeps nothing of the read it was cut from alive**, at a
/// block's header and at a run's first line, where the rest of that read is
/// kept as the next chunk, and `skip_to` reads on from there.
#[test]
fn a_chunk_let_go_is_viewed_by_nothing() {
    let run = b"SET x = 1;\nINSERT INTO public.t VALUES (1, 'a');\n\nSELECT 1;\n".to_vec();
    let past_run = run.windows(2).position(|w| w == b"\n\n").unwrap() + 1;
    let block = control();
    let past_block = block.windows(3).position(|w| w == b"\\.\n").unwrap() + 3;
    for (file, past) in [(block, past_block), (run, past_run)] {
        let live = Arc::new(std::sync::atomic::AtomicIsize::new(1));
        let held = || live.load(std::sync::atomic::Ordering::SeqCst);
        let read = Bytes::from_owner(Live(Bytes::copy_from_slice(&file), Arc::clone(&live)));
        let mut chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, options(4096));
        let mut chunk = chunked.feed(read, None);
        loop {
            match chunk.next_event().unwrap().expect("a block or a run opens") {
                Event::CopyStart(_) | Event::RunStart(_) => break,
                _ => {}
            }
        }
        assert_eq!(held(), 1, "the chunk is in hand");
        chunked.let_go();
        assert_eq!(held(), 0);

        chunked.skip_to(past as u64, FileLine::FIRST.past(&file[..past]));
        let mut chunk = chunked.feed(Bytes::copy_from_slice(&file[past..]), None);
        while chunk.next_event().unwrap().is_some() {}
        assert!(chunked.at_end());
        assert_eq!(chunked.scanner().line(), FileLine::FIRST.past(&file));
    }
}

/// **A block's end is found in the chunk in hand where it is a line of its
/// own there, and only there**: whichever of its two endings `pg_dump` writes,
/// from an empty block's to one behind rows holding a marker inside them, and
/// never one the chunk cuts, whatever the header's own chunk held before it.
#[test]
fn a_block_s_end_is_found_in_the_chunk_in_hand() {
    let header = "COPY public.t (a) FROM stdin;\n";
    for (rows, found) in [
        ("\\.\n", true),
        ("1\n2\n\\.\n\nSELECT 1;\n", true),
        ("1\r\n\\.\r\n", true),
        // A value ending in a backslash and a dot, and one that is them alone.
        ("a\\\\.\n\\\\.\n1\n", false),
        ("a\\\\.\n\\\\.\n\\.\n", true),
        ("1\n\\.", false),
        ("1\n\\.\r", false),
        ("1\n\\", false),
        ("1\n\\.x\n", false),
        ("", false),
    ] {
        // The header whole in the chunk, and carried into it but its last byte.
        for before in [0, header.len() - 1] {
            let file = format!("{header}{rows}");
            let end = file.len() as u64 + 100;
            let mut chunked = ChunkedScanner::new(Scanner::new(), end, options(4096));
            let (carried, bytes) = file.as_bytes().split_at(before);
            if before > 0 {
                let mut chunk = chunked.feed(Bytes::copy_from_slice(carried), None);
                assert!(chunk.next_event().unwrap().is_none());
            }
            let mut chunk = chunked.feed(Bytes::copy_from_slice(bytes), None);
            let opened = chunk.next_event().unwrap().expect("a block opens");
            let Event::CopyStart(start) = opened else { panic!("{opened:?}") };
            let data_offset = start.data_offset;
            assert_eq!(chunked.block_ends_in_hand(data_offset), found, "{rows:?}, {before}");
        }
    }
}

/// **A run's end is found in the chunk in hand where the run ends there, and
/// only there** (`docs/design/decisions.md`, "D341"): by what follows its last
/// statement, never by a line of a value that reads as that, never where the
/// chunk ends inside the run or right behind it, but in the source's last
/// chunk, and with its run then read on as though it had not been looked for.
#[test]
fn a_run_s_end_is_found_in_the_chunk_in_hand() {
    let one = "INSERT INTO public.t VALUES (1, 'a');\n";
    for (rest, found) in [
        ("\n\n--\n-- end\n--\n\n", true),
        ("INSERT INTO public.t VALUES\n\t(2, 'b'),\n\t(3, 'c');\n\n\n--\n", true),
        ("\n\nINSERT INTO public.u VALUES (1, 'a');\n", true),
        ("COPY public.t (a) FROM stdin;\n", true),
        // Lines that end a run, inside a value.
        ("INSERT INTO public.t VALUES (2, 'b\n--\nCOPY public.t (a) FROM stdin;\n", false),
        ("INSERT INTO public.t VALUES (2, 'b\n--\n');\n--\n", true),
        ("INSERT INTO public.t VALUES\n\t(2, 'b'),\n", false),
        ("\n\n", false),
        ("", false),
    ] {
        // The run's first line whole in the chunk, and carried into it, where
        // its end is not looked for.
        for before in [0, one.len() - 1] {
            let file = format!("{one}{rest}");
            let opened = |looks: bool, past: u64| {
                let end = file.len() as u64 + past;
                let mut chunked = ChunkedScanner::new(Scanner::new(), end, options(4096));
                let (carried, bytes) = file.as_bytes().split_at(before);
                if before > 0 {
                    let mut chunk = chunked.feed(Bytes::copy_from_slice(carried), None);
                    assert!(chunk.next_event().unwrap().is_none());
                }
                let mut chunk = chunked.feed(Bytes::copy_from_slice(bytes), None);
                let first = chunk.next_event().unwrap().expect("a run opens");
                let Event::RunStart(_) = first else { panic!("{first:?}") };
                chunk.declare_run(None);
                let ends = looks && chunked.run_ends_in_hand();
                let mut read = Vec::new();
                if past == 0 {
                    return (ends, read);
                }
                let mut chunk = chunked.events();
                while let Some(event) = chunk.next_event().unwrap() {
                    read.push(format!("{event:?}"));
                }
                (ends, read)
            };
            assert!(opened(true, 0).0, "{rest:?}, {before}: the source ends");
            let (looked, unlooked) = (opened(true, 100), opened(false, 100));
            assert_eq!(looked.0, found && before == 0, "{rest:?}, {before}");
            assert_eq!(looked.1, unlooked.1, "{rest:?}, {before}");
        }
    }
}

/// With nothing carried the chunk is scanned whole, where it lies: no
/// prefix is taken and the in-place span is the chunk itself.
#[test]
fn an_empty_carry_copies_nothing() {
    let mut carry = ChunkCarry::new(4);
    let passes = carry.absorb(b"one\ntwo\n", false, 0, None);
    assert_eq!(passes.span(ChunkPass::Carry).0, b"");
    assert_eq!(passes.span(ChunkPass::InPlace).0, b"one\ntwo\n");
}

/// A carried line's carry takes the chunk's first line-terminated prefix and no more —
/// one line's worth of copying, whatever the chunk's length.
#[test]
fn a_carry_takes_only_the_prefix_that_completes_its_line() {
    let mut carry = carrying(b"abc");

    let mut passes = carry.absorb(b"def\nghi\njkl", false, 0, None);
    let (span, _) = passes.span(ChunkPass::Carry);
    assert_eq!(span, b"abcdef\n");
    // The scanner would consume that whole line, which is the protocol's
    // precondition for the in-place span below.
    passes.consumed(ChunkPass::Carry, span.len());
    assert_eq!(passes.span(ChunkPass::InPlace).0, b"ghi\njkl");
}

/// The degenerate case: a chunk with no newline in it joins the carry
/// whole, which is the growth `ReadOptions::line_bound` bounds, and
/// neither pass has anything to scan until the file ends.
#[test]
fn a_chunk_with_no_newline_joins_the_carry_whole() {
    let mut carry = carrying(b"abc");

    let mut passes = carry.absorb(b"defghi", false, 0, None);
    assert_eq!(passes.carried(), 9);
    assert_eq!(passes.span(ChunkPass::Carry).0, b"");
    assert_eq!(passes.span(ChunkPass::InPlace).0, b"");

    // The chunk that finishes the line hands the whole of it over once.
    passes.consumed(ChunkPass::Carry, 0);
    passes.consumed(ChunkPass::InPlace, 0);
    let passes = carry.absorb(b"jk\nl", false, 0, None);
    assert_eq!(passes.span(ChunkPass::Carry).0, b"abcdefghijk\n");

    // At the end of the file the unfinished line is handed over after all.
    let mut carry = carrying(b"abc");
    let passes = carry.absorb(b"defghi", true, 0, None);
    assert_eq!(passes.span(ChunkPass::Carry).0, b"abcdefghi");
}

/// The carry pass runs to the end of the file only when the chunk has
/// nothing left for the in-place pass — otherwise it would treat a line
/// still being carried as the file's last.
#[test]
fn the_carry_pass_is_eof_only_when_the_chunk_is_exhausted() {
    let mut carry = carrying(b"abc");
    let mut passes = carry.absorb(b"def\nghi", true, 0, None);
    assert!(!passes.span(ChunkPass::Carry).1);
    passes.consumed(ChunkPass::Carry, passes.line.len());
    assert!(passes.span(ChunkPass::InPlace).1);

    let mut carry = carrying(b"abc");
    let passes = carry.absorb(b"defghi", true, 0, None);
    assert!(passes.span(ChunkPass::Carry).1);
}

/// An unterminated `COPY` block is still an error when the file ends
/// inside it, wherever the last chunk boundary fell — the carry pass takes
/// `eof` for exactly the case where nothing follows it.
#[test]
fn a_file_ending_inside_a_copy_block_is_still_rejected() {
    let file = b"COPY public.t (a) FROM stdin;\n1\n2\n3".to_vec();
    for chunk_size in [1usize, 2, 3, 7, 4096] {
        let err = feed_all(Scanner::new(), &file, options(chunk_size), |_, _| {});
        assert!(
            matches!(&err, Err(Error::UnterminatedCopyBlock { header_offset }) if header_offset.offset() == 0),
            "chunk_size {chunk_size} gave {err:?}"
        );
    }
}

/// A file held in memory, its extent `Exact` or — with `open` — not stated
/// until a read meets the end.
pub(super) struct InMemory {
    file: Bytes,
    open: bool,
    reached: std::sync::atomic::AtomicBool,
    /// The bytes every `read_range` so far answered.
    pub(super) read: std::sync::atomic::AtomicUsize,
}

impl InMemory {
    /// `file`, its extent `Exact`.
    pub(super) fn of(file: &[u8]) -> Self {
        Self {
            file: Bytes::copy_from_slice(file),
            open: false,
            reached: std::sync::atomic::AtomicBool::new(false),
            read: std::sync::atomic::AtomicUsize::new(0),
        }
    }
}

impl Ownerless for InMemory {}

/// Its bytes', none of which moves.
impl pgdt_io::Identity for InMemory {
    fn modified(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Option<std::time::SystemTime>>> + Send + '_>,
    > {
        Box::pin(async { Ok(None) })
    }
    fn stored_size(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<u64>> + Send + '_>> {
        let len = self.file.len() as u64;
        Box::pin(async move { Ok(len) })
    }
}

impl ByteRangeSource for InMemory {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes>> + Send + '_>> {
        let at = offset as usize;
        self.read.fetch_add(len, std::sync::atomic::Ordering::SeqCst);
        Box::pin(async move { Ok(self.file.slice(at..at + len)) })
    }
    fn read_at_most(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes>> + Send + '_>> {
        let at = (offset as usize).min(self.file.len());
        let end = (at + len).min(self.file.len());
        if end == self.file.len() {
            self.reached.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        Box::pin(async move { Ok(self.file.slice(at..end)) })
    }
    fn extent(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Extent>> + Send + '_>> {
        let len = self.file.len() as u64;
        let known = !self.open || self.reached.load(std::sync::atomic::Ordering::SeqCst);
        Box::pin(async move {
            Ok(if known { Extent::Exact(len) } else { Extent::Open { at_least: 0 } })
        })
    }
}

/// **A scan finds an end it was not told** from the read that answers short —
/// or, where the file is a whole number of chunks, from the empty read after
/// the last full one — and hands out the events a scan told the end hands
/// out, answering the same end.
#[tokio::test]
async fn a_scan_finds_an_open_end_where_a_read_answers_short() {
    let file = b"SET x = 1;\nCOPY public.t (a) FROM stdin;\n1\n2\n\\.\nSELECT 1;\n";
    for chunk_size in [1usize, 3, file.len() / 2, file.len(), file.len() + 5] {
        let mut answers = Vec::new();
        for open in [false, true] {
            let source = InMemory {
                file: Bytes::from_static(file),
                open,
                reached: std::sync::atomic::AtomicBool::new(false),
                read: std::sync::atomic::AtomicUsize::new(0),
            };
            let options = ScanOptions { read: options(chunk_size), ..ScanOptions::default() };
            let source = OwnedSource::ownerless(Arc::new(source));
            let (end, events) = scan(&source, &options, Vec::new(), |events, event| {
                events.push(format!("{event:?}"));
                ControlFlow::Continue(())
            })
            .await
            .unwrap();
            answers.push((events, end));
        }
        assert_eq!(answers[0].1.reached, Some(file.len() as u64), "chunk {chunk_size}");
        assert_eq!(answers[0], answers[1], "chunk {chunk_size}");
    }
}

/// **A scan reading ahead of itself scans the last line though the end is met
/// by an empty read**: over a file ending in no newline a whole number of
/// chunks long, its end not told and its synchronous read given, as a local
/// compressed file's first pass gives one, the job a full chunk's events run
/// out in reads the empty chunk after it, and the scan ends only once that is
/// fed ([`ChunkedScanner::at_end`]) — the events a scan told the end hands
/// out, the unterminated statement among them.
#[tokio::test]
async fn a_scan_reading_ahead_meets_an_open_end_after_its_last_line() {
    let file = b"SET x = 1;\nSELECT 1;";
    let chunks = (1..=file.len()).filter(|chunk| file.len().is_multiple_of(*chunk));
    for chunk_size in chunks {
        let mut answers = Vec::new();
        for open in [false, true] {
            let source = InMemory { open, ..InMemory::of(file) };
            let read = Arc::new(MemRead(Bytes::from_static(file)));
            let source = OwnedSource::ownerless(Arc::new(source))
                .wrap(|inner| Arc::new(ReadsHere { inner, read }));
            let options = ScanOptions { read: options(chunk_size), ..ScanOptions::default() };
            let (end, events) = scan(&source, &options, Vec::new(), |events, event| {
                events.push(format!("{event:?}"));
                ControlFlow::Continue(())
            })
            .await
            .unwrap();
            answers.push((events, end));
        }
        assert_eq!(answers[0].1.reached, Some(file.len() as u64), "chunk {chunk_size}");
        assert_eq!(answers[0], answers[1], "chunk {chunk_size}");
    }
}

/// `inner`, `read` its synchronous read.
struct ReadsHere {
    inner: Arc<dyn ByteRangeSource>,
    read: Arc<dyn BlockingRead>,
}

impl ByteRangeSource for ReadsHere {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes>> + Send + '_>> {
        self.inner.read_range(offset, len)
    }
    fn read_at_most(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes>> + Send + '_>> {
        self.inner.read_at_most(offset, len)
    }
    fn extent(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Extent>> + Send + '_>> {
        self.inner.extent()
    }
    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        Some(Arc::clone(&self.read))
    }
}

/// A local file, its synchronous read recording the thread each read ran on
/// — or declined, as a fetched source declines it.
struct Recording {
    inner: Arc<dyn ByteRangeSource>,
    threads: Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>>,
    blocking: bool,
}

/// A [`Recording`]'s synchronous read: its file's, recorded.
struct RecordedRead {
    inner: Arc<dyn pgdt_io::BlockingRead>,
    threads: Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>>,
}

impl pgdt_io::BlockingRead for RecordedRead {
    fn read_range(&self, offset: u64, len: usize) -> Result<Bytes> {
        self.threads.lock().unwrap().push(std::thread::current().id());
        self.inner.read_range(offset, len)
    }
    fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes> {
        self.threads.lock().unwrap().push(std::thread::current().id());
        self.inner.read_at_most(offset, len)
    }
    fn holding(self: Arc<Self>, hold: &Arc<ParcelHold>) -> Arc<dyn pgdt_io::BlockingRead> {
        let inner = Arc::clone(&self.inner).holding(hold);
        Arc::new(Self { inner, threads: Arc::clone(&self.threads) })
    }
}

impl ByteRangeSource for Recording {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes>> + Send + '_>> {
        self.inner.read_range(offset, len)
    }
    fn extent(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Extent>> + Send + '_>> {
        self.inner.extent()
    }
    fn blocking_read(&self) -> Option<Arc<dyn pgdt_io::BlockingRead>> {
        let inner = self.inner.blocking_read().filter(|_| self.blocking)?;
        Some(Arc::new(RecordedRead { inner, threads: Arc::clone(&self.threads) }))
    }
}

/// **The preamble scan reads and scans every chunk on one thread, kept for
/// its life**, however many of the runtime's blocking threads idle, as every
/// reader does (`docs/design/decisions.md`, "D281"): every synchronous read
/// of a preamble read in many chunks, and every event its caller is handed,
/// on one thread that is not the runtime's, a chunk one job, its scan
/// reading the next. A source declining the
/// synchronous read is read on the runtime, and scanned on one thread all
/// the same.
#[tokio::test(flavor = "current_thread")]
async fn the_preamble_scan_reads_and_scans_every_chunk_on_one_thread() {
    // Leave blocking threads idle, each having run a job, so a job the pool
    // is handed goes to whichever its condvar wakes.
    let barrier = Arc::new(std::sync::Barrier::new(8));
    let idle: Vec<_> = (0..8)
        .map(|_| {
            let barrier = Arc::clone(&barrier);
            tokio::task::spawn_blocking(move || {
                barrier.wait();
            })
        })
        .collect();
    for job in idle {
        job.await.unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("preamble.sql");
    let mut text = String::new();
    (0..60).for_each(|i| text.push_str(&format!("SET x{i} = {i};\n")));
    text.push_str("COPY public.t (a) FROM stdin;\n1\n\\.\n");
    std::fs::write(&path, &text).unwrap();
    let runtime = std::thread::current().id();
    for blocking in [true, false] {
        let threads = Arc::default();
        let file = OwnedSource::from(pgdt_io::LocalFileSource::open(&path).unwrap());
        let recorded = Arc::clone(&threads);
        let source = file.wrap(|inner| Arc::new(Recording { inner, threads: recorded, blocking }));
        let options = ScanOptions { read: options(8), ..ScanOptions::default() };
        let scanning = scan(&source, &options, Vec::new(), |on, event| {
            on.push(std::thread::current().id());
            match event {
                Event::CopyStart(_) => ControlFlow::Break(()),
                _ => ControlFlow::Continue(()),
            }
        });
        let (scanned, jobs) = pgdt_io::internal::counting_jobs(scanning).await;
        let (scanned, on) = scanned.unwrap();
        let arm = if blocking { "kept" } else { "declined" };
        // One job a chunk, its scan reading the next, and the first read's.
        if blocking {
            let reads = threads.lock().unwrap().len();
            assert_eq!(jobs, reads + 1, "kept: {jobs} jobs over {reads} reads");
        }
        assert_eq!(scanned.reached, None, "{arm}: the scan stops at the block");
        assert!(on.len() > 4, "{arm}: {} events, too few to rotate", on.len());
        let scanned_on: std::collections::HashSet<_> = on.into_iter().collect();
        let read_on: std::collections::HashSet<_> = threads.lock().unwrap().drain(..).collect();
        assert_eq!(scanned_on.len(), 1, "{arm}: scanned on {scanned_on:?}");
        assert!(!scanned_on.contains(&runtime), "{arm}: scanned on the runtime's thread");
        match blocking {
            true => assert_eq!(read_on, scanned_on, "kept: read on {read_on:?}"),
            false => assert!(read_on.is_empty(), "declined: no synchronous read"),
        }
    }
}

/// **The line a carry pass scans is handed out at its start**, as the bytes
/// the pass scans, so a replay can keep it as a block its views point into;
/// a chunk with nothing carried, whose carried line waits, or that a held tuple
/// is carried into, hands out none.
#[test]
fn a_held_line_is_handed_out_at_its_start() {
    let file = long_lines(100);
    let row_start = file.windows(2).position(|w| w == b"2\t").unwrap();
    let row_end = row_start + file[row_start..].iter().position(|&b| b == b'\n').unwrap() + 1;
    let mut held = Vec::new();
    feed_all(Scanner::new(), &file, options(16), |chunk, event| {
        if let Event::Row(Row { offset, raw, .. }) = event
            && offset == row_start as u64
        {
            let (start, line) = chunk.held().expect("the row arrives on the carry");
            assert_eq!(start, offset);
            assert_eq!(&line[..raw.len()], raw);
            held.push(line.len());
        }
    })
    .unwrap();
    assert_eq!(held, [row_end - row_start]);

    let mut carry = ChunkCarry::new(4);
    assert!(carry.absorb(b"one\ntwo\n", false, 0, None).held().is_empty());
    let mut carry = carrying(b"abc");
    assert!(carry.absorb(b"defghi", false, 0, None).held().is_empty());
}

/// **A carry keeps no line past its row**: after a line many chunks long,
/// what it holds allocated is bounded by the chunk, not by the line, and
/// while it carries one, by the line.
#[test]
fn the_carry_keeps_no_line_past_its_row() {
    // Past two of a mapping's steps, where its whole steps fall short of a
    // doubling's capacity.
    let step = LineMapping::step();
    let len = 2 * step + step / 4;
    // The block alone, without the long line after it.
    let mut file = long_lines(len);
    file.truncate(file.windows(3).position(|w| w == b"\\.\n").unwrap() + 3);
    let chunk_size = 64;
    let mut chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, options(chunk_size));
    let mut read_pos = 0usize;
    let mut longest = 0;
    let mut after_row = None;
    while !chunked.at_end() {
        let want = chunk_size.min(file.len() - read_pos);
        let mut chunk =
            chunked.feed(Bytes::copy_from_slice(&file[read_pos..read_pos + want]), None);
        read_pos += want;
        let mut long_row = false;
        while let Some(event) = chunk.next_event().unwrap() {
            long_row |= matches!(event, Event::Row(Row { raw, .. }) if raw.len() > len);
        }
        let allocated = chunked.carry.allocated();
        longest = longest.max(allocated);
        if long_row {
            after_row = Some(read_pos);
        } else if after_row.is_some_and(|at| read_pos > at) {
            assert!(allocated <= 4 * chunk_size, "{allocated} bytes kept after the row");
        }
    }
    assert!(after_row.is_some());
    assert!(longest > len, "the line was carried whole while it grew");
    // Past its chunk it grew in a mapping of its own, holding the steps it
    // wrote rather than a doubling's capacity (`line.rs`).
    let held = len.next_multiple_of(step) + 4 * chunk_size;
    assert!(longest <= held, "{longest} bytes held for a {len}-byte line");
}

/// What a read loop streaming every block's rows — or, with `stream` off,
/// holding them — answers of `file` in `read`'s chunks: every event, a row
/// rendered as its index, its offset, where the scanner stands past it and
/// its fields — a streamed row's as its fold was handed them — so a held row
/// and a streamed one read alike; how many rows were streamed; and the most
/// the carry kept allocated between two chunks.
struct Streamed {
    events: Result<Vec<String>>,
    streamed: usize,
    allocated: usize,
    /// How many times the carry gave up what it held, where it was made to.
    given_up: usize,
}

/// A fold recording each streamed row's start and fields as it was handed
/// them, holding the field `holds` names whole.
#[derive(Default)]
struct Recorder {
    holds: Option<usize>,
    starts: std::collections::VecDeque<u64>,
    rows: std::collections::VecDeque<Vec<Vec<u8>>>,
    row: Vec<Vec<u8>>,
}

impl FieldFold for Recorder {
    fn holds(&self, field: usize) -> bool {
        self.holds == Some(field)
    }

    fn begin_row(&mut self, offset: u64) {
        assert!(self.row.is_empty(), "a row begins after the last ended");
        self.starts.push_back(offset);
    }

    fn fold(&mut self, field: usize, bytes: &[u8], ends: bool) {
        if field == self.row.len() {
            self.row.push(Vec::new());
        }
        assert_eq!(field + 1, self.row.len(), "fields are handed over in order");
        if self.holds(field) {
            assert!(ends && self.row[field].is_empty(), "a held field is handed over once");
        }
        self.row[field].extend_from_slice(bytes);
    }

    fn end_row(&mut self, fields: usize) {
        assert_eq!(fields, self.row.len(), "every field ended");
        self.rows.push_back(std::mem::take(&mut self.row));
    }
}

/// A row's fields as a rendering shows them.
fn render_fields<'a>(fields: impl Iterator<Item = &'a [u8]>) -> String {
    let fields: Vec<String> = fields.map(|f| String::from_utf8_lossy(f).into_owned()).collect();
    format!("{} fields {:?}", fields.len(), fields.join("|"))
}

fn stream(file: &[u8], read: ReadOptions, stream: bool) -> Streamed {
    stream_holding(file, read, stream, None)
}

/// [`stream`], its fold holding field `holds` whole.
fn stream_holding(file: &[u8], read: ReadOptions, stream: bool, holds: Option<usize>) -> Streamed {
    stream_giving_up(file, read, stream, holds, false)
}

/// [`stream_holding`], its carry made — where `give_up` — to give up what it
/// holds past its chunk before every chunk it absorbs and take it back read
/// again from `file` a chunk at a time, as a reader a ledger asks does
/// ([`draw_absorbed`]).
fn stream_giving_up(
    file: &[u8],
    read: ReadOptions,
    stream: bool,
    holds: Option<usize>,
    give_up: bool,
) -> Streamed {
    let mut out = Streamed { events: Ok(Vec::new()), streamed: 0, allocated: 0, given_up: 0 };
    let mut events = Vec::new();
    let mut fold = Recorder { holds, ..Recorder::default() };
    let mut chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, read);
    let mut read_pos = 0usize;
    let ran: Result<()> = (|| loop {
        let want = read.chunk().min(file.len() - read_pos);
        let bytes = Bytes::copy_from_slice(&file[read_pos..read_pos + want]);
        chunked.hold_to_bound(&bytes)?;
        let eof = read_pos + want >= file.len();
        if give_up && chunked.carry.charge_absorbing(&bytes, eof, Some(&fold)) > 0 {
            let given = chunked.carry.give_up();
            let range = given.range(read_pos as u64);
            let (start, end) = (range.start as usize, range.end as usize);
            for again in file[start..end].chunks(read.chunk_size_bytes) {
                chunked.carry.restore(again);
            }
            out.given_up += 1;
        }
        let mut chunk = chunked.feed(bytes, Some(&mut fold));
        read_pos += want;
        while let Some(event) = chunk.next_event()? {
            let past = chunk.scanner().position();
            events.push(match event {
                Event::Row(Row { offset, index, raw }) => {
                    let fields = render_fields(pgdt_core::split_fields(raw));
                    format!("row {index}@{offset}..{past}, {fields}")
                }
                Event::StreamedRow(StreamedRow { offset, index, len, fields }) => {
                    assert_eq!(offset + len, past, "a streamed row's length");
                    out.streamed += 1;
                    let folded = fold.rows.pop_front().expect("the fold ended the row");
                    assert_eq!(fold.starts.pop_front(), Some(offset), "where the row began");
                    assert_eq!(folded.len(), fields, "the fold's fields are the row's");
                    let fields = render_fields(folded.iter().map(Vec::as_slice));
                    format!("row {index}@{offset}..{past}, {fields}")
                }
                Event::CopyStart(start) => {
                    chunk.stream_rows(stream);
                    format!("{:?}", Event::CopyStart(start))
                }
                other => format!("{other:?}"),
            });
        }
        out.allocated = out.allocated.max(chunked.carry.allocated());
        if chunked.at_end() {
            return Ok(());
        }
    })();
    out.events = ran.map(|()| events);
    out
}

/// A block of short rows around rows many chunks long — one ending as
/// `long_ending` says and the rest as the block does, a backslash before the chunk boundary and a CR escaped
/// across one among them, one ending in a CR a backslash escapes, the last
/// field's own byte, and one whose delimiters lie among its long
/// values, a tab a backslash precedes among them, so its fields are counted
/// across chunk boundaries — and the DDL after it.
fn streamable(len: usize, block_ending: &str, long_ending: &str) -> Vec<u8> {
    let value = "x".repeat(len);
    let mut file = b"COPY public.t (a, b) FROM stdin;\n".to_vec();
    for row in [
        format!("1\tshort{block_ending}"),
        format!("2\t{value}{long_ending}"),
        format!("3\t\\\\{value}\\\r{value}{block_ending}"),
        format!("4\tab{block_ending}"),
        format!("5\t{value}\\\\{block_ending}"),
        format!("6\t{value}\t\t{value}\\\t{value}\t{block_ending}"),
        format!("7\t{value}\\\r{block_ending}"),
    ] {
        file.extend_from_slice(row.as_bytes());
    }
    file.extend_from_slice(format!("\\.{block_ending}\nSELECT 1;\n").as_bytes());
    file
}

/// **A streamed row reads as the row it stands for**: whatever its ending,
/// wherever the chunk boundaries fall, a read loop streaming a block's rows
/// answers the events — rows by index, offset, end and fields, a streamed
/// row's as its fold was handed them, a held field whole and its ending
/// stripped as a held row's is — and the refusals of one holding them, a
/// terminator split across chunks included, and streams each row a whole
/// chunk passes inside once it is too long to be the terminator.
#[test]
fn a_streamed_row_reads_as_the_row_it_stands_for() {
    for (block, long) in
        [("\n", "\n"), ("\r\n", "\r\n"), ("\n", "\r\n"), ("\r\n", "\n"), ("\n", "\r\rx\n")]
    {
        let file = streamable(200, block, long);
        for chunk_size in [1usize, 2, 3, 4, 5, 7, 13, 64, 199, 4096] {
            let read = options(chunk_size);
            let held = stream(&file, read, false);
            let streamed = stream_holding(&file, read, true, Some(1));
            let context = format!("{block:?} block, {long:?} row, chunk {chunk_size}");
            match (&held.events, &streamed.events) {
                (Ok(held), Ok(got)) => assert_eq!(got, held, "{context}"),
                (Err(held), Err(got)) => {
                    assert_eq!(format!("{got:?}"), format!("{held:?}"), "{context}");
                }
                (held, got) => panic!("{context}: held {held:?}, streamed {got:?}"),
            }
            assert_eq!(held.streamed, 0, "{context}");
            if chunk_size <= 64 && streamed.events.is_ok() {
                assert!(streamed.streamed >= 3, "{context}: {} streamed", streamed.streamed);
            }
        }
    }
}

/// **A streamed row holds nothing**: a block whose rows run to many chunks
/// keeps a few chunks allocated between two chunks at any line length,
/// where holding them keeps the line.
#[test]
fn a_streamed_row_holds_nothing_at_any_length() {
    let chunk_size = 64;
    for len in [1 << 10, 1 << 16, 1 << 20] {
        let file = streamable(len, "\n", "\n");
        let held = stream(&file, options(chunk_size), false);
        let streamed = stream(&file, options(chunk_size), true);
        assert_eq!(streamed.events.unwrap(), held.events.unwrap());
        assert!(held.allocated > len, "{len}: held {}", held.allocated);
        assert!(streamed.allocated <= 4 * chunk_size, "{len}: streamed {}", streamed.allocated);
    }
}

/// **A streamed row past the bound is refused as a held one is**, at its
/// start; and one the file ends inside a block in is the block's refusal,
/// as a held one is.
#[test]
fn a_streamed_row_is_refused_where_a_held_one_is() {
    let file = streamable(200, "\n", "\n");
    let row_start = file.windows(2).position(|w| w == b"2\t").unwrap() as u64;
    for chunk_size in [5usize, 40, 64] {
        for streams in [false, true] {
            match stream(&file, bounded(chunk_size, 100), streams).events {
                Err(Error::LineTooLong { offset, .. }) => {
                    assert_eq!(offset, Position::in_file(row_start))
                }
                other => panic!("chunk {chunk_size}, streamed {streams}: {other:?}"),
            }
        }
    }

    let mut file = b"COPY public.t (a) FROM stdin;\n1\n".to_vec();
    file.extend_from_slice("x".repeat(300).as_bytes());
    for chunk_size in [1usize, 7, 64] {
        let got = stream(&file, options(chunk_size), true);
        assert!(
            matches!(&got.events, Err(Error::UnterminatedCopyBlock { header_offset }) if header_offset.offset() == 0),
            "chunk {chunk_size}: {:?}",
            got.events
        );
        assert_eq!(got.streamed, usize::from(chunk_size < 300), "chunk {chunk_size}");
    }
}

/// **A block's end undoes its streaming**: a line after its terminator that
/// outgrows its chunk is carried whole, as every line outside a block is.
#[test]
fn a_line_after_a_streamed_block_is_held() {
    let file = long_lines(1 << 12);
    let held = stream(&file, options(64), false);
    let streamed = stream(&file, options(64), true);
    assert_eq!(streamed.events.unwrap(), held.events.unwrap());
    assert_eq!(streamed.streamed, 1, "the row alone");
    assert!(streamed.allocated > 1 << 12, "the last line held, {}", streamed.allocated);
}

/// **What a carry will hold past its chunk is the line it carries
/// completed, or joined whole**, and nothing where that fits a chunk or
/// nothing is carried.
#[test]
fn a_carry_charges_what_it_will_hold_past_its_chunk() {
    let carry = carrying(b"abcdef");
    assert_eq!(carry.charge_absorbing(b"gh\nij", false, None), 9, "completed by the prefix");
    assert_eq!(carry.charge_absorbing(b"ghij", false, None), 10, "joined whole");
    let short = carrying(b"ab");
    assert_eq!(short.charge_absorbing(b"c\nde", false, None), 0, "no longer than its chunk");
    let nothing = ChunkCarry::new(4);
    assert_eq!(nothing.charge_absorbing(b"abcdefgh", false, None), 0, "nothing carried");
}

/// **A row its carry starts streaming over the next chunk is drawn for
/// nothing** but the field its fold holds whole across their boundary,
/// keyed by where that field starts, as the next chunk keys it once the row
/// streams; a row the chunk ends, the file ends or whose block reads its
/// rows whole is held, and charged as a line, as is a line held past its
/// chunk before its block streamed rows.
#[test]
fn a_row_a_carry_starts_streaming_draws_only_the_field_its_fold_holds() {
    let carry = carrying_streamed(b"1\tab", true);
    let holding = |field| Recorder { holds: Some(field), ..Recorder::default() };
    let charge = |next: &[u8], eof, fold: Option<&Recorder>| {
        carry.charge_absorbing(next, eof, fold.map(|fold| fold as &dyn FieldFold))
    };
    assert_eq!(charge(b"efgh", false, None), 0, "streamed, read by no fold");
    assert_eq!(charge(b"efgh", false, Some(&Recorder::default())), 0, "its fold holds none");
    assert_eq!(charge(b"efgh", false, Some(&holding(0))), 0, "the field held lies in a chunk");
    assert_eq!(charge(b"efgh", false, Some(&holding(1))), 6, "the field held, joined whole");
    assert_eq!(charge(b"efg\th", false, Some(&holding(1))), 5, "to its delimiter");
    assert_eq!(charge(b"efgh", true, None), 8, "the file ends: held");
    assert_eq!(charge(b"ef\ngh", false, None), 7, "the chunk ends it: held");
    let whole = carrying_streamed(b"1\tab", false);
    assert_eq!(whole.charge_absorbing(b"efgh", false, None), 8, "rows read whole: held");
    let held = carrying_streamed(b"1\tabcd", true);
    assert_eq!(held.charge_absorbing(b"efgh", false, None), 10, "held before it streamed");

    let mut fold = holding(1);
    let mut carry = carrying_streamed(b"1\tab", true);
    let start = carry.holding_from(4, b"efgh", false, Some(&fold));
    assert_eq!(start, 2, "where the held field starts");
    let _ = carry.absorb(b"efgh", false, 0, Some(&mut fold));
    assert_eq!(carry.holding_from(8, b"ij", false, Some(&fold)), start, "streamed, keyed alike");
    assert_eq!(carry.charge_absorbing(b"ij", false, Some(&fold)), 8, "grown on");
}

/// **A carry that gives up what it holds and takes it back reads as one that
/// never gave it up**: the line it carries, and the field a streamed row's
/// fold holds whole, its CR held back included, dropped before every chunk
/// that grows either past its chunk and read again from where they lie —
/// whatever the row's ending and wherever the chunk boundaries fall.
#[test]
fn a_carry_given_up_and_taken_back_reads_as_one_never_given_up() {
    for (block, long) in
        [("\n", "\n"), ("\r\n", "\r\n"), ("\n", "\r\n"), ("\r\n", "\n"), ("\n", "\r\rx\n")]
    {
        let file = streamable(200, block, long);
        for chunk_size in [1usize, 2, 3, 5, 13, 64, 199] {
            let read = options(chunk_size);
            for (stream, holds) in [(false, None), (true, Some(1)), (true, Some(3))] {
                let context = format!(
                    "{block:?} block, {long:?} row, chunk {chunk_size}, {stream} {holds:?}"
                );
                let kept = stream_giving_up(&file, read, stream, holds, false);
                let given = stream_giving_up(&file, read, stream, holds, true);
                match (&kept.events, &given.events) {
                    (Ok(kept), Ok(got)) => assert_eq!(got, kept, "{context}"),
                    (Err(kept), Err(got)) => {
                        assert_eq!(format!("{got:?}"), format!("{kept:?}"), "{context}");
                    }
                    (kept, got) => panic!("{context}: kept {kept:?}, given up {got:?}"),
                }
                assert_eq!(kept.given_up, 0);
                // Field 3 is long only in the sixth row, which a block
                // refused at its second never reaches.
                let reached = holds != Some(3) || kept.events.is_ok();
                assert!(!reached || given.given_up > 0, "{context}: nothing given up");
            }
        }
    }
}

/// A [`ChunkedScanner`] alone, folding nothing, as a test's loop sends it to
/// its thread ([`ChunkedScanner::read_on`]).
struct Alone(ChunkedScanner);

impl ReadsChunks for Alone {
    fn chunked(&mut self) -> (&mut ChunkedScanner, Option<&mut dyn FieldFold>) {
        (&mut self.0, None)
    }
}

/// **`chunked`'s next chunk, read on `thread` as a drawing loop reads it**
/// ([`ChunkedScanner::read_on`]): the scanner back, the chunk, and what its
/// draw will charge, not yet drawn for ([`ChunkedScanner::draw_on`]) nor
/// fed. A test then polls the draw by hand, on the runtime, where every
/// read again a source declining the synchronous read makes is the
/// source's own (`docs/design/decisions.md`, "D281").
async fn read_drawing(
    chunked: ChunkedScanner,
    thread: &ReaderThread<'_>,
) -> (ChunkedScanner, Bytes, Absorbing) {
    let (read, bytes, absorbing) =
        ChunkedScanner::read_on(Alone(chunked), thread, true).await.unwrap();
    (read.0, bytes, absorbing.expect("a read loop drawing measures its draw"))
}

/// **A held line waits behind an earlier one, and gives its own up to it**:
/// on a ledger with no room, a read loop's line past its chunk waits while an
/// earlier line holds, its chunk dropped and read again once admitted; and
/// asked for its room by an earlier line, it drops the line, waits behind
/// that line and reads the line again from its start — its events those of a
/// loop drawing on no ledger, its source read past the file's length.
#[tokio::test]
async fn a_held_line_waits_behind_an_earlier_one_and_gives_its_own_up() {
    use pgdt_io::{Admission, Allowance, Arrangement, ArrangementRequest};
    use std::future::Future;
    use std::task::{Context, Waker};

    let mut file = b"SET x = 1;\nCOPY public.t (a) FROM stdin;\n".to_vec();
    file.extend_from_slice("x".repeat(300).as_bytes());
    file.extend_from_slice(b"\n1\n\\.\n");
    let chunk_size = 16;
    let reference = drive(&file, chunk_size).events;
    let source = InMemory {
        file: Bytes::from(file.clone()),
        open: false,
        reached: std::sync::atomic::AtomicBool::new(false),
        read: std::sync::atomic::AtomicUsize::new(0),
    };
    // An allowance whose room other scans drew whole: a ledger of no room,
    // which admits the earliest line alone, under a floor refusing none here.
    let (allowance, request) =
        (Allowance::Stated(1 << 30), ArrangementRequest::recommended(1, None));
    let drawn = Arrangement::resolve(&allowance, request).unwrap().ledger().capacity().unwrap();
    let ledger = Arrangement::resolve(&allowance, ArrangementRequest { drawn, ..request }).unwrap();
    let ledger = ledger.ledger().clone();
    assert_eq!(ledger.capacity(), Some(0));
    assert!(ledger.floor().unwrap().holds > file.len() as u64);
    let (mut earlier, mut reader) = (ledger.holder(), ledger.holder());
    let mut cx = Context::from_waker(Waker::noop());
    let drawn =
        std::pin::pin!(earlier.draw(Position::in_file(0), NonZeroU64::MIN)).as_mut().poll(&mut cx);
    assert_eq!(drawn, Poll::Ready(Admission::Held), "the earliest line alone");

    let mut chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, options(chunk_size));
    let source = Arc::new(source);
    let owned = OwnedSource::ownerless(Arc::clone(&source));
    let thread = ReaderThread::new(&owned, "a test's reader");
    let (mut events, mut waited, mut gave_up) = (Vec::new(), false, false);
    while !chunked.at_end() {
        // Once the reader holds its line, an earlier one asks for room,
        // handing its holder back once admitted.
        let mut asking = (waited && !gave_up && reader.held() > 0).then(|| {
            let mut asker = ledger.holder();
            let mut draw = Box::pin(async move {
                (asker.draw(Position::in_file(0), NonZeroU64::MIN).await, asker)
            });
            assert!(draw.as_mut().poll(&mut cx).is_pending(), "the reader holds the room");
            draw
        });
        let (read, mut bytes, absorbing) = read_drawing(chunked, &thread).await;
        chunked = read;
        let drawing = Drawing::held(&mut reader);
        let mut next = Box::pin(chunked.draw_on(drawing, &thread, &mut bytes, absorbing));
        loop {
            match next.as_mut().poll(&mut cx) {
                Poll::Ready(drawn) => break drawn.unwrap(),
                // The reader gave its line up and waits behind the earlier
                // one, which is admitted now and done with its line.
                Poll::Pending if asking.is_some() => {
                    let Poll::Ready((admitted, asker)) =
                        asking.take().unwrap().as_mut().poll(&mut cx)
                    else {
                        panic!("the earlier line waits on the reader that gave its own up");
                    };
                    assert_eq!(admitted, Admission::Held);
                    gave_up = true;
                    drop(asker);
                }
                // The reader waits behind the earlier line until it is done.
                Poll::Pending => {
                    assert!(!waited, "it waits behind the earlier line once");
                    waited = true;
                    earlier.release();
                }
            }
        }
        drop(next);
        let mut chunk = chunked.feed(bytes, None);
        while let Some(event) = chunk.next_event().unwrap() {
            events.push(format!("{event:?}"));
        }
        assert!(asking.is_none(), "the reader drew without giving its line up");
    }
    assert!(waited && gave_up, "waited {waited}, gave up {gave_up}");
    assert_eq!(events, reference);
    let read = source.read.load(std::sync::atomic::Ordering::SeqCst);
    // The chunk dropped while it waited, and the line past its chunk.
    let again = file.len() + 2 * chunk_size;
    assert!(read > again, "the line read again: {read} bytes of {}", file.len());
}

/// What [`hold_units`] saw: every event rendered, each unit as the buffer its
/// last line was scanned from held it, the most a carry held between two
/// chunks, the bytes handed to the scanner that it had not scanned, how
/// often the carry gave up what it held, the bytes read from the file, and
/// each draw a chunk charged with the carry pass's line beside it.
struct Units {
    events: Vec<String>,
    units: Vec<(u64, Vec<u8>)>,
    high_water: usize,
    scanned: usize,
    given_up: usize,
    read: usize,
    draws: Vec<Drawn>,
}

/// A chunk's draw ([`ChunkCarry::charge_absorbing`]), where it charged
/// anything: where what it charged starts, how much, and the line its carry
/// pass then scanned, at the file offset of its first byte.
#[derive(Debug)]
struct Drawn {
    from: u64,
    charge: u64,
    line: (u64, usize),
}

/// Feed `file` to a [`ChunkedScanner`] in `read`'s chunks, as its read
/// ([`ChunkedScanner::read_on`]) reads them — the rest of a read its passes kept, or else the file's next
/// bytes — its scanner holding a unit, as a tuple across lines is held,
/// from each line opening with `(` to the next line ending with `)`, and
/// holding at every line of one that the span the line was scanned from
/// holds the unit from its first byte, as the file does. Where `give_up`,
/// the carry gives up what it holds past its chunk before every chunk and
/// takes it back read again, as a reader a ledger asks does
/// ([`draw_absorbed`]).
fn hold_units(file: &[u8], read: ReadOptions, give_up: bool) -> Result<Units> {
    let mut out = Units {
        events: Vec::new(),
        units: Vec::new(),
        high_water: 0,
        scanned: 0,
        given_up: 0,
        read: 0,
        draws: Vec::new(),
    };
    let mut chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, read);
    loop {
        let read_pos = chunked.read_pos().offset() as usize;
        let bytes = if chunked.kept.is_empty() {
            let want = read.chunk().min(file.len() - read_pos);
            out.read += want;
            Bytes::copy_from_slice(&file[read_pos..read_pos + want])
        } else {
            std::mem::take(&mut chunked.kept)
        };
        chunked.hold_to_bound(&bytes)?;
        let eof = read_pos + bytes.len() >= file.len();
        let charge = chunked.carry.charge_absorbing(&bytes, eof, None);
        let from = chunked.carry.holding_from(read_pos as u64, &bytes, eof, None);
        if give_up && charge > 0 {
            let range = chunked.carry.give_up().range(read_pos as u64);
            for again in file[range.start as usize..range.end as usize].chunks(read.chunk()) {
                chunked.carry.restore(again);
            }
            out.given_up += 1;
        }
        let mut chunk = chunked.feed(bytes, None);
        if charge > 0 {
            let line = (chunk.span().0, chunk.span().1.len());
            out.draws.push(Drawn { from, charge, line });
        }
        while let Some(event) = chunk.next_event()? {
            if let Event::Line(line) = &event {
                let past = chunk.scanner().position();
                let held = chunk.scanner.held;
                let opens = held.is_none() && line.raw.starts_with(b"(");
                if let Some(from) = held.or(opens.then_some(line.offset)) {
                    let (base, span) = chunk.span();
                    assert!(base <= from, "the span begins at {base}, past the unit at {from}");
                    let unit = &span[(from - base) as usize..(past - base) as usize];
                    assert_eq!(unit, &file[from as usize..past as usize], "the unit at {from}");
                    if line.raw.ends_with(b")") {
                        out.units.push((from, unit.to_vec()));
                        chunk.scanner.hold(None)?;
                    } else {
                        chunk.scanner.hold(Some(from))?;
                    }
                }
            }
            out.events.push(format!("{event:?}"));
        }
        out.scanned += chunk.scanned();
        out.high_water = out.high_water.max(chunked.carried());
        if chunked.at_end() {
            return Ok(out);
        }
    }
}

/// Tuples across lines around a `COPY` block: one on a line, one over two,
/// one of three `len`-byte lines, one over blank lines, and one of `many`
/// short lines.
fn tuples(len: usize, many: usize) -> Vec<u8> {
    let mut file =
        b"SET standard_conforming_strings = on;\n(1, 'one')\n(2, 'two\nlines')\n".to_vec();
    let long = |c: &str| c.repeat(len);
    file.extend_from_slice(
        format!("(3, '{}\n{}\n{}')\n", long("x"), long("y"), long("z")).as_bytes(),
    );
    file.extend_from_slice(
        b"(4,\n\n\n'blank lines'\n)\nCOPY public.t (a) FROM stdin;\n1\n2\n\\.\n",
    );
    file.extend_from_slice(b"(5, 'many\n");
    file.extend_from_slice("line\n".repeat(many).as_bytes());
    file.extend_from_slice(b"')\nSELECT 1;\n");
    file
}

/// The units [`hold_units`] holds in `file`, found over its lines alone.
fn units_of(file: &[u8]) -> Vec<(u64, Vec<u8>)> {
    let (mut units, mut at, mut open) = (Vec::new(), 0usize, None);
    for line in file.split_inclusive(|&b| b == b'\n') {
        let raw = line.strip_suffix(b"\n").unwrap_or(line);
        let from = *open.get_or_insert(at);
        at += line.len();
        if !raw.starts_with(b"(") && from == at - line.len() {
            open = None;
        } else if raw.ends_with(b")") {
            units.push((from as u64, file[from..at].to_vec()));
            open = None;
        }
    }
    units
}

/// **A unit held across lines is read whole from one buffer, wherever the
/// chunk boundaries fall** ([`ChunkCarry`]): the carry keeps it from its
/// first byte with the lines after it, the read's rest behind a carry pass
/// leaving one kept as the next chunk, so every line of it is scanned from a
/// span holding it whole — and the events, units and offsets are a
/// whole-file read's, given up and taken back or not. The carry holds no
/// more than the longest unit or line, each byte is read once and scanned
/// about once, however many chunks a unit spans, and **what a chunk draws
/// for is the line its carry pass scans**: from the unit's first byte, or
/// the line's, to an LF, nothing after it joined.
#[test]
fn a_unit_held_across_lines_is_read_whole_wherever_the_chunks_fall() {
    let file = tuples(100, 400);
    let reference = hold_units(&file, options(1 << 20), false).unwrap();
    assert_eq!(reference.units, units_of(&file));
    assert_eq!(reference.units.len(), 5);
    let longest = reference.units.iter().map(|(_, unit)| unit.len()).max().unwrap();
    for chunk_size in [1usize, 2, 3, 5, 7, 13, 64, 99, 100, 101, 4096] {
        for give_up in [false, true] {
            let context = format!("chunk {chunk_size}, given up {give_up}");
            let got = hold_units(&file, options(chunk_size), give_up).unwrap();
            assert_eq!(got.events, reference.events, "{context}");
            assert_eq!(got.units, reference.units, "{context}");
            assert!(got.high_water <= longest, "{context}: carried {}", got.high_water);
            assert!(
                got.scanned <= 2 * file.len(),
                "{context}: scanned {} bytes of a {}-byte file",
                got.scanned,
                file.len()
            );
            assert!(!give_up || chunk_size > longest || got.given_up > 0, "{context}");
            assert_eq!(got.read, file.len(), "{context}: every byte read once");
            for drawn in got.draws.iter().filter(|drawn| drawn.line.1 > 0) {
                assert_eq!(drawn.line, (drawn.from, drawn.charge as usize), "{context}");
                let end = (drawn.from + drawn.charge) as usize;
                assert!(file[end - 1] == b'\n' || end == file.len(), "{context}: {drawn:?}");
            }
        }
    }
}

/// **A unit is held to the bound as a line is** (`docs/design/decisions.md`,
/// "D164"): one of exactly the bound, its last line's LF included, is read,
/// and one a byte longer refused at its start, naming no table, whatever
/// the chunk — whether a read would carry it past the bound or the line
/// ending it does.
#[test]
fn a_unit_is_refused_exactly_past_the_bound() {
    // `(1, '`, the value, its LF, `')` and its LF: the unit's length at
    // `len + 9`.
    let file = |len: usize| format!("SELECT 1;\n(1, '{}\n')\nSELECT 2;\n", "x".repeat(len));
    let bound = 48;
    for chunk_size in [1usize, 5, 16, 47, 48, 64, 4096] {
        let read = bounded(chunk_size, bound);
        let units = hold_units(file(bound - 9).as_bytes(), read, false)
            .unwrap_or_else(|e| panic!("chunk {chunk_size}: {e}"))
            .units;
        assert_eq!(units.iter().map(|(_, unit)| unit.len()).collect::<Vec<_>>(), [bound]);
        match hold_units(file(bound - 8).as_bytes(), read, false) {
            Err(Error::LineTooLong { offset, table: None, bound: 48 }) if offset.offset() == 10 => {
            }
            Err(other) => panic!("chunk {chunk_size}: {other:?}"),
            Ok(_) => panic!("chunk {chunk_size}: a unit past the bound read"),
        }
    }
}

/// **A unit carried is charged with what of the next chunk joins it**: the
/// whole of it where the two fit the chunk term, which draws nothing, and
/// otherwise its first line-terminated prefix, keyed by the unit's first
/// byte, as a carried line completed is (`docs/design/decisions.md`,
/// "D173").
#[test]
fn a_carried_unit_is_charged_to_the_lf_that_joins_it() {
    let mut chunked = ChunkedScanner::new(Scanner::new(), 100, options(8));
    let mut chunk = chunked.feed(Bytes::from_static(b"SET x;\n(1,\nab"), None);
    let mut lines = Vec::new();
    while let Some(event) = chunk.next_event().unwrap() {
        if let Event::Line(line) = event {
            if line.raw.starts_with(b"(") {
                chunk.scanner.hold(Some(line.offset)).unwrap();
            }
            lines.push(line.offset);
        }
    }
    assert_eq!(lines, [0, 7]);
    assert_eq!(chunked.carried(), 6, "the unit, and the line after it");
    assert_eq!(chunked.carry.charge_absorbing(b"cd\nef", false, None), 9, "to its first LF");
    assert_eq!(chunked.carry.holding_from(13, b"cd\nef", false, None), 7, "at the unit");
    assert_eq!(chunked.carry.charge_absorbing(b"cdefgh", false, None), 12, "no LF: joined whole");
    assert_eq!(chunked.carry.charge_absorbing(b"c\n", false, None), 0, "within its chunk");
    assert!(!chunked.carry.passes_bound(b"cd\nef", 9), "measured to its LF");
    assert!(chunked.carry.passes_bound(b"cd\nef", 8));
}

/// **A unit past its chunk term joins a read a line at a time**: a carry
/// pass leaving one keeps the read's rest as the next chunk, scanned in
/// place once a line releases the unit, so each line a carry pass scans is
/// drawn for as the unit to its next LF, never with what follows it, and
/// every byte is read once.
#[test]
fn a_unit_past_its_chunk_term_joins_a_read_a_line_at_a_time() {
    // `(1, 'a` at 7; the reads of 8 end at 8, 16, 24 and 32.
    let file = b"SET x;\n(1, 'a\nbb\nccc\nd')\nS 1;\nS 2;\n";
    let got = hold_units(file, options(8), false).unwrap();
    let reference = hold_units(file, options(1 << 20), false).unwrap();
    assert_eq!(got.events, reference.events);
    assert_eq!(got.units, [(7, b"(1, 'a\nbb\nccc\nd')\n".to_vec())]);
    assert_eq!(got.read, file.len());
    let lines: Vec<_> = got.draws.iter().filter(|drawn| drawn.line.1 > 0).collect();
    assert!(lines.iter().all(|drawn| drawn.from == 7 && drawn.line == (7, drawn.charge as usize)));
    // Joined whole, a read would hold `S 1;` and part of `S 2;` behind it.
    let charges: Vec<_> = lines.iter().map(|drawn| drawn.charge).collect();
    assert_eq!(charges, [10, 14, 18], "to each LF of the unit");
    assert!(got.high_water <= 18, "carried {}", got.high_water);
}

/// A tuple's length, its row, and the row bytes its run kept allocated as it
/// was handed out ([`Scanner::run_written`]).
type Seen = (u64, Vec<u8>, (usize, Option<usize>));

/// **A held tuple's row leaves its run's buffer for a mapping reserved at
/// its bound** (`docs/design/decisions.md`, "D187"): a tuple whose row could
/// take the rows past their chunk is written into a mapping of twice its
/// tuple, the buffer kept within the chunk, and the mapping unmapped as the
/// next line is read, the rows read as at any chunk.
#[test]
fn a_held_tuple_s_row_leaves_its_run_s_buffer_for_a_mapping() {
    let long = "x".repeat(300);
    let file = format!(
        "INSERT INTO public.t VALUES (1, 'a');\n\
         INSERT INTO public.t VALUES (2, '{long}');\n\
         INSERT INTO public.t VALUES (3, 'b');\n"
    );
    let tuples = |chunk: usize| {
        let mut chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, options(chunk));
        let mut seen = Vec::new();
        while !chunked.at_end() {
            let mut events = chunked.next_chunk_of(file.as_bytes()).unwrap();
            while let Some(event) = events.next_event().unwrap() {
                if let Event::RunTuple(tuple) = event {
                    let row = events.run_row().unwrap().unwrap().raw.to_vec();
                    let written = events.scanner().run_written().unwrap();
                    seen.push((tuple.end - tuple.offset, row, written));
                }
            }
        }
        seen
    };
    let rows = |seen: &[Seen]| seen.iter().map(|(_, row, _)| row.clone()).collect::<Vec<_>>();
    let whole = tuples(1 << 20);
    assert_eq!(
        rows(&whole),
        [b"1\ta".to_vec(), format!("2\t{long}").into_bytes(), b"3\tb".to_vec()]
    );
    assert!(whole.iter().all(|(_, _, (_, mapped))| mapped.is_none()), "within its chunk");
    let chunk = 16;
    let held = tuples(chunk);
    assert_eq!(rows(&held), rows(&whole));
    for (k, (tuple, _, (small, mapped))) in held.iter().enumerate() {
        assert!(*small <= chunk, "tuple {k}: a buffer of {small}");
        match k {
            1 => assert!(mapped.is_some_and(|m| m as u64 >= 2 * tuple), "tuple {k}: {mapped:?}"),
            _ => assert_eq!(*mapped, None, "tuple {k}: unmapped"),
        }
    }
}

/// **What a read loop holds past its chunk is charged with the rows a run
/// writes beside it** ([`held_charge`]; `docs/design/decisions.md`, "D187"):
/// three times it for a pass, and the held bytes and twice them at a query's
/// charge — where the line is a run's, or outside a block and a run opens
/// `INSERT INTO`, and not a block's or another statement's.
#[test]
fn a_run_s_held_line_is_charged_with_its_rows() {
    assert_eq!(held_charge(10, false, |held| held), 10);
    assert_eq!(held_charge(10, true, |held| held), 30);
    assert_eq!(held_charge(10, true, |held| 2 * held), 50);
    let cases: [(&[u8], bool); 4] = [
        (b"SET x;\nINSERT INTO public.t VALUES (1, 'ab", true),
        (b"INSERT INTO public.t VALUES (1, 'a');\nINSERT INTO public.t VALUES (2, 'b", true),
        (b"SET x;\nSELECT 'ab", false),
        (b"COPY public.t (a) FROM stdin;\nab", false),
    ];
    for (bytes, rows) in cases {
        let mut chunked = ChunkedScanner::new(Scanner::new(), 1 << 10, options(1 << 10));
        let mut chunk = chunked.feed(Bytes::from_static(bytes), None);
        while chunk.next_event().unwrap().is_some() {}
        assert!(chunked.carried() > 0, "{}", String::from_utf8_lossy(bytes));
        assert_eq!(chunked.carry.writes_rows(), rows, "{}", String::from_utf8_lossy(bytes));
    }
}

// A row's excess drawn before it is written (`docs/design/decisions.md`,
// "D189"): a read loop drawing on a ledger stops at a tuple whose
// row passes `RUN_ROW_FACTOR` times it, draws the excess at its `(`, and
// reads it again from there, handing out what a loop drawing nothing does.

/// Runs holding each form whose row passes twice its tuple — an `X''`
/// string, a bare number with an exponent in a text column, and a negative
/// one in an object-identifier column — among tuples within it, a tuple
/// across lines, several on a line, a statement ending before one on its
/// line, and a float's exponent, within it; then a `COPY` block.
fn excesses() -> Vec<u8> {
    let hex = "F".repeat(40);
    format!(
        "SET standard_conforming_strings = on;\n\
         INSERT INTO public.a VALUES (1, 'x'), (2, X'{hex}'), (3, 'y');\n\
         INSERT INTO public.a VALUES (4, 1e40);INSERT INTO public.a VALUES (5,\n \
         X'{hex}'), (6, X'F');\n\
         INSERT INTO public.a VALUES (7, 'z'), (8, X'{hex}'),\n  (9, 1e3), (10, X'{hex}');\n\
         \n\
         INSERT INTO public.b VALUES (-1,-1,1), (5, 5, -3), (-2,-3,1e2);\n\
         \n\
         COPY public.c (a) FROM stdin;\n1\n\\.\n"
    )
    .into_bytes()
}

/// What `public.b` declares: two `oid` columns and a float's.
fn declared(table: &str) -> Option<Vec<DeclaredColumn>> {
    let column = |name: &str, class| DeclaredColumn {
        name: name.into(),
        generated: false,
        class,
        bits: BitString::Digits,
    };
    (table == "public.b").then(|| {
        vec![
            column("o", BareNumber::Oid),
            column("p", BareNumber::Oid),
            column("f", BareNumber::Float),
        ]
    })
}

/// What a read of `file` in `chunk_size` chunks hands out — each event, a
/// tuple's with its row — and, where it `draws`, the excess each stop drew,
/// in order: the scanner's [`Scanner::run_drawn`] as a chunk is read, the
/// chunk beginning at its tuple's `(` the first time.
fn read(file: &[u8], chunk_size: usize, draws: bool) -> (Vec<String>, Vec<Excess>) {
    let chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, options(chunk_size));
    let mut chunked = if draws { chunked.drawing() } else { chunked };
    let (mut events, mut drawn) = (Vec::new(), Vec::<Excess>::new());
    loop {
        if let Some(excess) = chunked.scanner().run_drawn()
            && drawn.last() != Some(&excess)
        {
            assert_eq!(
                chunked.read_pos().offset(),
                excess.offset,
                "a stop's next chunk is at its `(`"
            );
            drawn.push(excess);
        }
        let mut chunk = chunked.next_chunk_of(file).unwrap();
        while let Some(event) = chunk.next_event().unwrap() {
            events.push(rendered(&mut chunk, event));
        }
        if chunked.at_end() {
            return (events, drawn);
        }
    }
}

/// `event` as [`read`] hands it out — a tuple's with its row — a run's
/// start declared to `chunk` as [`declared`] says.
fn rendered(chunk: &mut ChunkEvents<'_>, event: Event<'_>) -> String {
    match event {
        Event::RunStart(start) => {
            chunk.declare_run(declared(&start.qualified_name()));
            format!("RunStart({start:?})")
        }
        Event::RunTuple(tuple) => {
            let row = match chunk.run_row().expect("a tuple's row") {
                Ok(row) => String::from_utf8(row.raw.to_vec()).unwrap(),
                Err(unwritten) => format!("{unwritten:?}"),
            };
            format!("{tuple:?} {row}")
        }
        other => format!("{other:?}"),
    }
}

/// **A loop that draws stops at each tuple whose row passes twice it, and
/// reads as one drawing nothing**, wherever a chunk boundary falls: the
/// same tuples, rows, statement ends, checkpoints, longest hold and largest
/// excess, each stop's excess the one its row is written with — sized before
/// the write as the record measures it after — and none for a tuple within
/// twice it, a float's exponent and a negative bare number outside an
/// object-identifier column among them.
#[test]
fn a_loop_drawing_a_row_s_excess_stops_at_its_tuple_and_reads_as_one_drawing_none() {
    let file = excesses();
    let at = |token: &str| {
        let at = file.windows(token.len()).position(|w| w == token.as_bytes()).unwrap();
        at as u64
    };
    let hex = "F".repeat(40);
    // A row of `row` bytes for the tuple at `token`, `len` bytes long.
    let excess = |token: &str, len: usize, row: usize| Excess {
        offset: at(token),
        bytes: (row - RUN_ROW_FACTOR as usize * len) as u64,
    };
    let two = format!("(2, X'{hex}')");
    let five = format!("(5,\n X'{hex}')");
    let eight = format!("(8, X'{hex}')");
    let ten = format!("(10, X'{hex}')");
    // Each `X''` row its id, a tab and four digits a hex digit; `1e40`'s
    // forty-one digits; a negative OID as its `int4` wrapped, ten digits.
    let expected = vec![
        excess(&two, two.len(), 2 + 160),
        excess("(4, 1e40)", 9, 2 + 41),
        excess(&five, five.len(), 2 + 160),
        excess(&eight, eight.len(), 2 + 160),
        excess(&ten, ten.len(), 3 + 160),
        excess("(-1,-1,1)", 9, 11 + 11 + 1),
        excess("(-2,-3,1e2)", 11, 11 + 11 + 3),
    ];
    for chunk_size in [1usize, 3, 7, 16, 64, 4096] {
        let (reference, none) = read(&file, chunk_size, false);
        assert!(none.is_empty(), "a loop drawing nothing stops nowhere");
        let (events, drawn) = read(&file, chunk_size, true);
        assert_eq!(events, reference, "chunk_size {chunk_size}");
        assert_eq!(drawn, expected, "chunk_size {chunk_size}");
    }
}

/// **A row's excess is drawn at its tuple's `(` before the row is written**,
/// charged as a line its reader reads beside its line's rows, and a draw that
/// waits drops the chunk and reads it again from there: a reader on a ledger
/// whose room an earlier line holds but for the rows waits there, is admitted
/// once that line is done, and hands out what a loop drawing nothing does
/// (`docs/design/decisions.md`, "D189", "D191").
#[tokio::test]
async fn a_row_s_excess_is_drawn_at_its_tuple_and_a_draw_that_waits_reads_it_again() {
    use pgdt_io::{Admission, Allowance, Arrangement, ArrangementRequest};
    use std::future::Future;
    use std::task::{Context, Waker};

    let hex = "F".repeat(40);
    let text = format!("SET x = 1;\nINSERT INTO public.a VALUES (1, 'x'), (2, X'{hex}');\n");
    let file = text.into_bytes();
    let tuple = format!("(2, X'{hex}')");
    let start = file.windows(tuple.len()).position(|w| w == tuple.as_bytes()).unwrap();
    let excess = (2 + 160 - RUN_ROW_FACTOR as usize * tuple.len()) as u64;
    let chunk_size = 4096;
    let (reference, _) = read(&file, chunk_size, false);
    let source = InMemory {
        file: Bytes::from(file.clone()),
        open: false,
        reached: std::sync::atomic::AtomicBool::new(false),
        read: std::sync::atomic::AtomicUsize::new(0),
    };
    // A ledger of room for an earlier line's byte and the run's line rows,
    // the earlier line holding its byte.
    let rows = line_rows(chunk_size);
    let (allowance, request) =
        (Allowance::Stated(1 << 30), ArrangementRequest::recommended(1, None));
    let room = Arrangement::resolve(&allowance, request).unwrap().ledger().capacity().unwrap();
    let drawn = room - (1 + rows);
    let ledger = Arrangement::resolve(&allowance, ArrangementRequest { drawn, ..request }).unwrap();
    let ledger = ledger.ledger().clone();
    assert_eq!(ledger.capacity(), Some(1 + rows));
    let (mut earlier, mut reader) = (ledger.holder(), ledger.holder());
    let mut cx = Context::from_waker(Waker::noop());
    let held =
        std::pin::pin!(earlier.draw(Position::in_file(0), NonZeroU64::MIN)).as_mut().poll(&mut cx);
    assert_eq!(held, Poll::Ready(Admission::Held), "the earliest line alone");

    let mut chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, options(chunk_size));
    let source = Arc::new(source);
    let owned = OwnedSource::ownerless(Arc::clone(&source));
    let thread = ReaderThread::new(&owned, "a test's reader");
    let (mut events, mut waited, mut charges) = (Vec::new(), false, Vec::new());
    while !chunked.at_end() {
        let stopped = chunked.scanner().run_drawn();
        let (read, mut bytes, absorbing) = read_drawing(chunked, &thread).await;
        chunked = read;
        let drawing = Drawing::held(&mut reader);
        let mut next = Box::pin(chunked.draw_on(drawing, &thread, &mut bytes, absorbing));
        loop {
            match next.as_mut().poll(&mut cx) {
                Poll::Ready(drawn) => break drawn.unwrap(),
                Poll::Pending => {
                    assert!(!waited && stopped.is_some(), "it waits once, for the excess");
                    waited = true;
                    earlier.release();
                }
            }
        }
        drop(next);
        let mut chunk = chunked.feed(bytes, None);
        charges.push((stopped.map(|excess| excess.offset), ledger.drawn()));
        while let Some(event) = chunk.next_event().unwrap() {
            events.push(match event {
                Event::RunTuple(tuple) => {
                    let row = chunk.run_row().unwrap().unwrap();
                    format!("{tuple:?} {}", String::from_utf8(row.raw.to_vec()).unwrap())
                }
                other => format!("{other:?}"),
            });
        }
    }
    assert!(waited, "the reader waited behind the earlier line");
    assert_eq!(events, reference);
    // What the ledger lends as each chunk is absorbed: the earlier line's
    // alone, the reader drawing nothing outside the run; beside it the run's
    // line rows, the chunk beginning at its opening line; then the rows and
    // the excess, the earlier line done.
    assert_eq!(charges, [(None, 1), (None, 1 + rows), (Some(start as u64), rows + excess)]);
    // The whole file, then the chunk from the tuple's `(` read again once the
    // draw was admitted, the one it waited with dropped.
    let read = source.read.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(read, file.len() + (file.len() - start), "the chunk at its `(` read again");
}

/// A dump of two runs about a `COPY` block, statements outside both, no line
/// longer than 48 bytes.
fn runs() -> Vec<u8> {
    "SET x = 1;\n\
     INSERT INTO public.a VALUES (1, 'x');\n\
     INSERT INTO public.a VALUES (2, 'y'), (3, 'z');\n\
     \n\
     COPY public.c (a) FROM stdin;\n1\n2\n\\.\n\
     \n\
     SET y = 2;\n\
     INSERT INTO public.b VALUES (4);\n\
     \n\
     SET z = 3;\n"
        .as_bytes()
        .to_vec()
}

/// **A loop that draws stops at a run's opening line where it drew no rows
/// for the chunk, at most once a chunk, and reads as one drawing nothing**,
/// wherever a chunk boundary falls: every chunk handing out a run's tuple
/// is one its loop drew the run's line rows for, the first drawn for after
/// one that was not standing at an `INSERT INTO` line — a stop's, or one
/// its carry holds the start of — and a chunk reading the whole file stops
/// once, at the first run, the second read under the rows drawn for it
/// (`docs/design/decisions.md`, "D191").
#[test]
fn a_drawing_loop_stops_at_a_run_s_opening_line() {
    let file = runs();
    let first = file.windows(6).position(|w| w == b"INSERT").unwrap() as u64;
    for chunk_size in [1usize, 3, 7, 16, 64, 4096] {
        let (reference, _) = read(&file, chunk_size, false);
        let mut chunked =
            ChunkedScanner::new(Scanner::new(), file.len() as u64, options(chunk_size)).drawing();
        let (mut events, mut chunks) = (Vec::new(), Vec::new());
        loop {
            let (at, drawn) = (chunked.scanner().held_from(), chunked.carry.writes_rows());
            let mut chunk = chunked.next_chunk_of(&file).unwrap();
            let mut tuples = false;
            while let Some(event) = chunk.next_event().unwrap() {
                tuples |= matches!(event, Event::RunTuple(_));
                events.push(rendered(&mut chunk, event));
            }
            assert!(drawn || !tuples, "chunk_size {chunk_size}: a tuple at {at} undrawn");
            chunks.push((at, drawn));
            if chunked.at_end() {
                break;
            }
        }
        assert_eq!(events, reference, "chunk_size {chunk_size}");
        // A chunk drawing no rows whose next is drawn for, its scanner
        // standing at the run's opening line.
        for pair in chunks.windows(2) {
            let ((_, before), (at, after)) = (pair[0], pair[1]);
            if !before && after {
                let at = at as usize;
                assert!(file[at..].starts_with(b"INSERT INTO "), "chunk_size {chunk_size}: {at}");
            }
        }
        if chunk_size == 4096 {
            assert_eq!(chunks, [(0, false), (first, true)], "once, at the first run");
        }
    }
}

/// **A run's reader draws its line's rows as each chunk it reads the run in
/// is absorbed, and returns them at the first absorbed outside a run**: the
/// rows a line within its chunk writes, `RUN_ROW_FACTOR` times the chunk,
/// charged as a line — alone by a pass, and at a query's charge — keyed
/// where the chunk begins, nothing held past it
/// (`docs/design/decisions.md`, "D191").
#[tokio::test]
async fn a_run_s_reader_draws_its_line_s_rows_per_chunk() {
    use pgdt_io::{Allowance, Arrangement, ArrangementRequest};
    use std::future::Future;
    use std::task::{Context, Waker};

    let file = runs();
    let (reference, _) = read(&file, 4096, false);
    let source = InMemory {
        file: Bytes::from(file.clone()),
        open: false,
        reached: std::sync::atomic::AtomicBool::new(false),
        read: std::sync::atomic::AtomicUsize::new(0),
    };
    let (allowance, request) =
        (Allowance::Stated(1 << 30), ArrangementRequest::recommended(1, None));
    let ledger = Arrangement::resolve(&allowance, request).unwrap().ledger().clone();
    let mut cx = Context::from_waker(Waker::noop());
    let tripled = |bytes: u64| 3 * bytes;
    let source = Arc::new(source);
    let owned = OwnedSource::ownerless(Arc::clone(&source));
    let thread = ReaderThread::new(&owned, "a test's reader");
    for (chunk_size, query) in [(48usize, false), (64, true), (4096, false), (4096, true)] {
        let mut reader = ledger.holder();
        let mut chunked =
            ChunkedScanner::new(Scanner::new(), file.len() as u64, options(chunk_size));
        let (mut events, mut drew) = (Vec::new(), Vec::new());
        while !chunked.at_end() {
            let (at, writes) = (chunked.read_pos().offset(), chunked.carry.writes_rows());
            let drawing = match query {
                true => Drawing::charged(&mut reader, &tripled),
                false => Drawing::held(&mut reader),
            };
            let (read, mut bytes, absorbing) = read_drawing(chunked, &thread).await;
            chunked = read;
            let next = chunked.draw_on(drawing, &thread, &mut bytes, absorbing);
            let Poll::Ready(drawn) = std::pin::pin!(next).as_mut().poll(&mut cx) else {
                panic!("a ledger with room admits at once");
            };
            drawn.unwrap();
            let mut chunk = chunked.feed(bytes, None);
            let rows = line_rows(chunk_size);
            let wants = if query { tripled(rows) } else { rows };
            let want = if writes { wants } else { 0 };
            assert_eq!(ledger.drawn(), want, "chunk_size {chunk_size} at {at}");
            drew.push(writes);
            while let Some(event) = chunk.next_event().unwrap() {
                events.push(rendered(&mut chunk, event));
            }
        }
        assert_eq!(events, reference, "chunk_size {chunk_size}");
        assert!(drew.contains(&true) && drew.contains(&false), "chunk_size {chunk_size}");
        drop(reader);
        assert_eq!(ledger.drawn(), 0, "returned as its holder drops");
    }
}

/// One read of a [`Counting`] source, counted live until dropped.
struct Live(Bytes, Arc<std::sync::atomic::AtomicIsize>);

impl AsRef<[u8]> for Live {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.1.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// A file held in memory, counting the reads of it still held anywhere and
/// the most held at once since [`watch`](Self::watch), and stating that each
/// of its workers holds a mebibyte, so a ledger carved for it credits a park.
struct Counting {
    file: Bytes,
    live: Arc<std::sync::atomic::AtomicIsize>,
    peak: std::sync::atomic::AtomicIsize,
}

impl Counting {
    fn of(file: &[u8]) -> Self {
        let peak = std::sync::atomic::AtomicIsize::new(0);
        Self { file: Bytes::copy_from_slice(file), live: Arc::default(), peak }
    }

    fn live(&self) -> isize {
        self.live.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Count the most reads held at once from now on, those held now first.
    fn watch(&self) {
        self.peak.store(self.live(), std::sync::atomic::Ordering::SeqCst);
    }

    /// The most reads held at once since [`watch`](Self::watch).
    fn peak(&self) -> isize {
        self.peak.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// `len` bytes at `offset`, counted live until dropped.
    fn counted(&self, offset: u64, len: usize) -> Bytes {
        let live = self.live.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        self.peak.fetch_max(live, std::sync::atomic::Ordering::SeqCst);
        let at = offset as usize;
        Bytes::from_owner(Live(self.file.slice(at..at + len), Arc::clone(&self.live)))
    }
}

/// A [`Counting`] file read synchronously, as a reader's job reads it
/// ([`ChunkedScanner::read_here`]).
impl BlockingRead for Counting {
    fn read_range(&self, offset: u64, len: usize) -> Result<Bytes> {
        Ok(self.counted(offset, len))
    }
    fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes> {
        let len = len.min(self.file.len().saturating_sub(offset as usize));
        Ok(self.counted(offset, len))
    }
    fn holding(self: Arc<Self>, _: &Arc<ParcelHold>) -> Arc<dyn BlockingRead> {
        self
    }
}

impl Ownerless for Counting {}

/// Its bytes', none of which moves.
impl pgdt_io::Identity for Counting {
    fn modified(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Option<std::time::SystemTime>>> + Send + '_>,
    > {
        Box::pin(async { Ok(None) })
    }
    fn stored_size(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<u64>> + Send + '_>> {
        let len = self.file.len() as u64;
        Box::pin(async move { Ok(len) })
    }
}

impl ByteRangeSource for Counting {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(async move { Ok(self.counted(offset, len)) })
    }
    fn extent(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Extent>> + Send + '_>> {
        let len = self.file.len() as u64;
        Box::pin(async move { Ok(Extent::Exact(len)) })
    }
    fn default_worker_memory(
        &self,
        _chunk: usize,
        _work: pgdt_io::RowWork,
    ) -> Option<pgdt_io::WorkerMemory> {
        Some(pgdt_io::WorkerMemory::per_worker(1 << 20))
    }
}

/// A ledger of no room for two of `source`'s workers: other scans drew its
/// room whole, so it admits the earliest line alone, under a floor refusing
/// none here, and a line alone past it parks the readers after it.
fn no_room(source: &dyn ByteRangeSource) -> pgdt_io::Ledger {
    use pgdt_io::{Allowance, Arrangement, ArrangementRequest};
    let allowance = Allowance::Stated(1 << 30);
    let request = ArrangementRequest::recommended(
        2,
        source.default_worker_memory(1 << 10, pgdt_io::RowWork::Replayed),
    );
    let drawn = Arrangement::resolve(&allowance, request).unwrap().ledger().capacity().unwrap();
    let ledger = Arrangement::resolve(&allowance, ArrangementRequest { drawn, ..request }).unwrap();
    let ledger = ledger.ledger().clone();
    assert_eq!(ledger.capacity(), Some(0));
    ledger
}

/// A file one line of which runs past [`WAIT_CHUNK`], and is drawn for.
fn long_line() -> Vec<u8> {
    let mut file = b"SET x = 1;\nCOPY public.t (a) FROM stdin;\n".to_vec();
    file.extend_from_slice("x".repeat(300).as_bytes());
    file.extend_from_slice(b"\n1\n\\.\n");
    file
}

/// A file whose rows each lie within a chunk.
fn short_lines() -> Vec<u8> {
    let mut file = b"SET x = 1;\nCOPY public.t (a) FROM stdin;\n".to_vec();
    (1..=20).for_each(|row| file.extend_from_slice(format!("{row}\n").as_bytes()));
    file.extend_from_slice(b"\\.\n");
    file
}

/// What the readers below read at a time.
const WAIT_CHUNK: usize = 16;

/// `file` read on `thread` by a read loop drawing on a ledger with no room, its
/// line past its chunk waiting while an earlier line holds: `waiting` is asked
/// as it does, and what it reads is what a loop drawing on no ledger reads.
async fn waits_on_a_draw(file: &[u8], thread: &ReaderThread<'_>, waiting: impl Fn()) {
    use pgdt_io::Admission;
    use std::future::Future;
    use std::task::{Context, Waker};

    let reference = drive(file, WAIT_CHUNK).events;
    let ledger = no_room(thread.source().source().as_ref());
    let (mut earlier, mut reader) = (ledger.holder(), ledger.holder());
    let mut cx = Context::from_waker(Waker::noop());
    let drawn =
        std::pin::pin!(earlier.draw(Position::in_file(0), NonZeroU64::MIN)).as_mut().poll(&mut cx);
    assert_eq!(drawn, Poll::Ready(Admission::Held), "the earliest line alone");

    let mut chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, options(WAIT_CHUNK));
    let (mut events, mut waited) = (Vec::new(), false);
    while !chunked.at_end() {
        let (read, mut bytes, absorbing) = read_drawing(chunked, thread).await;
        chunked = read;
        let drawing = Drawing::held(&mut reader);
        let mut next = Box::pin(chunked.draw_on(drawing, thread, &mut bytes, absorbing));
        match next.as_mut().poll(&mut cx) {
            Poll::Ready(drawn) => drawn.unwrap(),
            Poll::Pending => {
                assert!(!waited, "it waits behind the earlier line once");
                waiting();
                waited = true;
                earlier.release();
                next.as_mut().await.unwrap();
            }
        }
        drop(next);
        let mut chunk = chunked.feed(bytes, None);
        while let Some(event) = chunk.next_event().unwrap() {
            events.push(format!("{event:?}"));
        }
    }
    assert!(waited, "the reader waited behind the earlier line");
    assert_eq!(events, reference);
}

/// `file` read on `thread` by a read loop drawing on a ledger with no room,
/// reached where it stands by a line alone past it: it parks at its next read,
/// `while_parked` is asked as it does, the line is admitted once it has, and it
/// resumes as the line's draw is returned, reading what a loop drawing on no
/// ledger reads.
async fn parks(file: &[u8], thread: &ReaderThread<'_>, while_parked: impl Fn()) {
    use pgdt_io::Admission;
    use std::future::Future;
    use std::task::{Context, Waker};

    let reference = drive(file, WAIT_CHUNK).events;
    let ledger = no_room(thread.source().source().as_ref());
    let (mut line, mut reader) = (Some(ledger.holder()), ledger.holder());
    let mut cx = Context::from_waker(Waker::noop());

    let mut chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, options(WAIT_CHUNK));
    let (mut events, mut draw, mut parked) = (Vec::new(), None, false);
    while !chunked.at_end() {
        // Once the reader stands past the lines longer than its chunk, whose
        // draws it holds, a line before it, alone past the room, asks it to
        // park.
        if chunked.read_pos().offset() >= 4 * WAIT_CHUNK as u64
            && let Some(mut line) = line.take()
        {
            let mut waits =
                Box::pin(
                    async move { (line.draw(Position::in_file(0), NonZeroU64::MIN).await, line) },
                );
            assert!(waits.as_mut().poll(&mut cx).is_pending(), "the line waits on the park");
            draw = Some(waits);
        }
        let (read, mut bytes, absorbing) = read_drawing(chunked, thread).await;
        chunked = read;
        let drawing = Drawing::held(&mut reader).parking();
        let mut next = Box::pin(chunked.draw_on(drawing, thread, &mut bytes, absorbing));
        match next.as_mut().poll(&mut cx) {
            Poll::Ready(drawn) => drawn.unwrap(),
            Poll::Pending => {
                assert!(!parked, "it parks once");
                assert_eq!(ledger.parked(), 1, "it parks");
                while_parked();
                let mut waits = draw.take().expect("a line asked");
                let Poll::Ready((admitted, line)) = waits.as_mut().poll(&mut cx) else {
                    panic!("the park admits the line");
                };
                assert_eq!(admitted, Admission::Held);
                // Its draw returned, the reader resumes.
                drop(line);
                parked = true;
                next.as_mut().await.unwrap();
            }
        }
        drop(next);
        let mut chunk = chunked.feed(bytes, None);
        while let Some(event) = chunk.next_event().unwrap() {
            events.push(format!("{event:?}"));
        }
    }
    assert!(parked, "the reader parked");
    assert_eq!(ledger.parked(), 0);
    assert_eq!(events, reference);
}

/// **A reader waiting on a draw holds no read**: neither the chunk it drew for
/// nor the one before it (`docs/design/decisions.md`, "D5").
#[tokio::test]
async fn a_reader_waiting_on_a_draw_holds_no_read() {
    let file = long_line();
    let source = Arc::new(Counting::of(&file));
    let owned = OwnedSource::ownerless(Arc::clone(&source));
    let thread = ReaderThread::new(&owned, "a test's reader");
    let holds_none = || assert_eq!(source.live(), 0, "waiting, it holds no read");
    waits_on_a_draw(&file, &thread, holds_none).await;
}

/// **A reader asked to park holds no read while parked**: neither that it
/// stands at nor the one before it (`docs/design/decisions.md`, "D162", "D163").
#[tokio::test]
async fn a_parked_reader_holds_no_read() {
    let file = short_lines();
    let source = Arc::new(Counting::of(&file));
    let owned = OwnedSource::ownerless(Arc::clone(&source));
    let thread = ReaderThread::new(&owned, "a test's reader");
    parks(&file, &thread, || assert_eq!(source.live(), 0, "parked, it holds no read")).await;
}

/// `file` under gzip, one parcel of it, in a directory of its own.
fn zipped(file: &[u8]) -> (tempfile::TempDir, OwnedSource) {
    use std::io::Write;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(file).unwrap();
    let zipped = encoder.finish().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dump.sql.gz");
    std::fs::write(&path, &zipped).unwrap();
    let index = pgdt_io::internal::gzip_indexed_in_memory(&zipped, 1 << 20);
    let index = pgdt_io::CompressionIndex::Gzip(index);
    let source = pgdt_io::CompressedFileSource::with_index(&path, index).unwrap();
    (dir, OwnedSource::built(Arc::new(source)))
}

/// **A reader whose read holds the parcel it is in from one chunk to the next
/// holds none of it while it waits on a draw, or is parked**: it lets go of the
/// parcel with the chunk ([`ReaderThread::let_go`]), and holds it again from the
/// read after (`docs/design/decisions.md`, "D162", "D343").
#[tokio::test]
async fn a_reader_waiting_or_parked_holds_no_parcel() {
    for parking in [false, true] {
        let file = if parking { short_lines() } else { long_line() };
        let (_dir, owned) = zipped(&file);
        let thread = ReaderThread::holding(&owned, "a test's reader");
        thread.read_range(0, WAIT_CHUNK).await.unwrap();
        assert!(thread.holds(), "between two chunks it holds the parcel they are in");
        let holds_none = || assert!(!thread.holds(), "waiting, it holds no parcel: {parking}");
        match parking {
            true => parks(&file, &thread, holds_none).await,
            false => waits_on_a_draw(&file, &thread, holds_none).await,
        }
        assert!(thread.holds(), "it reads on out of the parcel");
    }
}

/// **A reader re-admitted at once after giving its line up holds one read at
/// a time** (`docs/design/decisions.md`, "D5"): on a ledger with no room, a
/// reader's job holding a line past its chunk is told to give it up by an
/// earlier line, which is admitted and done with before the runtime takes
/// the give-up up, so the reader's draw anew is admitted at once; it drops
/// its chunk before reading its line back, and reads what a loop drawing on
/// no ledger reads.
#[tokio::test]
async fn a_reader_re_admitted_at_once_after_giving_up_holds_one_read() {
    use pgdt_io::Admission;

    let mut file = b"SET x = 1;\nCOPY public.t (a) FROM stdin;\n".to_vec();
    file.extend_from_slice("x".repeat(300).as_bytes());
    file.extend_from_slice(b"\n1\n\\.\n");
    let chunk_size = 16;
    let reference = drive(&file, chunk_size).events;
    let source = Counting::of(&file);
    let ledger = no_room(&source);
    let mut reader = ledger.holder();
    let mut cx = Context::from_waker(Waker::noop());

    let mut chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, options(chunk_size));
    let source = Arc::new(source);
    let owned = OwnedSource::ownerless(Arc::clone(&source));
    let thread = ReaderThread::new(&owned, "a test's reader");
    let (read_back, mut bytes, absorbing) = read_drawing(chunked, &thread).await;
    chunked = read_back;
    chunked.draw_on(Drawing::held(&mut reader), &thread, &mut bytes, absorbing).await.unwrap();
    let (mut events, mut gave_up) = (Vec::new(), false);
    loop {
        let mut chunk = chunked.feed(bytes, None);
        while let Some(event) = chunk.next_event().unwrap() {
            events.push(format!("{event:?}"));
        }
        if chunked.at_end() {
            break;
        }
        // Once the reader holds its line, an earlier one asks for room.
        let mut asking = (!gave_up && reader.held() > 0).then(|| {
            let mut asker = ledger.holder();
            let mut draw = Box::pin(async move {
                (asker.draw(Position::in_file(0), NonZeroU64::MIN).await, asker)
            });
            assert!(draw.as_mut().poll(&mut cx).is_pending(), "the reader holds the room");
            draw
        });
        let mut alone = Alone(chunked);
        ChunkedScanner::read_here(&mut alone, Some(source.as_ref()), true);
        chunked = alone.0;
        if let Some(drawn) = chunked.draw_here(Drawing::held(&mut reader)) {
            assert!(asking.is_none(), "the job meets no draw an earlier line asked of");
            bytes = drawn;
            continue;
        }
        // The job was told to give its line up; the earlier line is admitted
        // and done with before the runtime takes the give-up up.
        let Poll::Ready((admitted, asker)) = asking.take().expect("asked").as_mut().poll(&mut cx)
        else {
            panic!("the earlier line is admitted once the reader gives its own up");
        };
        assert_eq!(admitted, Admission::Held);
        drop(asker);
        gave_up = true;
        let (read_back, mut next, absorbing) = read_drawing(chunked, &thread).await;
        chunked = read_back;
        source.watch();
        let drawing = Drawing::held(&mut reader);
        let mut drawing = Box::pin(chunked.draw_on(drawing, &thread, &mut next, absorbing));
        let Poll::Ready(drawn) = drawing.as_mut().poll(&mut cx) else {
            panic!("the line alone is admitted anew at once");
        };
        drop(drawing);
        drawn.unwrap();
        assert!(reader.held() > 0, "the reader holds its line again");
        assert_eq!(source.peak(), 1, "it reads its line back holding no chunk");
        bytes = next;
    }
    assert!(gave_up, "the reader gave its line up");
    assert_eq!(events, reference);
}

/// A file held in memory, read synchronously: what a reader's job reads its
/// next chunk through ([`ChunkedScanner::read_here`]).
struct MemRead(Bytes);

impl BlockingRead for MemRead {
    fn read_range(&self, offset: u64, len: usize) -> Result<Bytes> {
        Ok(self.0.slice(offset as usize..offset as usize + len))
    }
    fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes> {
        let at = (offset as usize).min(self.0.len());
        Ok(self.0.slice(at..(at + len).min(self.0.len())))
    }
    fn holding(self: Arc<Self>, _: &Arc<ParcelHold>) -> Arc<dyn BlockingRead> {
        self
    }
}

/// **A job runs on across each chunk whose draw waits on nothing, and hands
/// a draw that waits to the runtime still waiting under its key**
/// (`docs/design/decisions.md`, "D281"): on a ledger with no room, an
/// earlier line holding, a read loop's job draws for each chunk it reads
/// where it read it ([`ChunkedScanner::draw_here`]), meeting every draw of a
/// line within its chunk; the first draw for a line past it is pending
/// there, so the job ends with the line waiting at its start, and the
/// runtime's draw ([`ChunkedScanner::draw_on`]) polls that same draw on until
/// the earlier line is done; from then on, the line alone, every draw is met
/// in the job — its events those of a loop drawing on no ledger.
#[tokio::test]
async fn a_job_draws_where_nothing_waits_and_hands_on_a_draw_that_waits() {
    use pgdt_io::{Admission, Allowance, Arrangement, ArrangementRequest};

    let mut file = b"SET x = 1;\nCOPY public.t (a) FROM stdin;\n".to_vec();
    let line = file.len() as u64;
    file.extend_from_slice("y".repeat(600).as_bytes());
    file.extend_from_slice(b"\n1\n2\n3\n\\.\nSELECT 1;\n");
    let chunk_size = 64;
    let reference = drive(&file, chunk_size).events;
    let source = InMemory::of(&file);
    let read = MemRead(Bytes::from(file.clone()));
    // A ledger of no room, which admits the earliest line alone.
    let (allowance, request) =
        (Allowance::Stated(1 << 30), ArrangementRequest::recommended(1, None));
    let drawn = Arrangement::resolve(&allowance, request).unwrap().ledger().capacity().unwrap();
    let ledger = Arrangement::resolve(&allowance, ArrangementRequest { drawn, ..request }).unwrap();
    let ledger = ledger.ledger().clone();
    let (mut earlier, mut reader) = (ledger.holder(), ledger.holder());
    let mut cx = Context::from_waker(Waker::noop());
    let held =
        std::pin::pin!(earlier.draw(Position::in_file(0), NonZeroU64::MIN)).as_mut().poll(&mut cx);
    assert_eq!(held, Poll::Ready(Admission::Held), "the earliest line alone");

    let mut chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, options(chunk_size));
    let source = Arc::new(source);
    let owned = OwnedSource::ownerless(Arc::clone(&source));
    let thread = ReaderThread::new(&owned, "a test's reader");
    let (mut read_back, mut bytes, absorbing) = read_drawing(chunked, &thread).await;
    read_back.draw_on(Drawing::held(&mut reader), &thread, &mut bytes, absorbing).await.unwrap();
    chunked = read_back;
    let (mut events, mut met, mut ended) = (Vec::new(), 0, 0);
    loop {
        let mut chunk = chunked.feed(bytes, None);
        while let Some(event) = chunk.next_event().unwrap() {
            events.push(format!("{event:?}"));
        }
        if chunked.at_end() {
            break;
        }
        // The job its events ran out in reads the next chunk and draws for it.
        let mut alone = Alone(chunked);
        ChunkedScanner::read_here(&mut alone, Some(&read), true);
        chunked = alone.0;
        if let Some(drawn) = chunked.draw_here(Drawing::held(&mut reader)) {
            met += 1;
            bytes = drawn;
            continue;
        }
        ended += 1;
        assert_eq!(
            ledger.waiting(),
            [Position::in_file(line)],
            "the job ends with its line waiting at its start"
        );
        // The runtime takes the chunk and the draw up where the job left them.
        let (read_back, mut next, absorbing) = read_drawing(chunked, &thread).await;
        chunked = read_back;
        let drawing = Drawing::held(&mut reader);
        let mut drawing = Box::pin(chunked.draw_on(drawing, &thread, &mut next, absorbing));
        assert!(drawing.as_mut().poll(&mut cx).is_pending(), "it waits on the earlier line");
        assert_eq!(
            ledger.waiting(),
            [Position::in_file(line)],
            "the same line waits on the runtime"
        );
        earlier.release();
        let Poll::Ready(drawn) = drawing.as_mut().poll(&mut cx) else {
            panic!("the line alone is admitted once the earlier one is done");
        };
        drop(drawing);
        drawn.unwrap();
        bytes = next;
    }
    assert_eq!(ended, 1, "the job ends once, at the line's first draw past its chunk");
    assert!(met > 4, "{met} chunks drawn for in their job");
    assert!(ledger.waiting().is_empty());
    assert_eq!(events, reference);
}
