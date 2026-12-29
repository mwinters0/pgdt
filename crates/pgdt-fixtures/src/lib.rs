//! The fixture vocabulary every crate's tests speak: where the fixtures are,
//! the sweep's enumerator, the sandboxes, the multi-database concatenation,
//! the fields PostgreSQL refuses, a fixture mapped beside its cache, the
//! server's answers beside a dump, the pool an every-fixture test runs its
//! fixtures on, and the hand-written dumps: `edge_cases.sql` and the `INSERT`
//! dumps under `inserts/`.
//!
//! Each `tests/*.rs` file is its own crate, so without one shared home every
//! file that needs a fixture path carries its own copy of one — and copies of
//! a path helper drift silently, since nothing compares them. This is that
//! home: a member only tests depend on, each as a dev-dependency, depending on
//! no member but behind `mapping`, so every crate's tests reach it with the
//! graph one-way (`docs/design/decisions.md`, "D68").
//!
//! Everything here is a *path* or an *expectation*, but for archives written
//! again (`reframed.rs`, and here as a person would with `tar` or `gzip`), the pool a test's fixtures run on (`pool.rs`), a file
//! whose end is not known until a read meets it (`open_extent.rs`), a cache's
//! file removed, and the calls into the library behind `mapping`: an archive of
//! many entries, a fixture copied out of the tree and mapped
//! beside its cache, which every test reading a map starts from and which
//! differs per test only in the request it states, that cache with its
//! statistics stripped or its blocks marked unread, the arrangements a pass
//! stating a worker count, or a ledger's floor, reads under, and the eager pass the mapping pass
//! is held to — a whole file mapped serially, and one block back-filled
//! outside any pass. Anything else that drives
//! the library — a `collect`, a `drain`, a `census_of` — stays in the file
//! whose subject it is: those differ per test file in ways that matter, and
//! merging them here would be the second mistake this crate exists to undo.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

/// The **hand-written** dump beside this crate's manifest — not a `pg_dump`
/// product and not part of the generated tree. It is the fixture for
/// structural edge cases no real dump reliably contains (a `COPY`-like phrase
/// inside a value, a header-less block, an embedded `\.`), which is why it is
/// written by hand and checked in.
///
/// Its generated namesake is [`edge_cases_fixture`], which is real `pg_dump`
/// output for the `edge_cases` schema. The two are unrelated files.
pub fn edge_cases() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("edge_cases.sql")
}

/// The **hand-written** `INSERT` dumps under `inserts/` beside this crate's
/// manifest, each `pg_dump --inserts` output edited by hand where its header
/// says, holding the forms no generated set writes ([`inserts`]).
pub const HAND_WRITTEN_INSERTS: [&str; 5] = [
    "ceiling",
    "column-inserts-generated",
    "data-only",
    "refused",
    "standard-conforming-strings-off",
];

/// One of the [`HAND_WRITTEN_INSERTS`], and its `COPY` reference: the
/// server's own `COPY` dump of a restore of it.
pub fn inserts(name: &str) -> (PathBuf, PathBuf) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("inserts");
    (dir.join(format!("{name}.sql")), dir.join(format!("{name}.copy.sql")))
}

/// The root of the generated fixture tree, laid out as
/// `fixtures/<version>/<schema>/<flag-set>.sql`, or `<flag-set>.sql.gz`,
/// `<flag-set>.sql.lz4` or `<flag-set>.sql.zst` for a flag set that
/// compresses ([`gzip_fixture`], [`lz4_fixture`], [`zstd_fixture`]), or
/// for an archive `<flag-set>.dump`, `<flag-set>.tar` or the directory
/// `<flag-set>.dir`, by its format, `pg_restore`'s listing of it beside it as
/// `<flag-set>.list`.
pub fn fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// One generated fixture, addressed the way the tree is laid out. Most schemas
/// get a shorthand below; reach for this one only when the schema is itself a
/// variable.
pub fn fixture(version: u32, schema: &str, flag_set: &str) -> PathBuf {
    fixtures_root().join(version.to_string()).join(schema).join(format!("{flag_set}.sql"))
}

/// One generated fixture a flag set passing `--compress` wrote: the plain dump
/// compressed whole, as `pg_dump` writes it. [`all_fixtures`] does not list
/// it, being gzip rather than a dump's text.
pub fn gzip_fixture(version: u32, schema: &str, flag_set: &str) -> PathBuf {
    fixtures_root().join(version.to_string()).join(schema).join(format!("{flag_set}.sql.gz"))
}

/// One generated fixture a flag set passing `--compress=lz4` wrote, at one of
/// [`COMPRESS_METHOD_VERSIONS`]: the plain dump compressed whole, as
/// `pg_dump` writes it. [`all_fixtures`] does not list it, being lz4 rather
/// than a dump's text.
pub fn lz4_fixture(version: u32, schema: &str, flag_set: &str) -> PathBuf {
    fixtures_root().join(version.to_string()).join(schema).join(format!("{flag_set}.sql.lz4"))
}

/// One generated fixture a flag set passing `--compress=zstd` wrote, at one
/// of [`COMPRESS_METHOD_VERSIONS`]: the plain dump compressed whole, as
/// `pg_dump` writes it. [`all_fixtures`] does not list it, being zstd rather
/// than a dump's text.
pub fn zstd_fixture(version: u32, schema: &str, flag_set: &str) -> PathBuf {
    fixtures_root().join(version.to_string()).join(schema).join(format!("{flag_set}.sql.zst"))
}

/// Real `pg_dump` output for the `edge_cases` schema — as distinct from the
/// hand-written [`edge_cases`].
pub fn edge_cases_fixture(version: u32, flag_set: &str) -> PathBuf {
    fixture(version, "edge_cases", flag_set)
}

/// Real `pg_dump` output for the `types` schema: the column-per-type fixture
/// the resolution and decode tests read.
pub fn types_fixture(version: u32, flag_set: &str) -> PathBuf {
    fixture(version, "types", flag_set)
}

/// Real `pg_dump` output for the `objects` schema: the DDL-object inventory
/// fixture, including large objects and dollar-quoted function bodies.
pub fn objects_fixture(version: u32, flag_set: &str) -> PathBuf {
    fixture(version, "objects", flag_set)
}

/// Real `pg_dump` output for the `partitions` schema: a partitioned table,
/// whose data arrives as one `COPY` block per partition (I2).
pub fn partitions_fixture(version: u32, flag_set: &str) -> PathBuf {
    fixture(version, "partitions", flag_set)
}

/// Real `pg_dump` output for the `inheritance` schema: tables read with
/// their descendants, `INHERITS` children and partitions both, with the
/// server's answers beside each dump ([`answers`]).
pub fn inheritance_fixture(version: u32, flag_set: &str) -> PathBuf {
    fixture(version, "inheritance", flag_set)
}

/// Real `pg_dump` output for the `timescaledb` schema, written against a
/// TimescaleDB server at the pin keyed by `version`
/// (`scripts/generate_fixtures.py`'s `TIMESCALEDB_PINS`), with the server's
/// answers beside each dump ([`answers`]).
pub fn timescaledb_fixture(version: u32, flag_set: &str) -> PathBuf {
    fixture(version, "timescaledb", flag_set)
}

/// Real `pg_dump` output for the `statistics` schema: the column shapes
/// per-row-group statistics are gathered from, and a value longer than a read
/// chunk.
pub fn statistics_fixture(version: u32, flag_set: &str) -> PathBuf {
    fixture(version, "statistics", flag_set)
}

/// Every major we generate fixtures for. The properties these versions are
/// swept for are ones the dump format holds identically across all of them
/// (I25 for the array literal shape, say) — running the same assertions on
/// each is what says so.
pub const VERSIONS: [u32; 7] = [13, 14, 15, 16, 17, 18, 19];

/// The newest of [`VERSIONS`].
pub const NEWEST_VERSION: u32 = VERSIONS[VERSIONS.len() - 1];

/// The oldest of [`VERSIONS`], the newest, and one between: what a test
/// reading some majors for them all reads.
pub const SAMPLED_VERSIONS: [u32; 3] = [VERSIONS[0], 16, NEWEST_VERSION];

/// The majors of [`VERSIONS`] whose `pg_dump --compress` names a method other
/// than gzip, lz4 and zstd arriving in 16: those an [`lz4_fixture`] and a
/// [`zstd_fixture`] are generated at.
pub const COMPRESS_METHOD_VERSIONS: [u32; 4] = [16, 17, 18, NEWEST_VERSION];

/// The flag sets writing a table's data as `INSERT` statements, which every
/// generated schema runs, TimescaleDB's at some of its pins
/// (`scripts/generate_fixtures.py`'s `INSERT_FLAG_SETS`, `INSERT_PINS`), the same schema's `default` its `COPY` reference.
/// Such a file holds no `COPY` block, so a test of what a block holds passes
/// it by ([`holds_inserts`]).
pub const INSERT_FLAG_SETS: [&str; 4] =
    ["inserts", "column-inserts", "rows-per-insert", "on-conflict-do-nothing"];

/// Whether `path` is a generated fixture one of [`INSERT_FLAG_SETS`] wrote.
/// Not whether it holds a run: `emitters/dumpall-data-only` and
/// `objects/omit` write `INSERT` runs at every major, which only the map says.
pub fn holds_inserts(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "sql")
        && path.file_stem().is_some_and(|s| INSERT_FLAG_SETS.iter().any(|set| s == *set))
}

/// Every plain, uncompressed `pg_dump` output file the fixture generator
/// produced, across
/// every routine version and schema — read off the tree rather
/// than listed, so a new schema or flag set is swept the moment the generator
/// writes it. Includes the degenerate shapes the design doc calls out by
/// name: `data-only`, `schema-only`, `inserts`/`column-inserts` (no `COPY`
/// blocks at all), and `dumpall` (concatenated, multi-`\connect`). In path
/// order, so a sweep's failures read the same on every filesystem.
pub fn all_fixtures() -> Vec<PathBuf> {
    let root = fixtures_root();
    let mut out = Vec::new();
    for version in std::fs::read_dir(&root).unwrap() {
        let version = version.unwrap().path();
        if !version.is_dir() {
            continue;
        }
        for schema in std::fs::read_dir(&version).unwrap() {
            let schema = schema.unwrap().path();
            if !schema.is_dir() {
                continue;
            }
            for entry in std::fs::read_dir(&schema).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().is_some_and(|e| e == "sql") {
                    out.push(path);
                }
            }
        }
    }
    assert!(!out.is_empty(), "fixture discovery found nothing — did the tree move?");
    out.sort();
    out
}

/// One generated archive: `flag_set` written `--format=custom`, and
/// `pg_restore --list --verbose`'s listing of it. Neither is in
/// [`all_fixtures`], which lists dumps' text.
pub fn archive_fixture(version: u32, schema: &str, flag_set: &str) -> (PathBuf, PathBuf) {
    let dir = fixtures_root().join(version.to_string()).join(schema);
    (dir.join(format!("{flag_set}.dump")), dir.join(format!("{flag_set}.list")))
}

/// One generated directory archive, `flag_set` written `--format=directory`.
pub fn directory_fixture(version: u32, schema: &str, flag_set: &str) -> PathBuf {
    fixtures_root().join(version.to_string()).join(schema).join(format!("{flag_set}.dir"))
}

/// Every generated `--format=custom` archive, in path order, each beside the listing of it and
/// the plain dump of the same load answering as it does: the set of its own
/// name where the archive states what is dumped, `default` where it states
/// how — but for the database's name and collation, which an archive always
/// states and of plain dumps `create` alone does.
pub fn all_archives() -> Vec<(PathBuf, PathBuf, PathBuf)> {
    archives_in("dump")
}

/// Every generated `--format=directory` archive, each the directory its files
/// are in, beside what [`all_archives`] puts beside its own.
pub fn all_directories() -> Vec<(PathBuf, PathBuf, PathBuf)> {
    archives_in("dir")
}

/// Every generated `--format=tar` archive, beside what [`all_archives`] puts
/// beside its own.
pub fn all_tars() -> Vec<(PathBuf, PathBuf, PathBuf)> {
    archives_in("tar")
}

/// One generated tar archive, `flag_set` written `--format=tar`.
pub fn tar_fixture(version: u32, schema: &str, flag_set: &str) -> PathBuf {
    fixtures_root().join(version.to_string()).join(schema).join(format!("{flag_set}.tar"))
}

/// [`all_archives`] of the format whose fixtures' extension is `extension`.
fn archives_in(extension: &str) -> Vec<(PathBuf, PathBuf, PathBuf)> {
    let mut schemas: Vec<PathBuf> =
        all_fixtures().into_iter().filter_map(|f| f.parent().map(Path::to_path_buf)).collect();
    schemas.dedup();
    let mut out = Vec::new();
    for schema in schemas {
        for entry in std::fs::read_dir(&schema).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != extension) {
                continue;
            }
            let flag_set = path.file_stem().unwrap().to_str().unwrap();
            let twin = match flag_set {
                "custom-inserts" | "directory-inserts" | "tar-inserts" => "inserts",
                "custom-data-only" => "data-only",
                "custom-schema-only" => "schema-only",
                _ => "default",
            };
            let twin = schema.join(format!("{twin}.sql"));
            out.push((path.clone(), path.with_extension("list"), twin));
        }
    }
    assert!(!out.is_empty(), "no `.{extension}` among the fixtures");
    out.sort();
    out
}

mod answers;
#[cfg(feature = "mapping")]
mod eager;
#[cfg(feature = "mapping")]
mod open_extent;
#[cfg(feature = "mapping")]
mod parsed;
mod pool;
mod reframed;
mod refused;
#[cfg(feature = "mapping")]
mod widened;
pub use answers::{Answer, Answers, Reading, answers, answers_path};
#[cfg(feature = "mapping")]
pub use eager::{Oracle, backfill_block, build_index, build_map};
#[cfg(feature = "mapping")]
pub use open_extent::OpenUntilEnd;
#[cfg(feature = "mapping")]
pub use parsed::{arranged, arranged_as, floored, parsed_copy, ungathered, unread};
pub use pool::{fixture_seed, per_fixture, per_fixture_sync};
pub use reframed::{
    EntryMethod, last_stored_byte, recompressed_archive, unplaced_archive, with_stream,
};
pub use refused::{REFUSED_FIELDS, RefusedField, refused_field};
#[cfg(feature = "mapping")]
pub use refused::{past_refused, sweep_request};
#[cfg(feature = "mapping")]
pub use widened::{WIDE_TABLE, WideRows, WideStored, wide_archive};

/// Remove the cache at `cache`, the map beside it while no parse has finished
/// among it, where there is either: one left alone is refused.
pub fn remove_cache(cache: &Path) {
    let mut head = cache.as_os_str().to_owned();
    head.push(".head");
    for file in [cache, Path::new(&head)] {
        match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => panic!("{}: {e}", file.display()),
            _ => {}
        }
    }
}

/// A private copy of `source` in a fresh tempdir, named `name`, so a test can
/// freely read and write a colocated `.pgdt` cache beside it without touching
/// the checked-in fixture. The `TempDir` is returned because dropping it
/// deletes the copy.
pub fn sandboxed(source: &Path, name: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join(name);
    std::fs::copy(source, &dump).unwrap();
    (dir, dump)
}

/// [`sandboxed`] for a directory: each file in `source` copied into one named
/// `name`.
pub fn sandboxed_directory(source: &Path, name: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join(name);
    std::fs::create_dir(&copy).unwrap();
    for file in std::fs::read_dir(source).unwrap() {
        let file = file.unwrap();
        std::fs::copy(file.path(), copy.join(file.file_name())).unwrap();
    }
    (dir, copy)
}

/// **The tar at `tar` extracted** into a directory of its own, each member a
/// file, as `tar xf` would leave it: the directory archive a person is told to
/// make of a tar its reader refuses.
pub fn extracted_tar(tar: &Path) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let directory = dir.path().join("extracted.dir");
    std::fs::create_dir(&directory).unwrap();
    for (name, data) in tar_members(&std::fs::read(tar).unwrap()) {
        std::fs::write(directory.join(name), data).unwrap();
    }
    (dir, directory)
}

/// **Each member of the tar `bytes`**, its name and its data, in order, to
/// the first block of zeros.
pub fn tar_members(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let field = |header: &[u8]| {
        let end = header.iter().position(|b| *b == 0).unwrap_or(header.len());
        String::from_utf8(header[..end].to_vec()).unwrap()
    };
    let (mut at, mut members) = (0, Vec::new());
    while bytes[at] != 0 {
        let header = &bytes[at..at + 512];
        let size = usize::from_str_radix(field(&header[124..136]).trim(), 8).unwrap();
        members.push((field(&header[..100]), bytes[at + 512..at + 512 + size].to_vec()));
        at += 512 + size.next_multiple_of(512);
    }
    members
}

/// **A tar of `members` as somebody makes one again**, each a ustar header,
/// its data and its padding, `ended` with the two blocks of zeros `pg_dump`
/// ends one with.
pub fn tar_of(members: &[(String, Vec<u8>)], ended: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, data) in members {
        let mut header = [0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[100..108].copy_from_slice(b"0000600\0");
        header[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
        header[156] = b'0';
        header[257..265].copy_from_slice(b"ustar\x0000");
        header[148..156].fill(b' ');
        let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        out.extend(header);
        out.extend(data);
        out.resize(out.len().next_multiple_of(512), 0);
    }
    if ended {
        out.extend([0; 1024]);
    }
    out
}

/// [`sandboxed_directory`], each file under gzip, lz4 or zstd written
/// decompressed by hand under its name without the suffix, as a person would
/// decompress it, the compressed one gone.
pub fn decompressed_directory(source: &Path, name: &str) -> (tempfile::TempDir, PathBuf) {
    use std::io::Read;
    let (dir, copy) = sandboxed_directory(source, name);
    for file in std::fs::read_dir(&copy).unwrap() {
        let path = file.unwrap().path();
        let compressed = std::fs::read(&path).unwrap();
        let mut plain = Vec::new();
        match path.extension().and_then(|e| e.to_str()) {
            Some("gz") => {
                flate2::read::MultiGzDecoder::new(&compressed[..]).read_to_end(&mut plain).map(drop)
            }
            Some("lz4") => lz4_flex::frame::FrameDecoder::new(&compressed[..])
                .read_to_end(&mut plain)
                .map(drop),
            Some("zst") => zstd::stream::decode_all(&compressed[..]).map(|read| plain = read),
            _ => continue,
        }
        .unwrap();
        std::fs::write(path.with_extension(""), plain).unwrap();
        std::fs::remove_file(path).unwrap();
    }
    (dir, copy)
}

/// [`sandboxed_directory`], each file under none of gzip, lz4 and zstd
/// compressed by hand under `suffix`'s, `.gz`, `.lz4` or `.zst`, the bare one
/// gone: what `gzip mydb.dir/*` and its like leave, `toc.dat` and the
/// listings of large objects among them, each one gzip member, lz4 frame or
/// zstd frame ([`compressed_as`]).
pub fn compressed_directory(
    source: &Path,
    name: &str,
    suffix: &str,
) -> (tempfile::TempDir, PathBuf) {
    let (dir, copy) = sandboxed_directory(source, name);
    for file in std::fs::read_dir(&copy).unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_some_and(|e| ["gz", "lz4", "zst"].iter().any(|c| e == *c)) {
            continue;
        }
        let compressed = compressed_as(&std::fs::read(&path).unwrap(), suffix);
        let mut named = path.clone().into_os_string();
        named.push(suffix);
        std::fs::write(named, compressed).unwrap();
        std::fs::remove_file(path).unwrap();
    }
    (dir, copy)
}

/// The whole-file compressions [`compressed_as`] writes, by their suffix.
pub const WHOLE_FILE_SUFFIXES: [&str; 4] = [".gz", ".xz", ".zst", ".lz4"];

/// **`plain` compressed whole under `suffix`'s**, `.gz`, `.lz4`, `.zst` or
/// `.xz`: one gzip member, lz4 frame or zstd frame at the level the tool of its
/// name writes by default, their headers the encoders' own; and `.xz` in
/// blocks of 4 KiB, so that a file of a
/// few of them is read a block at a time. `.xz` is `xz`'s own, which must be
/// on the path. `.lz4` and `.zst` state no content checksum and `.zst` no
/// content size, where the tools write them, so nothing read through this meets
/// one.
pub fn compressed_as(plain: &[u8], suffix: &str) -> Vec<u8> {
    use std::io::Write;
    match suffix {
        ".gz" => {
            let level = flate2::Compression::default();
            let mut encoder = flate2::write::GzEncoder::new(Vec::new(), level);
            encoder.write_all(plain).unwrap();
            encoder.finish().unwrap()
        }
        ".lz4" => {
            let mut encoder = lz4_flex::frame::FrameEncoder::new(Vec::new());
            encoder.write_all(plain).unwrap();
            encoder.finish().unwrap()
        }
        ".zst" => zstd::stream::encode_all(plain, 3).unwrap(),
        ".xz" => {
            let mut xz = std::process::Command::new("xz")
                .args(["--block-size=4096", "-c"])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .expect("`xz` is not runnable, so this fixture cannot be built; install it.");
            let mut stdin = xz.stdin.take().unwrap();
            let plain = plain.to_vec();
            let feed = std::thread::spawn(move || stdin.write_all(&plain).unwrap());
            let out = xz.wait_with_output().unwrap();
            feed.join().unwrap();
            assert!(out.status.success(), "xz failed");
            out.stdout
        }
        other => panic!("no compression is named {other}"),
    }
}

/// `plain` as one zstd frame declaring a window of `1 << log` bytes, which its decode
/// holds.
pub fn zstd_windowed(plain: &[u8], log: u32) -> Vec<u8> {
    use std::io::Write;
    let mut encoder = zstd::stream::Encoder::new(Vec::new(), 1).unwrap();
    encoder.window_log(log).unwrap();
    encoder.write_all(plain).unwrap();
    encoder.finish().unwrap()
}

/// [`sandboxed`] applied to the hand-written [`edge_cases`] dump — the
/// cache tests' default subject.
pub fn sandboxed_edge_cases() -> (tempfile::TempDir, PathBuf) {
    sandboxed(&edge_cases(), "edge_cases.sql")
}

/// Two copies of `edge_cases/create.sql`, concatenated: a real
/// `\connect`-delimited multi-database dump, the shape `pg_dumpall` and
/// hand-concatenated dump files produce. `--create`
/// is the only `pg_dump` flag combination in the fixture matrix that emits a
/// `\connect` at all (plain `pg_dump` never does; `dumpall.sql` is
/// `pg_dumpall`'s own), so it is the only one two copies of can be
/// concatenated into this shape.
///
/// The second copy has its database name changed so the two `\connect`
/// targets are distinguishable: `pgdt_fixture` (the fixture generator's fixed
/// `DB_NAME`) appears nowhere in a `--create` dump except in the
/// `CREATE DATABASE`/`ALTER DATABASE`/`\connect` lines and the TOC comments
/// naming it, so a
/// literal string replace is safe and needs no real second Postgres instance.
/// The rest of the schema — every table, type, and row — is identical between
/// the two, which is deliberate: it means a table name like `public.widgets`
/// genuinely collides across databases, exercising database-scoped resolution
/// and a cold query's ambiguity reporting against a real dump instead of
/// only hand-written unit input.
pub fn multidb_fixture(version: u32) -> (tempfile::TempDir, PathBuf) {
    let content = std::fs::read_to_string(edge_cases_fixture(version, "create")).unwrap();
    let renamed = content.replace("pgdt_fixture", "pgdt_fixture_2");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("multidb.sql");
    std::fs::write(&path, format!("{content}{renamed}")).unwrap();
    (dir, path)
}
