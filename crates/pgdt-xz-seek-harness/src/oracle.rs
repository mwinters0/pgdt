//! The seek table's oracle: `xz --list -vv --robot`, parsed into an
//! [`pgdt_xz_seek::SeekTable`].
//!
//! The differential harness has two levels. `xz -dc | dd skip= count=` settles
//! the *bytes* a `read_at` returns; this settles the *table* those reads are
//! addressed through, block for block, before any byte is decoded — which is
//! what separates "the table is wrong" from "the decode is wrong" instead of
//! leaving one failure to mean either.
//!
//! Every field of the table is a column of this listing or one derivation from
//! one, so the walk's comparison against it is a field-for-field `assert_eq!` on
//! the whole value rather than a spot check.
//!
//! Four columns of the block line describe the block *header* and therefore have
//! no home in a seek table: header size, block flags, payload size and the filter
//! chain. [`block_headers`] hands those out separately, and they are what the
//! block header parse is measured against.
//!
//! [`plaintext_for`] is the *other* level — `xz -dc`, decoded once and held in
//! memory. It lives here rather than beside the sweep because it is the same
//! reference implementation answering a different question, and because the
//! block-decode tests need it a block's range at a time.
//!
//! **This module shells out to the system `xz`**, the same one the corpus is
//! built by; `docs/design/xz-invariants.md`'s header names the version its
//! entries were verified against, and what to walk when it moves.
//!
//! # The two derivations
//!
//! The listing does not print a block's unpadded size, and it does not print a
//! stream's check id. Both come out of columns it does print:
//!
//! * `unpadded_size = header_size + payload_size + check_size`, where the check
//!   size follows from the check id (`docs/design/xz-invariants.md`, XZ7). The parse
//!   cross-checks it two ways — against `(unpadded + 3) & !3 == total_size`, and
//!   against the length of the printed check value — so a wrong derivation
//!   cannot pass silently.
//! * the check id from the check *name*, including `Unknown-<id>` for the
//!   reserved ids `xz` cannot verify.
//!
//! # What the parse enforces
//!
//! It is deliberately strict: this is the thing the walk is measured
//! against, so a listing that does not tile the file exactly is an error rather
//! than a table. Blocks must tile their stream from its header to its index,
//! streams must tile the file with their padding, and the block-in-file
//! numbering must match the flat block list's own order.

use std::fmt;
use std::path::Path;
use std::process::Command;

use pgdt_xz_seek::{BlockEntry, Check, SeekTable, StreamEntry};

/// A stream header is six magic bytes, two flag bytes and a CRC32.
const STREAM_HEADER_SIZE: u64 = 12;
/// A stream footer is a CRC32, a backward size, two flag bytes and `YZ`.
const STREAM_FOOTER_SIZE: u64 = 12;

/// The oracle could not produce a table.
#[derive(Debug)]
pub struct OracleError(String);

impl fmt::Display for OracleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OracleError {}

impl From<std::io::Error> for OracleError {
    fn from(e: std::io::Error) -> Self {
        OracleError(e.to_string())
    }
}

fn err<T>(msg: impl Into<String>) -> Result<T, OracleError> {
    Err(OracleError(msg.into()))
}

/// The raw `xz --list -vv --robot` output for `path`.
///
/// Fails if `xz` exits non-zero, which it does for every damaged fixture whose
/// index or footer it cannot read.
pub fn listing(path: &Path) -> Result<String, OracleError> {
    let out = Command::new("xz").args(["--list", "-vv", "--robot", "--"]).arg(path).output()?;
    if !out.status.success() {
        return err(format!(
            "xz --list {} failed ({}): {}",
            path.display(),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The whole plaintext of `path`, as `xz -dc` writes it.
///
/// **The reference decode, held in memory and sliced.** Spawning
/// `xz -dc | dd skip= count=` per `(offset, len)` re-decodes the file every
/// time, so the harness decodes once and compares against slices of the result.
/// [`crate::sweep`] is what pins that shortcut to the literal pipeline, on a
/// handful of pairs per fixture.
///
/// Returns plain bytes, so a unit test inside `pgdt-xz-seek` can call it across the
/// dev-dependency cycle — see this crate's docs.
///
/// A non-zero exit is an error, **except status 2**, which is the warning `xz`
/// emits for a stream whose check it cannot verify (`docs/design/xz-invariants.md`, XZ2).
/// The bytes are complete in that case and are what the fixture exists to
/// compare against.
pub fn plaintext_for(path: &Path) -> Result<Vec<u8>, OracleError> {
    // xz: XZ2 — `xz` decodes an unsupported check with a warning, status 2, bytes complete
    let out = Command::new("xz").args(["-dc", "--"]).arg(path).output()?;
    if !out.status.success() && out.status.code() != Some(2) {
        return err(format!(
            "xz -dc {} failed ({}): {}",
            path.display(),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(out.stdout)
}

/// The seek table `xz` reports for `path`.
///
/// Cross-checks the listing's own file-size column against the file on disk, so
/// a table this returns has been agreed on by two sources before any of this
/// crate's code has looked at the bytes.
pub fn table_for(path: &Path) -> Result<SeekTable, OracleError> {
    // xz: XZ10 — the listing's `file` line is the file's size, held here to stat
    let table = parse(&listing(path)?)?;
    let on_disk = std::fs::metadata(path)?.len();
    if table.compressed_file_size != on_disk {
        return err(format!(
            "{}: the listing says {} compressed bytes, the file is {}",
            path.display(),
            table.compressed_file_size,
            on_disk
        ));
    }
    Ok(table)
}

/// The four block-header columns of a `--robot` listing, per block.
///
/// The table oracle above deliberately does not carry these: the seek table
/// holds no filter chain and no header size, so they have nowhere to go in it.
/// They are what the block-header parse is measured against.
///
/// **Every field is a plain integer or string, and that is load-bearing.** A
/// unit test inside `pgdt-xz-seek` reaches this crate through the dev-dependency
/// cycle, which links a *second* instance of `pgdt-xz-seek` behind it; a value
/// carrying an `pgdt_xz_seek` type would not unify with the one under test. See this
/// crate's own docs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockHeaderColumns {
    /// File-absolute offset of the block header's first byte.
    pub compressed_offset: u64,
    /// The header's real size in bytes — `(first byte + 1) * 4`.
    pub header_size: u64,
    /// Two characters: `c` where the header declares a Compressed Size and `u`
    /// where it declares an Uncompressed Size, `-` in place of each it omits.
    pub flags: String,
    /// The Compressed Data field's length: block padding and check excluded.
    pub payload_size: u64,
    /// The filter chain in `xz`'s own decoder syntax, as
    /// `lzma_str_from_filters(LZMA_STR_DECODER | LZMA_STR_GETOPT_LONG)` writes
    /// it — `--x86 --lzma2=dict=4MiB`.
    pub filters: String,
}

/// The block-header columns `xz` reports for `path`, in file order.
pub fn block_headers_for(path: &Path) -> Result<Vec<BlockHeaderColumns>, OracleError> {
    block_headers(&listing(path)?)
}

/// The same, over a listing captured elsewhere.
///
/// The whole listing goes through [`parse`] first, so a set of columns this
/// returns has already been checked to tile the file: a block line whose
/// numbering or sizes do not add up is an error here rather than a header
/// comparison against a listing nobody validated.
pub fn block_headers(text: &str) -> Result<Vec<BlockHeaderColumns>, OracleError> {
    let table = parse(text)?;
    let mut out = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "block" {
            continue;
        }
        let header_size = num(f[11], line)?;
        if !(8..=1024).contains(&header_size) || header_size % 4 != 0 {
            return err(format!("{header_size} is not a block header size: {line:?}"));
        }
        let flags = f[12];
        if !matches!(flags.as_bytes(), [b'c' | b'-', b'u' | b'-']) {
            return err(format!("{flags:?} is not a block flags string: {line:?}"));
        }
        out.push(BlockHeaderColumns {
            compressed_offset: num(f[4], line)?,
            header_size,
            flags: flags.to_owned(),
            payload_size: num(f[13], line)?,
            filters: f[15].to_owned(),
        });
    }
    if out.len() != table.blocks.len() {
        return err(format!(
            "{} block lines, {} blocks in the table",
            out.len(),
            table.blocks.len()
        ));
    }
    Ok(out)
}

/// Parse a `xz --list -vv --robot` listing.
///
/// Separate from [`table_for`] so that a listing captured from somewhere other
/// than a local file — the real corpus, a recorded one — goes through the same
/// parse.
///
/// **`xz` prints every `stream` line before the first `block` line**, rather
/// than interleaving them, so a stream's `first_block` cannot be read off the
/// block count so far. It is filled in from the grouping once every line has
/// been read, and each stream's declared block count is checked against it.
pub fn parse(text: &str) -> Result<SeekTable, OracleError> {
    // xz: XZ1 — one tab-separated block line per block, its offsets file-absolute
    // xz: XZ7 — a check field's size follows from its id, so the unpadded size derives
    // xz: XZ10 — the stream lines all precede the block lines, then the `file` line
    // xz: XZ15 — a block's total size is its unpadded size rounded up to four
    let mut file_line: Option<(usize, usize, u64)> = None;
    let mut declared_counts: Vec<usize> = Vec::new();
    let mut streams: Vec<StreamEntry> = Vec::new();
    // The stream each block belongs to, 1-based, parallel to `blocks`.
    let mut owners: Vec<usize> = Vec::new();
    let mut blocks: Vec<BlockEntry> = Vec::new();
    // The dictionary each block's `filters` column declares, parallel to
    // `blocks`. Only the first block of each stream survives into the table.
    let mut dicts: Vec<u64> = Vec::new();

    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match f[0] {
            "file" => {
                // file · streams · blocks · compressed · uncompressed · ratio ·
                // check names · stream padding
                fields(&f, 8, line)?;
                file_line =
                    Some((num(f[1], line)? as usize, num(f[2], line)? as usize, num(f[3], line)?));
            }
            "stream" => {
                // stream · number · blocks · compressed offset · uncompressed
                // offset · compressed size · uncompressed size · ratio · check ·
                // padding
                fields(&f, 10, line)?;
                let number = num(f[1], line)? as usize;
                if number != streams.len() + 1 {
                    return err(format!("stream {number} out of order: {line:?}"));
                }
                if !blocks.is_empty() {
                    return err(format!("a stream line follows a block line: {line:?}"));
                }
                declared_counts.push(num(f[2], line)? as usize);
                streams.push(StreamEntry {
                    compressed_offset: num(f[3], line)?,
                    uncompressed_offset: num(f[4], line)?,
                    compressed_size: num(f[5], line)?,
                    uncompressed_size: num(f[6], line)?,
                    check: check_from_name(f[8], line)?,
                    padding: num(f[9], line)?,
                    // Filled in below, once the grouping is known.
                    first_block: 0,
                    block_count: 0,
                    first_block_dict_size: None,
                });
            }
            "block" => {
                // block · stream · block-in-stream · block-in-file · compressed
                // offset · uncompressed offset · total size · uncompressed size ·
                // ratio · check name · check value · header size · block flags ·
                // payload size · memusage · filters
                fields(&f, 16, line)?;
                let owner = num(f[1], line)? as usize;
                if owner == 0 || owner > streams.len() {
                    return err(format!(
                        "block names stream {owner}, {} streams listed: {line:?}",
                        streams.len()
                    ));
                }
                if owner < owners.last().copied().unwrap_or(1) {
                    return err(format!("blocks are not in stream order: {line:?}"));
                }
                let seen_in_stream = owners.iter().filter(|o| **o == owner).count();
                if num(f[2], line)? as usize != seen_in_stream + 1 {
                    return err(format!("block-in-stream out of order: {line:?}"));
                }
                if num(f[3], line)? as usize != blocks.len() + 1 {
                    return err(format!("block-in-file out of order: {line:?}"));
                }

                let stream = &streams[owner - 1];
                let check = check_from_name(f[9], line)?;
                if check != stream.check {
                    return err(format!(
                        "block's check {check:?} differs from its stream's {:?}: {line:?}",
                        stream.check
                    ));
                }
                check_value_length(check, f[10], line)?;

                let total_size = num(f[6], line)?;
                let unpadded_size = num(f[11], line)? + num(f[13], line)? + check.size();
                if (unpadded_size + 3) & !3 != total_size {
                    return err(format!(
                        "derived unpadded size {unpadded_size} does not round to \
                         the listed total size {total_size}: {line:?}"
                    ));
                }

                owners.push(owner);
                dicts.push(dict_from_filters(f[15], line)?);
                blocks.push(BlockEntry {
                    compressed_offset: num(f[4], line)?,
                    uncompressed_offset: num(f[5], line)?,
                    unpadded_size,
                    uncompressed_size: num(f[7], line)?,
                });
            }
            // `name` is the file name, `summary` and `totals` restate what the
            // lines above already carry.
            "name" | "summary" | "totals" => {}
            other => return err(format!("unexpected {other:?} line: {line:?}")),
        }
    }

    for (i, s) in streams.iter_mut().enumerate() {
        let owner = i + 1;
        s.first_block = owners.iter().position(|o| *o == owner).unwrap_or(blocks.len());
        s.block_count = owners.iter().filter(|o| **o == owner).count();
        // Every listing this parses came out of an `xz --list -vv` that read
        // each block header, so there is no unknown dictionary here to spell:
        // a stream with no blocks is an exact zero like any other.
        s.first_block_dict_size = Some(if s.block_count == 0 { 0 } else { dicts[s.first_block] });
        if s.block_count != declared_counts[i] {
            return err(format!(
                "stream {owner} declares {} blocks, {} were listed",
                declared_counts[i], s.block_count
            ));
        }
    }

    let Some((stream_count, block_count, compressed_file_size)) = file_line else {
        return err("no `file` line in the listing");
    };
    if stream_count != streams.len() || block_count != blocks.len() {
        return err(format!(
            "the file line says {stream_count} streams and {block_count} blocks; \
             {} and {} were listed",
            streams.len(),
            blocks.len()
        ));
    }

    let table = SeekTable { compressed_file_size, streams, blocks };
    tiles(&table)?;
    Ok(table)
}

/// The LZMA2 dictionary a `--robot` listing's `filters` column declares.
///
/// The column is `lzma_str_from_filters(LZMA_STR_DECODER |
/// LZMA_STR_GETOPT_LONG)` — `--x86 --lzma2=dict=4MiB` — so the dictionary is
/// `xz`'s own rendering of the one property byte this crate derives
/// `StreamEntry::first_block_dict_size` from, and reading it here keeps the
/// field's oracle the same `xz --list -vv --robot` invocation every other column
/// of the table comes out of. A chain naming no LZMA2 filter declares no
/// dictionary and is zero, which is what the walk reports for it too.
fn dict_from_filters(filters: &str, line: &str) -> Result<u64, OracleError> {
    // xz: XZ12 — the `filters` column is `xz`'s decoder syntax, `dict=` suffixed
    let Some(spec) = filters.split(' ').find_map(|f| f.strip_prefix("--lzma2=")) else {
        if filters.split(' ').any(|f| f == "--lzma2") {
            return err(format!("--lzma2 with no dict= option: {line:?}"));
        }
        return Ok(0);
    };
    let Some(value) = spec.split(',').find_map(|o| o.strip_prefix("dict=")) else {
        return err(format!("--lzma2 with no dict= option: {line:?}"));
    };
    // `str_append_u32` with `OPTMAP_USE_BYTE_SUFFIX`: a decimal count and at
    // most one of the three binary suffixes.
    let (digits, shift) = match value.strip_suffix("KiB") {
        Some(d) => (d, 10),
        None => match value.strip_suffix("MiB") {
            Some(d) => (d, 20),
            None => match value.strip_suffix("GiB") {
                Some(d) => (d, 30),
                None => (value, 0),
            },
        },
    };
    let n: u64 = digits
        .parse()
        .map_err(|_| OracleError(format!("{value:?} is not a dictionary size: {line:?}")))?;
    n.checked_shl(shift)
        .ok_or_else(|| OracleError(format!("{value:?} overflows a dictionary size: {line:?}")))
}

/// Every consistency property the listing claims, checked rather than assumed.
///
/// A table that fails one of these is not a weaker oracle, it is a
/// misunderstanding of the format — and the whole value of comparing the footer
/// walk against this rests on that not being silently true.
fn tiles(t: &SeekTable) -> Result<(), OracleError> {
    // xz: XZ10 — the streams and their padding tile the listing's `file` line
    let mut expected_compressed = 0u64;
    let mut expected_uncompressed = 0u64;

    for (i, s) in t.streams.iter().enumerate() {
        if s.compressed_offset != expected_compressed {
            return err(format!(
                "stream {} starts at {}, expected {expected_compressed}",
                i + 1,
                s.compressed_offset
            ));
        }
        if s.uncompressed_offset != expected_uncompressed {
            return err(format!(
                "stream {} covers uncompressed {}, expected {expected_uncompressed}",
                i + 1,
                s.uncompressed_offset
            ));
        }
        if s.padding % 4 != 0 {
            return err(format!("stream {} padding {} is not a multiple of 4", i + 1, s.padding));
        }
        if s.first_block + s.block_count > t.blocks.len() {
            return err(format!("stream {} names blocks past the end", i + 1));
        }

        // The blocks tile the stream, starting immediately after its header.
        let mut c = s.compressed_offset + STREAM_HEADER_SIZE;
        let mut u = s.uncompressed_offset;
        for b in &t.blocks[s.first_block..s.first_block + s.block_count] {
            if b.compressed_offset != c {
                return err(format!(
                    "block at {} does not follow its predecessor, expected {c}",
                    b.compressed_offset
                ));
            }
            if b.uncompressed_offset != u {
                return err(format!(
                    "block at {} covers uncompressed {}, expected {u}",
                    b.compressed_offset, b.uncompressed_offset
                ));
            }
            c += b.total_size();
            u += b.uncompressed_size;
        }
        if u - s.uncompressed_offset != s.uncompressed_size {
            return err(format!(
                "stream {}'s blocks carry {} uncompressed bytes, the stream declares {}",
                i + 1,
                u - s.uncompressed_offset,
                s.uncompressed_size
            ));
        }

        // What is left between the last block and the footer is the index, which
        // is at least eight bytes and a multiple of four.
        let index_size = s
            .compressed_size
            .checked_sub(c - s.compressed_offset + STREAM_FOOTER_SIZE)
            .ok_or_else(|| OracleError(format!("stream {} is shorter than its blocks", i + 1)))?;
        if index_size < 8 || index_size % 4 != 0 {
            return err(format!(
                "stream {}'s index would be {index_size} bytes, which is not an index",
                i + 1
            ));
        }

        expected_compressed = s.compressed_offset + s.compressed_size + s.padding;
        expected_uncompressed = s.uncompressed_offset + s.uncompressed_size;
    }

    if expected_compressed != t.compressed_file_size {
        return err(format!(
            "the streams and their padding cover {expected_compressed} bytes, \
             the file is {}",
            t.compressed_file_size
        ));
    }
    let listed: usize = t.streams.iter().map(|s| s.block_count).sum();
    if listed != t.blocks.len() {
        return err(format!(
            "the streams claim {listed} blocks between them, the table holds {}",
            t.blocks.len()
        ));
    }
    Ok(())
}

fn fields(f: &[&str], want: usize, line: &str) -> Result<(), OracleError> {
    if f.len() == want {
        Ok(())
    } else {
        err(format!("expected {want} tab-separated fields, found {}: {line:?}", f.len()))
    }
}

fn num(s: &str, line: &str) -> Result<u64, OracleError> {
    s.parse().map_err(|_| OracleError(format!("{s:?} is not a number: {line:?}")))
}

/// The check *name* column, which is what the listing prints instead of the id.
///
/// A check the running `xz` does not implement prints as `Unknown-<id>`, and the
/// listing still exits 0 with complete block lines — `docs/design/xz-invariants.md`, XZ1.
fn check_from_name(name: &str, line: &str) -> Result<Check, OracleError> {
    // xz: XZ1 — an unimplemented check prints as `Unknown-<id>`, the listing still whole
    Ok(match name {
        "None" => Check::None,
        "CRC32" => Check::Crc32,
        "CRC64" => Check::Crc64,
        "SHA-256" => Check::Sha256,
        _ => match name.strip_prefix("Unknown-").map(str::parse::<u8>) {
            Some(Ok(id)) if id <= 0x0f => Check::Unsupported(id),
            _ => return err(format!("unrecognized check name {name:?}: {line:?}")),
        },
    })
}

/// The printed check value is the stored check in hex, so its length is an
/// independent witness for the size the id implies.
///
/// `--check=none` prints `---`, which is the one case with nothing to compare.
fn check_value_length(check: Check, value: &str, line: &str) -> Result<(), OracleError> {
    // xz: XZ7 — the check value's length is the size the check id implies
    if check == Check::None {
        return if value == "---" {
            Ok(())
        } else {
            err(format!("a `none` check printed a value {value:?}: {line:?}"))
        };
    }
    if value.len() as u64 != check.size() * 2 {
        return err(format!(
            "check value {value:?} is {} hex digits, {:?} is {} bytes: {line:?}",
            value.len(),
            check,
            check.size()
        ));
    }
    if !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return err(format!("check value {value:?} is not hex: {line:?}"));
    }
    Ok(())
}
