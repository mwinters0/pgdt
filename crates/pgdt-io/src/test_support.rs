//! Fixtures more than one module's tests build: a file to read, a source
//! that implements nothing it need not, one counting its parked readers, an
//! `.xz` file and its seek table, a
//! gzip and a BGZF file, a gzip file's index and its windows, an lz4 file and
//! its index, a zstd file and its index, and a fake filesystem root.

use std::future::Future;
use std::io::Write;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::time::SystemTime;

use bytes::Bytes;

use pgdt_core::Result;

use crate::source::gzip_indexed_in_memory as indexed_in_memory;
use crate::source::{lz4_indexed_in_memory, zstd_indexed_in_memory};
use crate::{
    ByteRangeSource, CompressionIndex, Extent, GzipIndex, LocalFileSource, Lz4Index, Parallelism,
    ReadingRun, SeekTable, ZstdIndex,
};

pub(crate) fn source_of(bytes: &[u8]) -> (tempfile::NamedTempFile, LocalFileSource) {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(bytes).unwrap();
    file.flush().unwrap();
    let source = LocalFileSource::open(file.path()).unwrap();
    (file, source)
}

/// A file of `bytes` and its source, which a test reads the internals of,
/// paired with the owner it was built over.
pub(crate) fn owned_of(
    bytes: &[u8],
) -> (tempfile::NamedTempFile, Arc<LocalFileSource>, crate::OwnedSource) {
    let (file, source) = source_of(bytes);
    let source = Arc::new(source);
    let owned = crate::OwnedSource::built(Arc::clone(&source));
    (file, source, owned)
}

/// A source implementing nothing but the three required methods, to pin
/// what the *defaults* answer apart from any shipped source,
/// `CompressedFileSource` overriding them and `LocalFileSource` free to.
pub(crate) struct BareSource;

impl crate::Ownerless for BareSource {}

impl ByteRangeSource for BareSource {
    fn read_range(
        &self,
        _offset: u64,
        _len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(async { Ok(Bytes::new()) })
    }
    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async { Ok(Extent::Exact(0)) })
    }
    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        Box::pin(async { Ok(None) })
    }
}

/// A source counting the readers parked on it ([`ByteRangeSource::hint_parked`])
/// and those registered with it ([`ByteRangeSource::hint_run`]), reading
/// nothing, to pin who announces a park and a resume, a begin and an end.
#[derive(Default)]
pub(crate) struct ParkCounting {
    pub(crate) parked: std::sync::atomic::AtomicIsize,
    runs: std::sync::atomic::AtomicIsize,
}

impl ParkCounting {
    pub(crate) fn parked(&self) -> isize {
        self.parked.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The registrations begun and not ended.
    pub(crate) fn runs(&self) -> isize {
        self.runs.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl crate::Ownerless for ParkCounting {}

impl ByteRangeSource for ParkCounting {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        BareSource.read_range(offset, len)
    }
    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async { Ok(Extent::Exact(0)) })
    }
    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        Box::pin(async { Ok(None) })
    }
    fn hint_parked(&self, parked: bool) {
        let step = if parked { 1 } else { -1 };
        self.parked.fetch_add(step, std::sync::atomic::Ordering::Relaxed);
    }
    fn hint_run(&self, _run: ReadingRun, reading: bool) {
        let step = if reading { 1 } else { -1 };
        self.runs.fetch_add(step, std::sync::atomic::Ordering::Relaxed);
    }
}

/// **What a test registers a run with**: a source and the owner it was built
/// over, which the guard registering a reader tells both of
/// ([`ReadingRun::register`]).
pub(crate) trait Registers {
    /// The owner, and the source.
    fn registers(&self) -> (&crate::Holdings, &dyn ByteRangeSource);
}

impl<S: crate::BuiltOver> Registers for S {
    fn registers(&self) -> (&crate::Holdings, &dyn ByteRangeSource) {
        (self.owner(), self)
    }
}

impl Registers for crate::OwnedSource {
    fn registers(&self) -> (&crate::Holdings, &dyn ByteRangeSource) {
        (self.holdings(), &**self)
    }
}

/// `source` read by a run of `parallelism` for the rest of its life: what a
/// test reading it outside any run's read loop reads it under, told its owner
/// and it as the guard tells them.
pub(crate) fn read_under(source: &impl Registers, parallelism: Parallelism) {
    let run = ReadingRun::new(parallelism);
    let (holdings, source) = source.registers();
    holdings.hear(run, true);
    source.hint_run(run, true);
}

/// **`source` read by one reader of `run` until what this answers is
/// dropped**, told its owner and it as the guard registering a run tells them
/// ([`ReadingRun::register`]), for a test holding the source rather than the
/// pair.
pub(crate) fn heard(run: ReadingRun, source: &impl Registers) -> Heard<'_> {
    let (holdings, source) = source.registers();
    holdings.hear(run, true);
    source.hint_run(run, true);
    Heard { holdings, source, run }
}

/// A run [`heard`] by a source and its owner, until this is dropped.
#[must_use = "a run is heard only while this lives"]
pub(crate) struct Heard<'a> {
    holdings: &'a crate::Holdings,
    source: &'a dyn ByteRangeSource,
    run: ReadingRun,
}

impl Drop for Heard<'_> {
    fn drop(&mut self) {
        self.source.hint_run(self.run, false);
        self.holdings.hear(self.run, false);
    }
}

/// The `.xz` seek table a compressed source answers, for a test reading what
/// only that layout states — streams, block ranges, the compressed length.
pub(crate) fn seek_table_of(source: &dyn ByteRangeSource) -> SeekTable {
    match source.compression_index() {
        Some(CompressionIndex::Xz(table)) => table,
        other => panic!("an `.xz` source always has a table, not {other:?}"),
    }
}

/// `xz` is an external tool `mise.toml` does not pin, so a missing binary
/// fails with the remedy rather than skipping silently
/// (`docs/design/roadmap.md`, "A test may assume the tools `mise`
/// pins").
pub(crate) fn require_xz() {
    let ok = std::process::Command::new("xz")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    assert!(ok, "`xz` is not runnable, so this test cannot build its fixture; install it.");
}

/// Compress `bytes` with `xz`, passing `extra_args` before the input path
/// (e.g. `&["--block-size=4096"]` for a seekable multi-block file, or
/// `&[]` for a single-stream, single-block one), and return the temp
/// file holding the compressed bytes.
pub(crate) fn xz_compress(bytes: &[u8], extra_args: &[&str]) -> tempfile::NamedTempFile {
    require_xz();
    let mut input = tempfile::NamedTempFile::new().unwrap();
    input.write_all(bytes).unwrap();
    input.flush().unwrap();
    let out = std::process::Command::new("xz")
        .args(extra_args)
        .arg("-c")
        .arg(input.path())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "xz {extra_args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut compressed = tempfile::NamedTempFile::new().unwrap();
    compressed.write_all(&out.stdout).unwrap();
    compressed.flush().unwrap();
    compressed
}

/// A payload long enough that a small `--block-size` reliably splits it
/// into several blocks — a throwaway pattern for pinning the compressed
/// source's own wiring, not a fixture.
pub(crate) fn xz_test_payload() -> Vec<u8> {
    (0..20_000u32).map(|i| (i % 251) as u8).collect()
}

/// A payload of many lines, long enough that BGZF cuts it into several
/// members and deflate into many blocks — a throwaway pattern, not a fixture,
/// but shaped like a `COPY` block's rows so that it compresses as text does.
pub(crate) fn gzip_test_payload() -> Vec<u8> {
    (0..20_000u32)
        .flat_map(|i| format!("{i}\tvalue {}\n", i.wrapping_mul(7919) % 10_007).into_bytes())
        .collect()
}

/// Compress `bytes` as one gzip member with `flate2`, whose header states no
/// name, comment or time — the shape `pg_dump -Fp -Z` writes — and return the
/// temp file holding it.
pub(crate) fn gzip_compress(bytes: &[u8]) -> tempfile::NamedTempFile {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes).unwrap();
    written(&encoder.finish().unwrap())
}

/// Compress `bytes` as BGZF with `noodles-bgzf`'s writer — a member to each
/// block of at most 64 KiB, each stating its own length in a `BC` subfield,
/// and the empty member that ends the file — and return the temp file
/// holding it.
pub(crate) fn bgzf_compress(bytes: &[u8]) -> tempfile::NamedTempFile {
    let mut writer = noodles_bgzf::io::Writer::new(Vec::new());
    writer.write_all(bytes).unwrap();
    written(&writer.finish().unwrap())
}

/// `bytes` as one gzip member ([`gzip_compress`]), and its complete index at
/// `spacing`, its windows held in memory.
pub(crate) fn gzip_indexed(bytes: &[u8], spacing: u64) -> (tempfile::NamedTempFile, GzipIndex) {
    let file = gzip_compress(bytes);
    let layout = indexed_in_memory(&std::fs::read(file.path()).unwrap(), spacing);
    (file, layout)
}

/// A payload of many lines, long enough that an lz4 frame holds dozens of
/// its 64 KiB blocks — [`gzip_test_payload`]'s lines, more of them.
pub(crate) fn lz4_test_payload() -> Vec<u8> {
    (0..150_000u32)
        .flat_map(|i| format!("{i}\tvalue {}\n", i.wrapping_mul(7919) % 10_007).into_bytes())
        .collect()
}

/// `bytes` as one lz4 frame of the shape `pg_dump --compress=lz4` writes —
/// 64 KiB linked blocks, no size and no checks — with `lz4_flex`'s writer
/// (`docs/design/postgres-invariants.md`, "I105").
pub(crate) fn lz4_frame(bytes: &[u8]) -> Vec<u8> {
    let info = lz4_flex::frame::FrameInfo::new()
        .block_size(lz4_flex::frame::BlockSize::Max64KB)
        .block_mode(lz4_flex::frame::BlockMode::Linked);
    let mut encoder = lz4_flex::frame::FrameEncoder::with_frame_info(info, Vec::new());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

/// `bytes` as one lz4 frame ([`lz4_frame`]) in a file, and its complete
/// index at `spacing`, its windows held in memory.
pub(crate) fn lz4_indexed(bytes: &[u8], spacing: u64) -> (tempfile::NamedTempFile, Lz4Index) {
    let frame = lz4_frame(bytes);
    let layout = lz4_indexed_in_memory(&frame, spacing);
    (written(&frame), layout)
}

/// A payload of many lines, long enough that a zstd frame holds a dozen of
/// its 128 KiB blocks — [`lz4_test_payload`]'s.
pub(crate) fn zstd_test_payload() -> Vec<u8> {
    lz4_test_payload()
}

/// `bytes` as one zstd frame of the shape `pg_dump --compress=zstd` writes —
/// streamed, so no content size and no checksum, at level 3 — with the
/// `zstd` crate's writer, libzstd's (`docs/design/postgres-invariants.md`,
/// "I105"; `docs/design/runtime-invariants.md`, "RT34").
pub(crate) fn zstd_frame(bytes: &[u8]) -> Vec<u8> {
    zstd::stream::encode_all(bytes, 3).unwrap()
}

/// `bytes` as one zstd frame ([`zstd_frame`]) in a file, and its complete
/// index at `spacing`, its windows held in memory.
pub(crate) fn zstd_indexed(bytes: &[u8], spacing: u64) -> (tempfile::NamedTempFile, ZstdIndex) {
    let frame = zstd_frame(bytes);
    let layout = zstd_indexed_in_memory(&frame, spacing, spacing);
    (written(&frame), layout)
}

/// `plaintext` in zstd's seekable format: frames of `frame_len` plaintext
/// bytes each, written by libzstd at level 3 declaring a 1 KiB window and
/// stating its size, then the seek table listing them, each entry carrying
/// the low half of its plaintext's XXH64 where `checksums` asks
/// (`docs/design/runtime-invariants.md`, "RT35").
pub(crate) fn zstd_seekable(plaintext: &[u8], frame_len: usize, checksums: bool) -> Vec<u8> {
    use std::hash::Hasher;
    let mut compressor = zstd::bulk::Compressor::new(3).unwrap();
    compressor.set_parameter(zstd::zstd_safe::CParameter::WindowLog(10)).unwrap();
    let (mut file, mut entries, mut frames) = (Vec::new(), Vec::new(), 0u32);
    for chunk in plaintext.chunks(frame_len) {
        let frame = compressor.compress(chunk).unwrap();
        file.extend_from_slice(&frame);
        entries.extend((frame.len() as u32).to_le_bytes());
        entries.extend((chunk.len() as u32).to_le_bytes());
        if checksums {
            let mut hash = twox_hash::XxHash64::with_seed(0);
            hash.write(chunk);
            entries.extend((hash.finish() as u32).to_le_bytes());
        }
        frames += 1;
    }
    file.extend(0x184D_2A5Eu32.to_le_bytes());
    file.extend(((entries.len() + 9) as u32).to_le_bytes());
    file.extend(entries);
    file.extend(frames.to_le_bytes());
    file.push(if checksums { 0x80 } else { 0 });
    file.extend(pgdt_zstd_seek::SEEKABLE_MAGIC.to_le_bytes());
    file
}

pub(crate) fn written(bytes: &[u8]) -> tempfile::NamedTempFile {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(bytes).unwrap();
    file.flush().unwrap();
    file
}

/// A filesystem root shaped like a Linux one, for driving discovery
/// against something other than the machine the test is running on.
///
/// **Everything the reader consults is under the root** — `proc/self/cgroup`,
/// `proc/meminfo`, and the cgroup mount — which is what makes the v1 arm
/// executable at all: the memory controller lives in exactly one hierarchy
/// (`RT6`), so no v1 shape can exist beside this machine's v2 one.
pub(crate) struct FakeRoot(tempfile::TempDir);

impl FakeRoot {
    pub(crate) fn new() -> FakeRoot {
        FakeRoot(tempfile::tempdir().unwrap())
    }

    pub(crate) fn path(&self) -> &Path {
        self.0.path()
    }

    /// Write `body` at `rel`, creating the directories above it.
    pub(crate) fn write(&self, rel: &str, body: &str) -> &FakeRoot {
        let at = self.0.path().join(rel);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(&at, body).unwrap();
        self
    }

    /// The `0::` line for a v2 process at `cgroup`.
    pub(crate) fn v2(&self, cgroup: &str) -> &FakeRoot {
        self.write("proc/self/cgroup", &format!("0::{cgroup}\n"))
    }

    /// A v2 cgroup directory's two limit files, each `None` for absent.
    pub(crate) fn v2_limits(
        &self,
        cgroup: &str,
        max: Option<&str>,
        high: Option<&str>,
    ) -> &FakeRoot {
        let dir = format!("sys/fs/cgroup{cgroup}");
        let dir = dir.trim_end_matches('/');
        if let Some(max) = max {
            self.write(&format!("{dir}/memory.max"), &format!("{max}\n"));
        }
        if let Some(high) = high {
            self.write(&format!("{dir}/memory.high"), &format!("{high}\n"));
        }
        self
    }
}

#[cfg(test)]
mod tests;
