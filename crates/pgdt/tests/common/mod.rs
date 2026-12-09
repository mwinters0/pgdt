//! What the CLI's integration tests need before they can assert anything:
//! how to run the binary, where the fixtures are, and where `scripts/` is.
//!
//! Each `tests/*.rs` file is its own crate, so without a shared module each one
//! carries its own copy. The fixture vocabulary is `pgdt-fixtures`'s,
//! re-exported here.

// Each test binary compiles the whole module and uses a subset of it.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The oracle: a misbehaving HTTP origin server, in-process. It sits here
/// rather than in its own test file for the reason this module exists at all — the remote
/// slices that follow each need it, and a `tests/*.rs` file cannot import
/// another one.
pub mod oracle;

#[allow(unused_imports)]
pub use pgdt_fixtures::*;

/// The built `pgdt` binary, ready to take arguments. Cargo hands us the exact
/// path, so this never resolves through `PATH` and never runs a stale install.
pub fn pgdt() -> Command {
    Command::new(env!("CARGO_BIN_EXE_pgdt"))
}

/// Run `pgdt` and hand back the whole [`Output`] — for a test whose subject is
/// the exit status or the stderr text, not just what was printed.
pub fn run(args: &[&str]) -> Output {
    pgdt().args(args).output().expect("the pgdt binary runs")
}

/// Run `pgdt`, require it to succeed, and hand back stdout — for a test that
/// treats a non-zero exit as a failure of the test rather than as its subject.
pub fn run_ok(args: &[&str]) -> String {
    succeeded(args, run(args))
}

/// [`run`] with `dir` as the working directory — which is where a remote
/// dump's default cache goes, there being no place beside the object for one
/// to sit.
pub fn run_in(dir: impl AsRef<Path>, args: &[&str]) -> Output {
    pgdt().current_dir(dir).args(args).output().expect("the pgdt binary runs")
}

/// [`run_ok`] with `dir` as the working directory ([`run_in`]).
pub fn run_ok_in(dir: impl AsRef<Path>, args: &[&str]) -> String {
    succeeded(args, run_in(dir, args))
}

/// `out`'s stdout, once its status says `pgdt` succeeded. **A failure shows
/// both streams**, the error on stderr and whatever the run printed before it.
fn succeeded(args: &[&str], out: Output) -> String {
    assert!(
        out.status.success(),
        "pgdt {args:?} failed\n--- stdout\n{}\n--- stderr\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    stdout_of(&out)
}

pub fn stdout_of(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("pgdt writes UTF-8")
}

pub fn stderr_of(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).expect("pgdt writes UTF-8")
}

/// `scripts/`, which is the working directory every `uv run` here needs.
pub fn scripts_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts")
}

/// **Failed, not skipped, when `uv` is absent.** `uv` is the one tool
/// `mise.toml` pins, and `mise install` is the remedy — which is the point of
/// pinning tools at all (`docs/design/roadmap.md`, "A test may assume the
/// tools `mise` pins"). A skip here is invisible in a green suite and takes
/// the guarded thing's only drift guard with it.
pub fn require_uv(guarding: &str) {
    let ok = Command::new("uv").arg("--version").output().is_ok_and(|o| o.status.success());
    assert!(
        ok,
        "`uv` is not runnable, so {guarding} cannot run. \
         `mise.toml` pins it: run `mise install`."
    );
}

/// A `parse` listing without the one line that names the cache path, which
/// differs between two runs by construction — so a remote run's report and a
/// local one's can be compared whole.
pub fn strip_cache_line(output: &str) -> String {
    output
        .lines()
        .filter(|line| !line.starts_with("wrote cache to "))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `bytes` as one lz4 frame of the shape `pg_dump --compress=lz4` writes —
/// 64 KiB linked blocks, no size and no checks — by `lz4_flex`'s writer, not
/// ours; `pgdt-io`'s `test_support` holds the fixtures to that shape.
pub fn lz4_frame(bytes: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    let info = lz4_flex::frame::FrameInfo::new()
        .block_size(lz4_flex::frame::BlockSize::Max64KB)
        .block_mode(lz4_flex::frame::BlockMode::Linked);
    let mut encoder = lz4_flex::frame::FrameEncoder::with_frame_info(info, Vec::new());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

/// An lz4 file's plaintext, by `lz4_flex`'s frame reader.
pub fn lz4_plaintext(file: &[u8]) -> Vec<u8> {
    let mut plain = Vec::new();
    std::io::Read::read_to_end(&mut lz4_flex::frame::FrameDecoder::new(file), &mut plain).unwrap();
    plain
}

/// `bytes` as one zstd frame of the shape `pg_dump --compress=zstd` writes —
/// streamed, so no content size and no checksum, at level 3 — by libzstd's
/// writer, not ours; `pgdt-io`'s `test_support` holds the fixtures to that
/// shape.
pub fn zstd_frame(bytes: &[u8]) -> Vec<u8> {
    zstd::stream::encode_all(bytes, 3).unwrap()
}

/// `bytes` in zstd's seekable format by `zeekstd`'s writer, not ours: frames
/// of `frame_len` bytes of plaintext at level 3, carrying no checksum, each
/// declaring a `2^window_log`-byte window where one is stated and the level's
/// otherwise, and the seek table listing them after the last.
pub fn zstd_seekable(bytes: &[u8], frame_len: u32, window_log: Option<u32>) -> Vec<u8> {
    let mut cctx = zstd_safe_7::CCtx::create();
    if let Some(log) = window_log {
        cctx.set_parameter(zstd_safe_7::CParameter::WindowLog(log)).unwrap();
    }
    let mut out = Vec::new();
    let mut encoder = zeekstd::EncodeOptions::with_cctx(cctx)
        .compression_level(3)
        .frame_size_policy(zeekstd::FrameSizePolicy::Uncompressed(frame_len))
        .into_encoder(&mut out)
        .unwrap();
    let mut at = 0;
    while at < bytes.len() {
        at += encoder.compress(&bytes[at..]).unwrap();
    }
    encoder.finish().unwrap();
    out
}

/// `file`, a `zeekstd` file of `plaintext`, its seek table rewritten to list
/// each frame's checksum, the low half of its plaintext's XXH64, which
/// `zeekstd` writes none of.
pub fn zstd_seekable_listing(file: &[u8], plaintext: &[u8]) -> Vec<u8> {
    use std::hash::Hasher;
    let table = zeekstd::SeekTable::from_seekable(&mut zeekstd::BytesWrapper::new(file)).unwrap();
    let frames = table.num_frames();
    let mut out = file[..table.frame_end_comp(frames - 1).unwrap() as usize].to_vec();
    let mut entries = Vec::new();
    for i in 0..frames {
        let packed = table.frame_end_comp(i).unwrap() - table.frame_start_comp(i).unwrap();
        let plain = table.frame_start_decomp(i).unwrap() as usize
            ..table.frame_end_decomp(i).unwrap() as usize;
        let mut hash = twox_hash::XxHash64::with_seed(0);
        hash.write(&plaintext[plain.clone()]);
        entries.extend((packed as u32).to_le_bytes());
        entries.extend((plain.len() as u32).to_le_bytes());
        entries.extend((hash.finish() as u32).to_le_bytes());
    }
    out.extend(0x184D_2A5Eu32.to_le_bytes());
    out.extend(((entries.len() + 9) as u32).to_le_bytes());
    out.extend(entries);
    out.extend(frames.to_le_bytes());
    out.push(0x80);
    out.extend(0x8F92_EAB1u32.to_le_bytes());
    out
}

/// How many frames `zeekstd`'s own reader finds listed in `file`'s seek
/// table.
pub fn zstd_seekable_frames(file: &[u8]) -> u32 {
    zeekstd::SeekTable::from_seekable(&mut zeekstd::BytesWrapper::new(file)).unwrap().num_frames()
}

/// The least allowance a memory refusal names as the one that reads it —
/// *needs at least N available* — pulled back out of the sentence as the
/// `--memory` value it is, because the number is the library's and this crate
/// has no second copy of it.
pub fn least_allowance(stderr: &str) -> String {
    let (_, tail) = stderr.split_once("needs at least ").expect(stderr);
    let (amount, _) = tail.split_once(" available").expect(stderr);
    amount.to_string()
}

/// A zstd file's plaintext, by libzstd's whole-stream decode.
pub fn zstd_plaintext(file: &[u8]) -> Vec<u8> {
    zstd::stream::decode_all(file).unwrap()
}
