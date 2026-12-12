//! The sidecar: the CLI's own JSON envelope over [`pgdt_xz_seek::SeekTable`]'s
//! public fields, and the four cases for a sidecar that is already there.
//! `docs/design/decisions.md`, "D262".
//!
//! This crate does **not** declare `pgdt-xz-seek`'s `features = ["serde"]`
//! (D262), so this module mirrors [`SeekTable`],
//! [`StreamEntry`],
//! [`BlockEntry`] and [`Check`] field for
//! field in its own `Dto` types, which is what
//! `the_serialized_table_is_the_documented_fields` (`pgdt-xz-seek`'s
//! `tests/roundtrip.rs`) already pins the shape of: every field name here is
//! that test's field name.
//!
//! `Check` is `#[non_exhaustive]`, so [`CheckDto::from`] carries a wildcard arm
//! that falls back to [`CheckDto::Unsupported`] by id rather than refusing to
//! compile — a hypothetical future named check still round-trips, only without
//! its own variant name.

use std::fmt;
use std::path::{Path, PathBuf};

use pgdt_xz_seek::{BlockEntry, Check, SeekTable, StreamEntry};
use serde::{Deserialize, Serialize};

/// Bumped only when this envelope's own shape changes. A mismatch is an
/// error (case 2 below), never a silent upgrade or a silent re-walk.
const ENVELOPE_VERSION: u32 = 3;

#[derive(Serialize, Deserialize)]
struct Envelope {
    version: u32,
    compressed_file_size: u64,
    streams: Vec<StreamDto>,
    blocks: Vec<BlockDto>,
}

#[derive(Serialize, Deserialize)]
struct StreamDto {
    compressed_offset: u64,
    uncompressed_offset: u64,
    compressed_size: u64,
    uncompressed_size: u64,
    check: CheckDto,
    padding: u64,
    first_block: usize,
    block_count: usize,
    /// `null` where the walk could not read the stream's first block header.
    /// A missing key deserializes to `None` rather than erroring, which is why
    /// the version field above is what rejects a stale envelope.
    first_block_dict_size: Option<u64>,
}

#[derive(Serialize, Deserialize)]
struct BlockDto {
    compressed_offset: u64,
    uncompressed_offset: u64,
    unpadded_size: u64,
    uncompressed_size: u64,
}

#[derive(Serialize, Deserialize)]
enum CheckDto {
    None,
    Crc32,
    Crc64,
    Sha256,
    Unsupported(u8),
}

impl From<&SeekTable> for Envelope {
    fn from(t: &SeekTable) -> Envelope {
        Envelope {
            version: ENVELOPE_VERSION,
            compressed_file_size: t.compressed_file_size,
            streams: t.streams.iter().map(StreamDto::from).collect(),
            blocks: t.blocks.iter().map(BlockDto::from).collect(),
        }
    }
}

impl From<Envelope> for SeekTable {
    fn from(e: Envelope) -> SeekTable {
        SeekTable {
            compressed_file_size: e.compressed_file_size,
            streams: e.streams.into_iter().map(Into::into).collect(),
            blocks: e.blocks.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<&StreamEntry> for StreamDto {
    fn from(s: &StreamEntry) -> StreamDto {
        StreamDto {
            compressed_offset: s.compressed_offset,
            uncompressed_offset: s.uncompressed_offset,
            compressed_size: s.compressed_size,
            uncompressed_size: s.uncompressed_size,
            check: s.check.into(),
            padding: s.padding,
            first_block: s.first_block,
            block_count: s.block_count,
            first_block_dict_size: s.first_block_dict_size,
        }
    }
}

impl From<StreamDto> for StreamEntry {
    fn from(s: StreamDto) -> StreamEntry {
        StreamEntry {
            compressed_offset: s.compressed_offset,
            uncompressed_offset: s.uncompressed_offset,
            compressed_size: s.compressed_size,
            uncompressed_size: s.uncompressed_size,
            check: s.check.into(),
            padding: s.padding,
            first_block: s.first_block,
            block_count: s.block_count,
            first_block_dict_size: s.first_block_dict_size,
        }
    }
}

impl From<&BlockEntry> for BlockDto {
    fn from(b: &BlockEntry) -> BlockDto {
        BlockDto {
            compressed_offset: b.compressed_offset,
            uncompressed_offset: b.uncompressed_offset,
            unpadded_size: b.unpadded_size,
            uncompressed_size: b.uncompressed_size,
        }
    }
}

impl From<BlockDto> for BlockEntry {
    fn from(b: BlockDto) -> BlockEntry {
        BlockEntry {
            compressed_offset: b.compressed_offset,
            uncompressed_offset: b.uncompressed_offset,
            unpadded_size: b.unpadded_size,
            uncompressed_size: b.uncompressed_size,
        }
    }
}

impl From<Check> for CheckDto {
    fn from(c: Check) -> CheckDto {
        match c {
            Check::None => CheckDto::None,
            Check::Crc32 => CheckDto::Crc32,
            Check::Crc64 => CheckDto::Crc64,
            Check::Sha256 => CheckDto::Sha256,
            Check::Unsupported(id) => CheckDto::Unsupported(id),
            // `Check` is `#[non_exhaustive]`: a variant this build has never
            // heard of still round-trips by id, just without its own name.
            other => CheckDto::Unsupported(other.id()),
        }
    }
}

impl From<CheckDto> for Check {
    fn from(c: CheckDto) -> Check {
        match c {
            CheckDto::None => Check::None,
            CheckDto::Crc32 => Check::Crc32,
            CheckDto::Crc64 => Check::Crc64,
            CheckDto::Sha256 => Check::Sha256,
            CheckDto::Unsupported(id) => Check::from_id(id),
        }
    }
}

/// The three sidecar-specific failure modes, beyond an ordinary
/// [`pgdt_xz_seek::Error`]: an envelope this build cannot make sense of at all
/// (case 2), one that parses but that
/// [`pgdt_xz_seek::Builder::open_with_table`](pgdt_xz_seek::Builder::open_with_table) refuses
/// (case 3), and one that opens but may misdescribe the blocks a read then
/// fails in (case 4). The last two need the sidecar's own path to earn the
/// sentence naming it and saying to delete it.
#[derive(Debug)]
pub enum SidecarError {
    /// Case 2: truncated JSON, a wrong version field, or garbage — lumped
    /// together deliberately, which gives them one behaviour: error, name
    /// the file, never fall back to a silent re-walk.
    Unreadable { path: PathBuf, message: String },
    /// Case 3: [`Error::InvalidTable`](pgdt_xz_seek::Error::InvalidTable) from
    /// `open_with_table` — the envelope parsed, but does not describe this
    /// file.
    Invalid { path: PathBuf, source: pgdt_xz_seek::Error },
    /// Case 4: a read over the sidecar's table failed at a byte of `file`.
    /// `open_with_table` holds a table to the file's size and to its own
    /// consistency alone, so the fault is the file's, or a sidecar's that
    /// outlived a rewrite of it, and nothing here can tell which.
    Read { path: PathBuf, file: PathBuf, source: pgdt_xz_seek::Error },
}

impl SidecarError {
    fn unreadable(path: &Path, message: impl fmt::Display) -> SidecarError {
        SidecarError::Unreadable { path: path.to_path_buf(), message: message.to_string() }
    }
}

impl fmt::Display for SidecarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SidecarError::Unreadable { path, message } => write!(
                f,
                "the sidecar at {} is not a valid seek-table envelope: {message}",
                path.display()
            ),
            SidecarError::Invalid { path, source } => write!(
                f,
                "{source}; the sidecar at {} does not match this file — delete it and it will \
                 be re-walked",
                path.display()
            ),
            SidecarError::Read { path, file, source } => write!(
                f,
                "{source}; the seek table came from {}; if {} has changed since it was written, \
                 delete it and run again",
                path.display(),
                file.display()
            ),
        }
    }
}

impl std::error::Error for SidecarError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            SidecarError::Invalid { source, .. } | SidecarError::Read { source, .. } => {
                Some(source)
            }
            SidecarError::Unreadable { .. } => None,
        }
    }
}

/// Read a sidecar at `path` back into a [`SeekTable`] — case 1's other
/// half: the path exists, so it is read rather than re-walked.
///
/// Reads no bytes of the `.xz` file itself: [`pgdt_xz_seek::Builder::open_with_table`]
/// cross-checks the table against the source in one call, which is
/// [`crate::run`]'s job once this returns.
pub fn read(path: &Path) -> Result<SeekTable, SidecarError> {
    let text = std::fs::read_to_string(path).map_err(|e| SidecarError::unreadable(path, e))?;
    let envelope: Envelope =
        serde_json::from_str(&text).map_err(|e| SidecarError::unreadable(path, e))?;
    if envelope.version != ENVELOPE_VERSION {
        return Err(SidecarError::unreadable(
            path,
            format!(
                "envelope version {} is not the {ENVELOPE_VERSION} this build reads",
                envelope.version
            ),
        ));
    }
    Ok(envelope.into())
}

/// Turn [`pgdt_xz_seek::Builder::open_with_table`](pgdt_xz_seek::Builder::open_with_table)'s
/// [`Result`] into [`SidecarError::Invalid`] where the failure was
/// [`Error::InvalidTable`](pgdt_xz_seek::Error::InvalidTable) — case 3 — and
/// leave every other variant (a wrong backend, a source read failure) exactly
/// as it was, since neither is the sidecar's fault.
pub fn classify(path: &Path, err: pgdt_xz_seek::Error) -> Box<dyn std::error::Error> {
    match err {
        pgdt_xz_seek::Error::InvalidTable { .. } => {
            Box::new(SidecarError::Invalid { path: path.to_path_buf(), source: err })
        }
        other => Box::new(other),
    }
}

/// Turn a range read's error into [`SidecarError::Read`] — case 4 — where it
/// names a byte of `file` and the table came from the sidecar at `table_from`,
/// `None` where this run walked the file itself. A failed source read
/// ([`Error::Io`](pgdt_xz_seek::Error::Io)) stays as it was, being neither
/// the file's structure nor the sidecar's.
pub fn classify_read(
    table_from: Option<&Path>,
    file: &Path,
    err: pgdt_xz_seek::Error,
) -> Box<dyn std::error::Error> {
    let about_the_file =
        err.compressed_offset().is_some() && !matches!(err, pgdt_xz_seek::Error::Io { .. });
    match table_from {
        Some(path) if about_the_file => Box::new(SidecarError::Read {
            path: path.to_path_buf(),
            file: file.to_path_buf(),
            source: err,
        }),
        _ => Box::new(err),
    }
}

/// Write `table` to `path` as an atomic write: a temporary file in the
/// same directory, then a rename. An interrupted run leaves either the old
/// sidecar or none at all — never a truncated one, which `read`'s case 2
/// would then reject on every future run.
pub fn write_atomic(path: &Path, table: &SeekTable) -> std::io::Result<()> {
    let envelope = Envelope::from(table);
    let bytes =
        serde_json::to_vec(&envelope).expect("a walked SeekTable always serializes to JSON");

    let mut tmp_name = path
        .file_name()
        .map(std::ffi::OsStr::to_os_string)
        .unwrap_or_else(|| std::ffi::OsString::from("seektable"));
    tmp_name.push(format!(".tmp.{}", std::process::id()));
    let tmp_path = path.with_file_name(tmp_name);

    std::fs::write(&tmp_path, &bytes)?;
    std::fs::rename(&tmp_path, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walked(name: &str) -> SeekTable {
        let path = pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds").join(name);
        let file = std::fs::File::open(&path).expect("the fixture opens");
        pgdt_xz_seek::walk(&file).expect("the fixture walks")
    }

    /// Does a persisted table read back as the walk that made it? Over
    /// every fixture a walk can actually produce a table
    /// for — `pgdt_xz_seek_fixtures::Fixture::intact`, which is broader than the byte
    /// sweep's `swept_fixtures` (no per-pair cost here, so `bulk-blocks.xz`
    /// and `reserved-check.xz` are in).
    #[test]
    fn the_envelope_round_trips_a_walked_table_exactly() {
        for f in pgdt_xz_seek_fixtures::FIXTURES.iter().filter(|f| f.intact) {
            let table = walked(f.name);
            let json = serde_json::to_string(&Envelope::from(&table)).unwrap();
            let back: Envelope = serde_json::from_str(&json).unwrap();
            let round_tripped: SeekTable = back.into();
            assert_eq!(round_tripped, table, "{}", f.name);
        }
    }

    /// The shape this envelope writes, checked against the same field names
    /// `the_serialized_table_is_the_documented_fields` pins in the library's
    /// own `tests/roundtrip.rs` — the oracle for the shape this module
    /// reproduces by hand.
    #[test]
    fn the_envelope_s_shape_matches_the_documented_fields_plus_a_version() {
        let table = walked("mixed-checks.xz");
        let v = serde_json::to_value(Envelope::from(&table)).unwrap();
        let obj = v.as_object().unwrap();
        let mut keys: Vec<&str> = obj.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["blocks", "compressed_file_size", "streams", "version"]);

        let mut keys: Vec<&str> =
            obj["streams"][0].as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "block_count",
                "check",
                "compressed_offset",
                "compressed_size",
                "first_block",
                "first_block_dict_size",
                "padding",
                "uncompressed_offset",
                "uncompressed_size",
            ]
        );

        let mut keys: Vec<&str> =
            obj["blocks"][0].as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["compressed_offset", "uncompressed_offset", "uncompressed_size", "unpadded_size",]
        );

        // `mixed-checks.xz` is CRC64 then CRC32.
        let checks: Vec<&serde_json::Value> =
            obj["streams"].as_array().unwrap().iter().map(|s| &s["check"]).collect();
        assert_eq!(checks, [&serde_json::json!("Crc64"), &serde_json::json!("Crc32")]);
    }

    #[test]
    fn a_wrong_version_field_is_unreadable_not_silently_accepted() {
        let table = walked("one-block.xz");
        let mut v = serde_json::to_value(Envelope::from(&table)).unwrap();
        v["version"] = serde_json::json!(ENVELOPE_VERSION + 1);
        let dir = std::env::temp_dir();
        let path = dir.join(format!("xz-seek-sidecar-unit-test-{}.json", std::process::id()));
        std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();

        let err = read(&path).unwrap_err();
        assert!(matches!(err, SidecarError::Unreadable { .. }));
        assert!(err.to_string().contains(&path.display().to_string()));

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn garbage_is_unreadable_not_silently_accepted() {
        let dir = std::env::temp_dir();
        let path =
            dir.join(format!("xz-seek-sidecar-unit-test-garbage-{}.json", std::process::id()));
        std::fs::write(&path, b"not json at all").unwrap();

        let err = read(&path).unwrap_err();
        assert!(matches!(err, SidecarError::Unreadable { .. }));

        let _ = std::fs::remove_file(&path);
    }

    /// Which read errors name the sidecar: those about a byte of the file,
    /// and only where the table came from one.
    #[test]
    fn a_read_error_names_the_sidecar_only_where_it_could_be_at_fault() {
        use pgdt_xz_seek::Error;
        let sidecar = Path::new("t.seektable");
        let names_it = |from, err| {
            classify_read(from, Path::new("f.xz"), err).to_string().contains("t.seektable")
        };
        assert!(names_it(Some(sidecar), Error::IndexInconsistent { compressed_offset: 7 }));
        assert!(names_it(Some(sidecar), Error::Truncated { compressed_offset: 7 }));
        assert!(!names_it(None, Error::IndexInconsistent { compressed_offset: 7 }));
        let source = std::io::Error::other("the disk went away");
        assert!(!names_it(Some(sidecar), Error::Io { compressed_offset: 7, source }));
        assert!(!names_it(Some(sidecar), Error::BufferTooSmall { required: 2, given: 1 }));
    }

    #[test]
    fn write_atomic_leaves_only_the_final_path_behind() {
        let table = walked("many-blocks.xz");
        let dir = std::env::temp_dir();
        let path =
            dir.join(format!("xz-seek-sidecar-unit-test-atomic-{}.json", std::process::id()));
        write_atomic(&path, &table).unwrap();
        assert!(path.exists());

        let sibling_tmp = dir.join(format!(
            "xz-seek-sidecar-unit-test-atomic-{}.json.tmp.{}",
            std::process::id(),
            std::process::id()
        ));
        assert!(!sibling_tmp.exists());

        let back = read(&path).unwrap();
        assert_eq!(back, table);

        let _ = std::fs::remove_file(&path);
    }
}
