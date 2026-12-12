use std::error::Error as _;
use std::io::ErrorKind;

use super::*;

/// **An error carried in an `io::Error` comes back as itself**: an
/// [`Error::File`] keeps its path and its cause's kind across the trip, and an
/// [`Error::Io`] is the `io::Error` it held, so a read behind an `io::Result`
/// trait loses nothing a reader names.
#[test]
fn an_error_carried_in_an_io_error_comes_back_as_itself() {
    let cause = std::io::Error::from_raw_os_error(5);
    let carried = Error::file("read the dump at", "/data/dump.sql.xz", cause).into_io();
    assert_eq!(carried.kind(), std::io::Error::from_raw_os_error(5).kind());
    let message = carried.to_string();
    assert!(message.starts_with("cannot read the dump at /data/dump.sql.xz: "), "{message}");
    match Error::from(carried) {
        Error::File { doing, path, cause } => {
            assert_eq!(doing, "read the dump at");
            assert_eq!(path, Path::new("/data/dump.sql.xz"));
            assert_eq!(cause.raw_os_error(), Some(5));
        }
        other => panic!("not handed back as itself: {other:?}"),
    }

    let io = Error::Io(std::io::Error::new(ErrorKind::UnexpectedEof, "short")).into_io();
    assert_eq!(io.kind(), ErrorKind::UnexpectedEof);
    assert!(io.get_ref().is_some_and(|payload| !payload.is::<Error>()));
    assert!(matches!(Error::from(io), Error::Io(e) if e.kind() == ErrorKind::UnexpectedEof));
}

/// An `io::Error` carrying anything else stays [`Error::Io`], its payload
/// and its message untouched.
#[test]
fn an_io_error_carrying_another_payload_stays_io() {
    let error = Error::from(std::io::Error::other("not ours"));
    assert!(matches!(&error, Error::Io(e) if e.to_string() == "not ours"));
    assert!(error.source().is_none(), "the message is displayed, not chained");
}

/// **No variant carrying a cause chains it, and each displays it** — the
/// rule `Io` and `File` hold, held by the four carrying a dependency's error
/// too — so a reporter walking the chain prints the cause's message once.
#[test]
fn a_cause_is_displayed_and_never_chained() {
    let cause = || std::io::Error::other("the cause's own message");
    for error in [
        Error::Io(cause()),
        Error::file("read the dump at", "/data/dump.sql.gz", cause()),
        Error::join(cause()),
        Error::arrow(cause()),
        Error::codec("gzip", cause()),
        Error::cache_encode(cause()),
    ] {
        assert!(error.to_string().ends_with("the cause's own message"), "{error}");
        assert!(error.source().is_none(), "chained: {error:?}");
    }
    let codec = Error::codec("gzip", cause());
    assert!(codec.codec_cause::<std::io::Error>().is_some(), "reached through its field");
}

/// **An insufficient-memory refusal reads as one**, in binary units: a
/// line apart from a run's rows and a decode, the run's by its statements' table, the
/// allowance by where it came from, and ending in the least that reads it,
/// rounded up — half of what is available doubled back to what the machine
/// must have (`docs/design/decisions.md`, "D211").
#[test]
fn an_insufficient_memory_refusal_reads_as_one() {
    let refused = |holding, from, beside, least| Error::LineOutgrowsMemory {
        offset: Position::in_file(576),
        needs: 2 << 20,
        holds: 0,
        beside,
        allowance: 512 << 20,
        holding,
        from,
        least,
    };
    // A byte past 1.2 GiB, rounded up.
    let line = refused(Holding::Line, AllowanceFrom::Stated, 0, Some(1_288_490_189));
    assert_eq!(
        line.to_string(),
        "not enough memory to read the line at offset 576: it takes 2 MiB, and the 512 MiB \
         allowance stated leaves one reader 0 B — this workload needs at least 1.3 GiB \
         available, stated as its allowance"
    );
    let rows = Holding::Rows { table: Some("public.t".into()) };
    let run = refused(rows, AllowanceFrom::Limit, 335_544_320, Some(900 << 20));
    assert_eq!(
        run.to_string(),
        "not enough memory to read the `INSERT INTO public.t` statements from offset 576: the \
         rows they write take 2 MiB of each reader reading them, and the 512 MiB memory limit \
         found leaves one reader 0 B once the 320 MiB kept for statistics, other reads and the \
         allocator is set aside; a dump written with `--inserts` needs more memory than its \
         `COPY` form — this workload needs at least 900 MiB available, as the memory limit it \
         runs under"
    );
    let half =
        refused(Holding::Rows { table: None }, AllowanceFrom::HalfAvailable, 0, Some(1 << 30));
    let said = half.to_string();
    assert!(said.contains("the `INSERT` statements from offset 576"), "{said}");
    assert!(said.contains("the 512 MiB allowance, half of what the machine has available,"));
    assert!(said.ends_with(
        "needs at least 2 GiB available on the machine, half of it taken as its allowance"
    ));
    let unknown = refused(Holding::Line, AllowanceFrom::Setting, 0, None);
    assert!(unknown.to_string().ends_with(" — read it under a larger allowance"));
    let decode = refused(Holding::Decoder, AllowanceFrom::Stated, 0, Some(1 << 30));
    assert_eq!(
        decode.to_string(),
        "not enough memory to decode this compressed input: one decode of it takes 2 MiB, \
         whatever the allowance, and the 512 MiB allowance stated leaves one reader 0 B — this \
         workload needs at least 1 GiB available, stated as its allowance"
    );
}

/// **An error in an archive names the entry its offset counts in**, wherever
/// its sentence puts an offset, so one variant reads alike over a plain dump
/// and over an archive.
#[test]
fn an_error_in_an_archive_names_its_entry() {
    let entry = |dump_id, table: &str| {
        let (kind, table) = ("TABLE DATA".into(), Some(table.into()));
        std::sync::Arc::new(crate::EntryName { place: dump_id, dump_id, kind, table })
    };
    let start = Position::in_entry(entry(3456, "public.big"), 0);
    let refused = Error::FieldDecode {
        table: "public.big".into(),
        column: "n".into(),
        line_offset: start.at(93),
        declared_type: "integer".into(),
        value: "x".into(),
    };
    let said = refused.to_string();
    assert!(
        said.contains("the line at offset 93 of entry 3456 (TABLE DATA public.big) holds `x`"),
        "{said}"
    );
    let other = Position::in_entry(entry(3457, "public.other"), 0);
    let through = Error::PartitionThroughRoot {
        table: "public.part".into(),
        root: "public.big".into(),
        header_offsets: vec![start, other],
        inheritance_only: false,
    };
    let said = through.to_string();
    assert!(
        said.contains(
            "in the blocks at offsets 0 of entry 3456 (TABLE DATA public.big), 0 of entry 3457 \
             (TABLE DATA public.other), and"
        ),
        "{said}"
    );
}

/// **A run's refusal its reader knew no table of takes the run's**, and any
/// other refusal is left as it was.
#[test]
fn a_run_s_refusal_takes_its_table() {
    let refused = |holding| Error::LineOutgrowsMemory {
        offset: Position::in_file(0),
        needs: 1,
        holds: 0,
        beside: 0,
        allowance: 1,
        holding,
        from: AllowanceFrom::Stated,
        least: None,
    };
    let named = refused(Holding::Rows { table: None }).in_run_of(|| Some("public.t".into()));
    let rows = Holding::Rows { table: Some("public.t".into()) };
    assert!(matches!(named, Error::LineOutgrowsMemory { holding, .. } if holding == rows));
    let line = refused(Holding::Line).in_run_of(|| Some("public.t".into()));
    assert!(matches!(line, Error::LineOutgrowsMemory { holding: Holding::Line, .. }));
}

/// **No variant widens every `Result` this crate's**: each read loop moves
/// one a row, and the widest variants box a text to stay within this.
#[test]
fn an_error_stays_as_small_as_its_widest_boxed_variant() {
    assert!(size_of::<Error>() <= 120, "{} bytes", size_of::<Error>());
}
