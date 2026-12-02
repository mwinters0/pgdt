# P48.2 — The rest of the record harvested: notes

Slice 48.2 of [`roadmap-P48-xz-seek-adoption.md`](roadmap-P48-xz-seek-adoption.md). No code. What `xz-seek`'s record
holds beside its decisions, at `28bfc22`: the invariants `xzI1`–`xzI26`, the eight live deficiencies and the three 48.1
found, the figures `F0`–`F5` and the rest of its `measurements.md`, its roadmap's `P5` and sketched items, its inbox,
STATUS, ledger and history. Each invariant and deficiency was read blind against the code — the library
(`vendor/xz-seek/src/`, byte-identical to the archive's), its `tests/`, `harness/`, `fixtures-gen/` and
`xz-seek-cli/` — by a reader given only the code and the entry, and each external claim re-checked against the
sources and binaries it cites. The archive, at `28bfc22`, holds every original text, its path in `CLAUDE.local.md`,
"The `xz-seek` archive".

**Handles are written as 48.1 wrote them**: the archive's `xzI<n>`, `xzKD<k>`, `xzF<k>`, `xzD<k>`, and this repo's
`XZ<n>`, `KD<k>`, `D<k>` and figure ids as they land in 48.3 and 48.5.

## The register's header

`docs/design/xz-invariants.md` opens with this, which carries xzD14's rule (48.1, "What 48.2 inherits"):

```
# `.xz` invariants we rely on

Every entry is a property of something outside this project's control that a decision of the `.xz` addressing layer —
`pgdt-xz-seek` and its three sibling packages — treats as guaranteed: the `.xz` format, what XZ Utils' `xz` prints,
accepts, exits with or encodes, what `liblzma` and its Rust binding do, and what `xz4rust` does. Each records the
claim, the source that proves it, what it was verified against, and how to re-verify it.

**This is [`runtime-invariants.md`](runtime-invariants.md)'s sibling, not part of it**: that file is the environment a
run meets, this one a file format and the two decoders the layer links, which move on their own schedule. **Walk this
file when a new XZ Utils, `liblzma` crate or `xz4rust` release lands**: diff each cited source file between the old
and new tags first, a line number being trustworthy only while its region is unchanged, then run each entry's
`Re-verify`. Two XZ Utils builds are in play and need not be one version: the system `xz`, which is the oracle, and
the copy `liblzma-sys` vendors and builds, which is the decoder, unless `pkg-config` finds a system `liblzma` it
prefers. An entry about one says which.

**What earns no entry**: `xz`'s canonical block headers, which `every_real_header_in_the_corpus_re_emits_byte_for_byte`
re-checks on every test run, and a constant of the format that no site's arithmetic rests on. A format fact a site
computes with (XZ7, XZ15, XZ26) is an entry, proved from `xz-file-format.txt`, and walked at a format revision rather
than at a release.

**A site relying on an entry carries an `xz: XZ<n>` comment**, in a `.rs` file of the four packages, and the entry's
"Relied on by" names that site's function in a code span; `scripts/xz_invariants.py` holds the two to each other both
ways, as `scripts/timescaledb_invariants.py` holds `TS<n>`. A decision resting on an entry is cited by its `D<k>`.

Sources: XZ Utils as `liblzma-sys` vendors it, `~/.cargo/registry/src/*/liblzma-sys-<version>/xz/`, the `liblzma`
binding and `xz4rust` beside it, present wherever the crate has been built; the format specification is that tree's
`doc/xz-file-format.txt`. **Identifiers are `XZ<n>`**, allocated on discovery and never reused; **`XZ1`–`XZ26` are
allocated**, a struck entry's number spent with it.
```

xzD14 named the header-length formula among the constants earning no entry, while the archive's own `xzI26` was that
formula with four sites computing from it. The header keeps the half of the rule that binds — canonical headers, and a
constant nothing computes with — and admits a format fact a site's arithmetic rests on.

## The invariants

**All twenty-six are kept**, `xzI<n>` becoming `XZ<n>`: each is still relied on by a site, and each external claim
re-checked against XZ Utils 5.8.4 (the system `xz`), the 5.8.3 tree `liblzma-sys` 0.4.8 vendors (byte-identical to
upstream's `v5.8.3` tag in every cited file), `liblzma` 0.4.8 and `xz4rust` 0.2.3, the versions the workspace still
locks. What the read changed:

| Archive | Here | What the read changed |
|---|---|---|
| xzI1 | XZ1 | Its `Unknown-5` re-verify ran without `-vv`, so it printed no block line and counted the `file` and `totals` lines; it takes `-vv` |
| xzI2 | XZ2 | `message_warning` is `coder.c:1003`, not 1002 |
| xzI3 | XZ3 | The default memory limit rests on `-9`'s being the largest preset; only the fixture rests on "regardless of input size". Its re-verify needs no file |
| xzI4 | XZ4 | `bench::compress` relies on it too, the bench corpus's `-T4` being for its declared sizes |
| xzI5 | XZ5 | Its proof was a dated history entry of the archive's; it is now the block-level differential every test run re-takes |
| xzI6 | XZ6 | "All twenty-nine files" is thirty; stated as the whole corpus |
| xzI7 | XZ7 | |
| xzI8 | XZ8 | |
| xzI9 | XZ9 | The check comparison returns at `block_decoder.c:192`, not 190. `tests/walk.rs` cites it for container damage, which is XZ11's (48.3 retags it) |
| xzI10 | XZ10 | A `name` line precedes `file`; `bench::block_count` cites it for a listing without `-vv`, outside its scope (48.3) |
| xzI11 | XZ11 | Its proof gave the flattening to `xz/list.c`, which prints the code it received; it is `liblzma`'s `common/file_info.c`, `hide_format_error`. "Collapses all three" is false: reserved stream-flag bits pass through as `LZMA_OPTIONS_ERROR`, which `xz` prints as "Unsupported options" |
| xzI12 | XZ12 | |
| xzI13 | XZ13 | |
| xzI14 | XZ14 | The pool's workers are the parallel decode it names: `Pool::spawn` starts them at `std`'s default stack |
| xzI15 | XZ15 | The cross-check it credits to `a_block_s_check_ends_at_its_unpadded_size` is `harness::oracle::parse`'s, which that test reaches; `decode.rs` reads the tail in chunks, not one pass; `block::parse` derives the payload length always, comparing it where the header declares one |
| xzI16 | XZ16 | |
| xzI17 | XZ17 | "All 87 intact blocks" is stale (345 with `bulk-blocks.xz`); stated as every intact block of the corpus |
| xzI18 | XZ18 | Its re-verify takes the direct test, `a_chain_that_holds_bytes_back_drains_through_a_buffer_narrower_than_the_tail` |
| xzI19 | XZ19 | `XzInnerDecoder::reset` clears the state, counters, block and index state and `temp`, not the LZMA state; the dictionary's positions live on the buffer, the sibling field. The conclusion stands |
| xzI20 | XZ20 | |
| xzI21 | XZ21 | D260's "`2` the unsupported check alone" is not what the binary does (KD217); the invariant stands |
| xzI22 | XZ22 | Its third `sed` printed to the end of the file; bounded |
| xzI23 | XZ23 | `mixed-dict-blocks.xz` is not built with the entry's command but with 64 KiB and 1 MiB chains; the command stays the claim's demonstration, the fixture named apart |
| xzI24 | XZ24 | Line drift: the 4096 floor is `lz_decoder.c:249-255`, `lzma_alloc` honours the allocator at `common.c:39-50`, and `xz4rust`'s dictionary `vec!` this crate reaches is `decoder.rs:2127` |
| xzI25 | XZ25 | |
| xzI26 | XZ26 | |

**"Relied on by" is rewritten in each** to the `D<k>` entries of 48.1 and to the functions that will carry an
`xz: XZ<n>` marker. A site is a function, as `timescaledb_invariants.py` resolves one; where the archive named a
constant, the function computing with it is the site. The archive's comments citing an `I<n>` are retagged and, where
the enclosing function is not a site below, re-pointed or dropped by 48.3.

### The entries

As they land in `xz-invariants.md`, after its header, in this order and separated by `---` as the sibling registers
are. Paths are the moved packages': `pgdt-xz-seek` (library), `pgdt-xz-seek-harness`, `pgdt-xz-seek-fixtures`,
`pgdt-xz-seek-cli`, the corpus in `crates/pgdt-xz-seek-fixtures/generated/` (written `$GEN` below). `X` is
`~/.cargo/registry/src/*/liblzma-sys-0.4.8/xz` and `R` is `~/.cargo/registry/src/*/xz4rust-0.2.3/src` wherever a
re-verify names them. "Verified against" is 2026-12-02's read in every entry, so the entries say it once: **XZ Utils
5.8.4** for what `xz` prints, accepts, exits with or encodes, **XZ Utils 5.8.3 as `liblzma-sys` 0.4.8 vendors it under
`liblzma` 0.4.8** for what the decoder does, **`xz4rust` 0.2.3** where an entry says so, and the 5.8.3 format
specification for the format.

```
## XZ1 — `xz --list -vv --robot` prints a block line per block, offsets file-absolute

**Claim.** Each block is one tab-separated `block` line: stream number, block-in-stream, block-in-file, compressed
offset, uncompressed offset, total size, uncompressed size, ratio, check name, check value, header size, block flags,
payload size, memusage, filter chain. Offsets are absolute in the file — a one-stream file's first block lists at 12,
after the stream header. A `stream` line ends in the padding that *follows* that stream. A check the running `xz` does
not implement prints as `Unknown-<id>` and the listing still exits 0, its block lines complete, the stored check value
included.

**Proof.** Observed over the corpus, cross-read against `src/xz/list.c`.

**Scope limit.** `--robot` is documented stable within a major release line: a field appended at a line's end
survives a positional read, a reordering does not.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D221" — the table oracle is a field-for-field diff against this listing;
`oracle::parse` and `check_from_name` (`pgdt-xz-seek-harness`'s `oracle.rs`);
`the_walk_is_the_oracle_s_table_for_every_fixture_xz_can_list`.
**Re-verify:** `cargo run -q -p pgdt-xz-seek-fixtures >/dev/null; xz --list -vv --robot $GEN/many-streams.xz | grep
^block; xz --list -vv --robot $GEN/reserved-check.xz | grep ^block | grep -c Unknown-5` (one per block).
```

```
## XZ2 — `xz` decodes a stream whose check type it does not support, with a warning

**Claim.** Given a stream declaring a reserved check id, `xz -dc` emits the uncompressed bytes and exits 2, a warning
("Unsupported type of integrity check; not verifying file integrity"), rather than refusing. A *supported* check that
fails is a hard error.

**Proof.** `src/xz/coder.c`: line 871 sets `LZMA_TELL_UNSUPPORTED_CHECK`, 1003 issues `message_warning`, 1270 is
`const bool stop = ret != LZMA_UNSUPPORTED_CHECK`. Observed over `reserved-check.xz`: all 65,536 bytes, the warning,
status 2.

**Scope limit.** Says nothing of a check `xz` implements and finds wrong.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D241" and "D261" — Full refuses such a block where Streaming decodes it as
xz does, and the binary warns as xz does; `BlockDecode::start_chunked`, the only raise site of
that variant; `plaintext_for`, which takes status 2 as delivered bytes; `touches_unsupported_check`;
`reserved_check_decodes_with_a_warning`.
**Re-verify:** `cargo test -q -p pgdt-xz-seek-fixtures reserved_check_decodes_with_a_warning; grep -n
"TELL_UNSUPPORTED_CHECK\|LZMA_UNSUPPORTED_CHECK" $X/src/xz/coder.c`.
```

```
## XZ3 — `xz -9` declares a 64 MiB dictionary whatever the input's size, and no preset declares more

**Claim.** The LZMA2 property byte `xz -9` writes encodes 64 MiB even for an input far smaller; the encoder does not
shrink the declared dictionary to fit. `-9`'s is the largest any preset declares.

**Proof.** Observed: 100 KB of random bytes and 70 MB of zeros under `xz -9 -T1` both declare property byte `0x1c`,
64 MiB.

**Scope limit.** Preset-specific; says nothing of `--lzma2=dict=` given explicitly.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D236" — the default memory limit admits every preset, `-9` included; `default`
(Builder's, the default limit's one reader); `build_into`, whose `large-dict.xz` is a 100 KB file declaring 64 MiB;
`a_dictionary_over_the_limit_is_refused_before_anything_is_built`.
**Re-verify:** `head -c 100000 /dev/urandom | xz -9 -T1 -c | od -An -tx1 -j 12 -N 5` (`02 00 21 01 1c`).
```

```
## XZ4 — the threaded encoder declares both sizes in a block header, and `-T1` neither

**Claim.** `xz -T<n>`, `n > 1`, writes the Compressed and Uncompressed Size fields into every block header — flags
`cu`, header size 16 — where `-T1` over the same input writes neither: `--`, 12.

**Proof.** Observed: `header-declared-sizes.xz` (`-T4`) lists `16 cu` on every block, `many-blocks.xz` (`-T1`) `12 --`.
The koji multistream download is `--`.

**Scope limit.** What the encoder chooses to write; a decoder must accept both forms.

**Verified against:** the header's versions.
**Relied on by:** `build_into`, whose `header-declared-sizes.xz` is the corpus's one producer of the header parse's
declared-size branch; `bench::compress`, whose `-T4` gives the bench corpus declared sizes as a threaded producer's
file has; `the_declared_sizes_are_held_to_what_the_index_recorded`, the branch's own test.
**Re-verify:** `xz --list -vv --robot $GEN/header-declared-sizes.xz | grep ^block | cut -f12,13`; the same over
`many-blocks.xz`.
```

```
## XZ5 — `liblzma`'s safe raw decoder consumes exactly one block payload, and verifies nothing

**Claim.** `Stream::new_raw_decoder(&Filters)`, over a chain built from a block header's own property bytes, decodes
exactly that block's compressed payload and reports `Status::StreamEnd` at its last byte. It verifies no check and
knows nothing of block padding. About an intact payload: a corrupt one may never report `StreamEnd` (XZ8).

**Proof.** Observed: byte-identical to `xz -dc` at every block's range, and to `xz4rust`'s output, re-taken on every
test run by `every_block_in_the_corpus_decodes_to_the_bytes_xz_produces`. `liblzma`'s `stream.rs:405` is
`new_raw_decoder`.

**Scope limit.** The safe API only; the FFI `lzma_block_decoder` frames differently.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D227" and "D269" — the seam fits liblzma natively, and the check is this
crate's under either backend; `Liblzma::new`, `Liblzma::decode`; `BlockDecode::fill`, which keeps padding and check
from the seam.
**Re-verify:** `cargo test -q -p pgdt-xz-seek --lib every_block_in_the_corpus_decodes_to_the_bytes_xz_produces`.
```

```
## XZ6 — `xz` compresses deterministically, threaded encoding with an explicit block size included

**Claim.** For a fixed input and options `xz` writes byte-identical output on every run, under `-T1` and, given an
explicit `--block-size`, under `-T4`: the option, not thread scheduling, fixes the block boundaries.

**Proof.** Observed: `the_recipes_are_deterministic` builds the whole corpus a second time and compares every file byte
for byte, `header-declared-sizes.xz` being its `-T4` member.

**Scope limit.** Says nothing of `-T0`, or of threaded encoding with no explicit `--block-size`; the corpus uses
neither.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D276" — the corpus is generated rather than committed, its stamp recording the
xz version; `ensure_corpus`; `bench::compress`, which compresses every bench fixture `-T4` with an explicit
`--block-size`.
**Re-verify:** `cargo test -q -p pgdt-xz-seek-fixtures the_recipes_are_deterministic`.
```

```
## XZ7 — a check field's size follows from its id, and only four ids are assigned

**Claim.** The format sizes a stream's check field from its id in groups of three, doubling: `4 << ((id - 1) / 3)`
bytes for every id but `0x00`, whose check is empty. Only `0x00` (none), `0x01` (CRC32), `0x04` (CRC64) and `0x0A`
(SHA-256) are assigned; the rest are reserved, so `0x05` is an eight-byte check no `xz` implements.

**Proof.** `src/liblzma/check/check.c:69`, `check_sizes[]`, that table verbatim. Observed: a CRC64 stream patched to
`0x05` passes `xz -t` with the warning, every size the index checks unmoved.

**Scope limit.** A format revision assigning `0x05` leaves the size and moves `reserved-check.xz` to another reserved
id of its class.

**Verified against:** the header's versions.
**Relied on by:** `Check::size`, so a stream carrying an unsupported check is recorded rather than refused;
`patch_check_id`, which patches within a size class so every offset stays as xz wrote it;
`check_value_length` and `oracle::parse`, which derive the unpadded size from the id.
**Re-verify:** `xz -t $GEN/reserved-check.xz; echo $?` (2); `sed -n '69,79p' $X/src/liblzma/check/check.c`.
```

```
## XZ8 — a corrupt block payload does not reliably surface as an error

**Claim.** A damaged LZMA2 payload fed to `Stream::new_raw_decoder` reaches the caller two ways. Most damage is
`Err(Error::Data)`; damage leaving the decoder wanting more input than the block has is `Ok(Status::Ok)` and then
`Ok(Status::MemNeeded)`, a success value, the binding mapping `LZMA_BUF_ERROR` there and having no `Error` for it. The
`Data` half is LZMA2's chunk framing: a chunk's declared sizes are checked as it ends. 5.8.4 hands a sub-decoder at
most one byte past a chunk's declared size, which brings the `Data` half forward without removing the other: a chunk
declared past the payload's end still starves.

**Proof.** `liblzma`'s `src/stream.rs:1327`, `LZMA_BUF_ERROR => Ok(Status::MemNeeded)`; `Error` at 177 has no `Buf`.
`src/liblzma/lzma/lzma2_decoder.c` 99, 114, 156, 175, 186 are the framing's refusals; 5.8.4's `in_limit` is 168–188.

**Scope limit.** The mapping is the binding's and can move in a `liblzma` crate release with no XZ Utils release
behind it; the framing is the format's. A chunk is at most 2 MiB uncompressed, which bounds a derail's run.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D245" — BlockDataError means the block did not decode, not that the coder
derailed; `BlockDecode::read`, which concludes from progress against a payload of known length, never from the
return code; `Liblzma::decode`, which passes the binding's success value through as progress.
**Re-verify:** `grep -n 'LZMA_BUF_ERROR' ~/.cargo/registry/src/*/liblzma-0.4.8/src/stream.rs`.
```

```
## XZ9 — `xz` reports a failed check and an undecodable payload identically

**Claim.** A block whose check does not match and one whose payload will not decode both reach `xz` as
`LZMA_DATA_ERROR`, printed "Compressed data is corrupt". The emitted byte count does not tell them apart either: a data
error raised after a block's last byte, as LZMA2 raises one on an unconsumed chunk, emits as many bytes as a check
failure on that block.

**Proof.** `src/liblzma/common/block_decoder.c` returns `LZMA_DATA_ERROR` from the check comparison (192) and the
declared-size comparison (141), and passes its sub-decoder's through; `src/xz/message.c:814` (821 in 5.8.4) maps the
one code to the one string; `lzma2_decoder.c:186` (207) is the unconsumed-chunk refusal, after the chunk's output.

**Scope limit.** About `xz`'s reporting; the distinction itself is this crate's, from a signal taken before the check
is computed. Which of the two a damaged payload lands on is XZ13.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D270" — xz cannot referee the taxonomy, so a damaged fixture's expected
variant comes from the recipe that damaged it; `each_corrupt_payload_fixture_is_refused_the_way_its_flip_point_requires`;
`a_flipped_bit_in_a_stored_chunk_is_a_check_failure`; `a_flipped_bit_in_a_coded_chunk_is_a_data_error_under_every_state`.
**Re-verify:** `sed -n '185,195p' $X/src/liblzma/common/block_decoder.c; sed -n '813,815p' $X/src/xz/message.c;
cargo test -q -p pgdt-xz-seek --lib decode::tests::each_corrupt_payload_fixture`.
```

```
## XZ10 — the robot listing groups its lines, and its `file` line is the file's size

**Claim.** In one `xz --list -vv --robot` listing a `name` line and then the `file` line come first, then **every**
`stream` line, then **every** `block` line, then `summary` and `totals`, never interleaved. The `file` line's
compressed size is the file's size on disk, stream padding included; a `stream` line's runs from its header through its
footer, excluding the padding after it, so a successor starts at offset + size + padding.

**Proof.** Observed over the corpus, and enforced on every listing the oracle parses.

**Scope limit.** XZ1's `--robot` stability; says nothing of `--list` without `-vv`, which prints no `block` lines.

**Verified against:** the header's versions.
**Relied on by:** `oracle::parse`, which refuses a stream line after a block line and fills a stream's first block
from the block lines once the listing is read; `tiles` and `table_for`, which hold the streams and padding to the
file line and that to stat.
**Re-verify:** `cargo test -q -p pgdt-xz-seek --test oracle`.
```

```
## XZ11 — the footer decoder tells a missing footer from a damaged one, and `xz --list` does not

**Claim.** `lzma_stream_footer_decode` returns `LZMA_FORMAT_ERROR` when the `YZ` magic is absent, before computing the
CRC32, `LZMA_DATA_ERROR` when the magic is present and the CRC32 does not match, and `LZMA_OPTIONS_ERROR` for reserved
stream-flag bits. `xz --list` reports a missing magic, a damaged CRC32 and every truncation alike, as "Compressed data
is corrupt"; reserved flag bits reach it as `LZMA_OPTIONS_ERROR`, "Unsupported options".

**Proof.** `src/liblzma/common/stream_flags_decoder.c` 65–67, 72–74, 79–80, and the header decoder's comment: *"Verify
the CRC32 so we can distinguish between corrupt and unsupported files."* The flattening of the first two is
`src/liblzma/common/file_info.c`, `hide_format_error` (213–220, applied to the footer at 376), not `xz/list.c`, which
prints the code it receives. Observed: `truncated-footer.xz`, `truncated-index.xz`, `truncated-block.xz`,
`corrupt-footer.xz` and `corrupt-index.xz` all print the one string and exit 1.

**Scope limit.** The footer and header decoders, not the index decoder's own partition; `xz -dc` does separate a
truncation (`LZMA_BUF_ERROR`), a signal a backward walk never sees. No fixture carries reserved flag bits.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D217" — Truncated and IndexInconsistent divide at the footer magic, a line
no differential can check; `Walk::step`, whose footer arm reads the magic before the CRC32; `missing_end`;
`stream_flags`.
**Re-verify:** `sed -n '60,90p' $X/src/liblzma/common/stream_flags_decoder.c; sed -n '205,225p'
$X/src/liblzma/common/file_info.c; for f in truncated-footer corrupt-footer truncated-index corrupt-index; do xz --list
"$GEN/$f.xz"; done`.
```

```
## XZ12 — the robot block line's `filters` column is `xz`'s decoder syntax

**Claim.** The sixteenth field is `lzma_str_from_filters(LZMA_STR_DECODER | LZMA_STR_GETOPT_LONG)`: one `--name` per
filter, space-separated, in header order, only decoder-relevant options after `=`, comma-separated — `dict` for LZMA2,
`dist` for delta, `start` for the BCJ family, a zero `start` omitted. An integer prints with `KiB`, `MiB` or `GiB` where
it divides exactly: `--x86 --lzma2=dict=4MiB`, `--delta=dist=4 --lzma2=dict=4MiB`. The names are `delta`, `x86`,
`powerpc`, `ia64`, `arm`, `armthumb`, `sparc`, `arm64`, `riscv`, `lzma2`, ids `0x03`–`0x0b` and `0x21`.

**Proof.** `src/xz/list.c:585` passes those two flags; `src/liblzma/common/string_conversion.c` holds
`filter_name_map[]`, LZMA2's `strfy_decoder = 2`, BCJ's `OPTMAP_NO_STRFY_ZERO` and `str_append_u32`'s suffix loop.
Observed over `filter-x86.xz`, `filter-delta.xz`, `large-dict.xz`, `header-declared-sizes.xz`.

**Scope limit.** The column's content (XZ1 is its position); a filter a future `xz` does not know fails the listing.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D221" — the table's `first_block_dict_size` reads the first block line's
filters column; `every_header_in_the_corpus_is_the_one_xz_reports`, the only evidence the chain was cut from the
header at the right offsets; `dict_from_filters`, which undoes the suffix loop.
**Re-verify:** `cargo test -q -p pgdt-xz-seek --lib block::; cargo test -q -p pgdt-xz-seek --test oracle --test walk;
xz --list -vv --robot $GEN/filter-delta.xz | grep ^block | head -1 | cut -f16`.
```

```
## XZ13 — LZMA2 stores an incompressible chunk verbatim, and a coded chunk must end on a zero code word

**Claim.** The encoder falls back to an **uncompressed** chunk — control byte `0x01` or `0x02` — wherever compressing
would not pay, which for random bytes is every chunk; its data is the plaintext, at most 65,536 bytes, and the decoder
accounts its declared size exactly, so **a bit flipped in a stored chunk changes the output and nothing else**, the
check being the only thing that notices. A coded chunk is accepted only if the sub-decoder returns `LZMA_STREAM_END`,
needing the declared output produced **and** the range coder's code word zero, its declared compressed size then
consumed, so **a bit flipped in a coded chunk fails with probability 1 − 2⁻³²**.

**Proof.** `src/liblzma/lzma/lzma2_decoder.c` 195 (`SEQ_COPY`'s `dict_write`), 181, 186; `lzma/lzma_decoder.c:672`,
`rc_is_finished`. 5.8.4's lines are 216, 202, 207, the coded half tightened by XZ8's one-byte limit. The encoder half
is observed: `corrupt-payload-check.xz`'s first chunk is `01`, stored.

**Scope limit.** Says nothing of when an encoder chooses a stored chunk beyond incompressible input, which is why the
recipe is checked rather than assumed; the 2⁻³² is the range coder's, not any one flip's.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D234" — a fault is classed by phase and position; `build_into`'s
`corrupt-payload-check.xz` and `corrupt-payload-derail.xz`, a producer for each of BlockCheckFailed and
BlockDataError; `stored_chunk_byte`; `coded_chunk_byte`;
`the_corrupt_payload_pair_stops_where_its_two_verdicts_require`.
**Re-verify:** `cargo run -q -p pgdt-xz-seek-fixtures >/dev/null; od -An -tx1 -j 24 -N 3
$GEN/corrupt-payload-check.xz` (`01` first); `sed -n '178,198p' $X/src/liblzma/lzma/lzma2_decoder.c; sed -n
'668,676p' $X/src/liblzma/lzma/lzma_decoder.c; cargo test -q -p pgdt-xz-seek --lib
decode::tests::each_corrupt_payload_fixture`.
```

```
## XZ14 — `xz4rust`'s `no_unsafe` costs nothing at decode time and 32–40 KB of stack at construction

**Claim.** Against `xz4rust` 0.2.3. The off-by-default `no_unsafe` feature changes three things, none in the decode
loop: it turns on `deny(unsafe_code)`; `XzDecoder::in_heap_with_alloc_dict` constructs the decoder and moves it into
its `Box` rather than writing a `Box::new_uninit`, which the crate's own comment says needs 32–40 KB of stack, once per
decoder; and `XzStaticDecoder::init_or_reset_at_address`, a `pub const unsafe fn` this crate never calls, ceases to
exist. Its other `unsafe` is commented out.

**Proof.** `R/lib.rs:4`; `R/decoder.rs` 2130–2147 the `no_unsafe` constructor, 2149–2184 the other, 1966 the gated
function.

**Scope limit.** Says nothing of throughput; the stack figure is the crate's estimate, not one taken here.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D230" — no_unsafe is on because it is free; `Xz4rust::new` and `take_spare`,
each constructing a decoder; `Pool::spawn`, whose workers start at std's default 2 MiB stack, which a pool configured
with a small stack would not be.
**Re-verify:** `sed -n '4p' R/lib.rs; sed -n '2130,2185p' R/decoder.rs; grep -rn 'unsafe' R/*.rs`.
```

```
## XZ15 — a block is header · compressed data · padding · check, and Unpadded Size excludes the padding

**Claim.** Block Padding is 0–3 null bytes making the block a multiple of four and sits **between** the compressed
data and the check. The index's Unpadded Size is header, compressed data and check, without the padding, and is at
least five. From a block's offset, with `total_size` the unpadded size rounded up to four: header `.. + header_size`;
data `+ header_size .. + unpadded_size - check_size`; padding `.. + total_size - check_size`; check `.. + total_size`.
The next block begins at `+ total_size`.

**Proof.** `doc/xz-file-format.txt`: §3's diagram, §3.3, §3.4, and §4.3.1 with its floor of five and its note that
random access "requires calculating the actual size of the Blocks by rounding Unpadded Sizes up to the next multiple
of four".

**Scope limit.** The layout; the check's size is XZ7. A format revision adding or reordering a block field is what
falsifies it, and would invalidate every offset this crate computes inside a block. Non-null padding being
`IndexInconsistent` is a decision of ours.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D221" and "D224"; `BlockEntry::total_size`; `SeekTable::validate`, which sums
`total_size()` to reach the next block; `walk::index`, holding the floor; `Walk::step` and `assemble`, which derive a
stream's start and each block's offset from rounded unpadded sizes; `block::parse`, which derives the data's length;
`BlockDecode::fill`, which reads padding and check behind the payload; `trailer`, which writes the layout for the
xz4rust arm; `oracle::parse`, whose `(unpadded + 3) & !3 == total_size` holds it to xz's listing; `requests`
(`walklog.rs`).
**Re-verify:** `sed -n '476,481p;626,646p;713,731p' $X/doc/xz-file-format.txt; cargo test -q -p pgdt-xz-seek --lib
table::tests::total_size_rounds_the_unpadded_size_up_to_four`.
```

```
## XZ16 — `xz4rust` refuses an empty input slice, whatever the output slice holds

**Claim.** Against `xz4rust` 0.2.3. `XzDecoder::decode(&[], out)` is `Err(XzError::NeedsLargerInputBuffer)` for any
`out`, an empty one included, fresh or mid-block: the second guard at the top of `XzInnerDecoder::decode`.
`should_buffer_error` raises the same variant on a no-progress call when neither buffer grew, reset by any call making
progress, so a caller treating no progress as fatal never meets it.

**Proof.** `R/decoder.rs` 3045–3047, and 3011–3032 for the heuristic; confirmed by running it a quarter of the way into
a real block's payload.

**Scope limit.** `liblzma` answers an empty slice with no progress (XZ5); an empty *output* slice is XZ17.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D233" — the seam takes either slice empty and the xz4rust arm pays for it;
`Xz4rust::decode`, which never forwards an empty input; `push_trailer`, the call that takes its place once the payload
is spent.
**Re-verify:** `sed -n '3036,3050p' R/decoder.rs; cargo test -q -p pgdt-xz-seek --lib
backend::tests::xz4rust_refuses_an_empty_input_slice_and_tolerates_an_empty_output_one`.
```

```
## XZ17 — an empty output slice is no error to `xz4rust`, and makes no progress mid-block

**Claim.** Against `xz4rust` 0.2.3. `XzDecoder::decode(payload, &mut [])` mid-block is
`Ok(XzNextBlockResult::NeedMoreData(0, 0))`: nothing consumed, nothing produced, not the stream's end. `decode.rs` meets
it only positionally: it offers an empty output slice once the block's output is complete, where every intact block of
the corpus has already consumed its payload, so the block's last call is `decode(&[], &mut [])`, XZ16's case.

**Proof.** Observed over `many-blocks.xz` block 0, a quarter of its payload in. The payload being spent first is
measured over the corpus, not proven.

**Scope limit.** A block whose LZMA2 framing left bytes after its last output byte would reach the empty-output path
mid-payload, which the decode loop calls a data error; the format allows one and no `xz` writes one.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D233"; `Xz4rust::decode`, passing an empty output through unchanged; `push_trailer`;
`BlockDecode::read`, which treats a call moving nothing as fatal.
**Re-verify:** `cargo test -q -p pgdt-xz-seek --lib
backend::tests::xz4rust_refuses_an_empty_input_slice_and_tolerates_an_empty_output_one; cargo test -q -p pgdt-xz-seek
--lib decode::tests::every_block_in_the_corpus_decodes_to_the_bytes_xz_produces`.
```

```
## XZ18 — `xz4rust`'s BCJ filter holds a bounded tail back, released by later calls carrying output room

**Claim.** Against `xz4rust` 0.2.3. A BCJ filter buffers up to 16 bytes of decoded output, `BcjFilterState::buf`, and
emits only what the call's output room takes, answering `NeedMoreData` while any remain. The tail is released at the
end of the *block*, when the inner filter answers `EndOfDataStructure`, and what it needs then is output room, not
input: the drain is `run`'s first branch. Three BCJ slots, so 16 bytes a BCJ filter in the chain.

**Proof.** `R/bcj.rs`: `buf: [u8; 16]` (23), `flush` (65), the drain (87), `self.filtered = self.size` (140); three
slots at `R/decoder.rs` 2289–2295. Observed over `filter-x86.xz`, its last 15 bytes held through a one-byte output.

**Scope limit.** `liblzma` releases a BCJ tail inside the call ending the block; Delta holds nothing. The 16 is a
private field's length, so a release widening it moves the bound, not the shape.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D233" — with XZ16 refusing an input-free call, the block's last bytes come out
only through the trailer push; `push_trailer`, resumable through its offset into the trailer; `BlockDecode::read`,
which re-enters it with an empty input.
**Re-verify:** `grep -n "filtered = self.size\|fn flush\|buf: \[u8; 16\]" R/bcj.rs; cargo test -q -p pgdt-xz-seek
--lib a_chain_that_holds_bytes_back_drains_through_a_buffer_narrower_than_the_tail`.
```

```
## XZ19 — `XzDecoder::reset()` keeps the dictionary buffer, and `alloc_dict` reuses one large enough

**Claim.** Against `xz4rust` 0.2.3. `XzDecoder::reset()` forwards to `XzInnerDecoder::reset`, which clears the decoder's
state, counters, block and index state and `temp`; the dictionary buffer and its positions are `XzDecoder`'s sibling
field, which the call never reaches, so a reset decoder still owns its allocation. `alloc_dict`, which a new block's
chain drives, sets `dict_size` and returns without allocating when the buffer in hand is at least as large as the
declared dictionary. So a reset decoder re-driven asks the allocator for nothing, where a new one asks for
`vec![0u8; dict]`.

**Proof.** `R/decoder.rs`: 2230–2232 `reset`, 2071 the `dictionary_buffer` field, 3101–3113 the inner reset,
1371–1374 the early return. Observed: the reuse build decodes the whole differential corpus identically.

**Scope limit.** `liblzma` allocates inside the C library and has no such entry point; whether the saving is worth
having is `xzseek-decoder-reuse`; a larger declared dictionary allocates as a new decoder does.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D232"; `take_spare`, under `--cfg pgdt_xz_seek_decoder_reuse`, the arm
`xzseek-decoder-reuse` prices the shipped seam against, which without this would do the same work as it.
**Re-verify:** `sed -n '2228,2233p;1367,1377p;3101,3113p' R/decoder.rs; RUSTFLAGS="--cfg pgdt_xz_seek_decoder_reuse"
cargo test -p pgdt-xz-seek --features xz4rust`.
```

```
## XZ20 — `xz`'s size-suffix grammar is base-2, and stops at gigabytes

**Claim.** Every size-valued option parses through `str_to_uint64` (`src/xz/util.c`): leading blanks skipped; `max`,
the option's own maximum; or decimal digits then an optional suffix, one of `k`, `m`, `g` in either case, optionally
followed by exactly `i`, `iB` or `B`. All three are base-2 — `1kB` is 1024 — and there is no `t` or `p`; anything else
is `Invalid multiplier suffix`, naming `KiB`, `MiB` and `GiB`.

**Proof.** `src/xz/util.c`, `str_to_uint64` (101), whose comment drops base-10 as of "little need"; 5.8.4 changes only
how the offending text is printed. Observed: `--block-size=1TiB` is refused, naming the three.

**Scope limit.** Says nothing of an option's own bounds or of non-size options.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D259" — the binary's grammar is a strict superset, adding t and p base-2; an
upstream kB of 1000 or a T of 10¹² breaks that silently and towards wrong bytes; `parse_magnitude`.
**Re-verify:** `sed -n '/^str_to_uint64/,/^error:/p' $X/src/xz/util.c; echo hi | xz -T1 --block-size=1TiB -c 2>&1 |
head -2`.
```

```
## XZ21 — `xz` has exactly three exit statuses, and its status is monotone

**Claim.** `E_SUCCESS 0`, `E_ERROR 1`, `E_WARNING 2` (`enum exit_status_type`, `src/xz/main.h`), "the same as used by
gzip and bzip2". `set_exit_status()` is `if (exit_status != E_ERROR) exit_status = new_status;`, so a warning never
downgrades an error. `--no-warn` (`set_exit_no_warn`) and `-q` (`message_verbosity_decrease`) are independent: one
governs the status, the other the message.

**Proof.** `src/xz/main.h`, `src/xz/main.c`, `src/xz/args.c` (431, 435); 5.8.4 identical in each cited region.

**Scope limit.** Signals exit by the shell's convention; which conditions are warnings is per condition.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D260" — three codes with their meanings and the monotonicity, `-q` and `-Q` on
separate axes; `report::fail`; `report::warn`.
**Re-verify:** `sed -n '/enum exit_status_type/,/};/p' $X/src/xz/main.h; sed -n '/^set_exit_status/,/^}/p'
$X/src/xz/main.c`.
```

```
## XZ22 — `xz` 5.8 is threaded by default, 1400 MiB is its 32-bit ceiling, and its decompression limit is soft

**Claim.** `xz` 5.8.3 and 5.8.4 default to `-T0`, decompression included (`hardware_init()` ends in
`hardware_threads_set(0)`). The default multithreaded-decompression limit is `total_ram / 4`, lowered to any
`RLIMIT_DATA`, `RLIMIT_AS` or `RLIMIT_VMEM` less 64 MiB; **1400 MiB is not it** but `mem_ceiling`, applied only where
`SIZE_MAX == UINT32_MAX`. That limit is soft: it reduces the thread count, and where one thread still exceeds it, one
thread is used and the limit ignored.

**Proof.** `src/xz/hardware.c`, identical in 5.8.4, `memlimit_mtdec`'s declaration documenting the soft limit;
observed, `xz --info-memory` printing the RAM fraction under "Default for -T0" on a 64-bit build.

**Scope limit.** Not the compression limit; the RAM fraction is machine-dependent, so the formula is the invariant.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D263" and "D252" — `--threads` defaults to every core, `--budget`'s 1400 MiB
is xz's 32-bit ceiling and not its `-T0` default, and a plan too small for one worker clamps to one and reports
`fits()` false, as xz's soft limit does; `resolve_workers`; `RangePlan::derive`.
**Re-verify:** `sed -n '/^hardware_init/,/^}/p' $X/src/xz/hardware.c; xz --info-memory; grep -n -B2 -A6 'soft limit'
$X/src/xz/hardware.c | head -20`.
```

```
## XZ23 — a stream's blocks share one filter chain unless the producer changes it, and `xz` can

**Claim.** `liblzma`'s stream encoders hold **one** chain for a stream and reuse it for every block — the threaded
encoder hands each worker a copy of the same — so an ordinary `xz` invocation declares the same chain, and dictionary,
on every block of a stream. The **only** way it changes mid-stream is `lzma_filters_update()`, and `xz` calls it in
`split_block()` whenever consecutive `--block-list` entries name different `--filtersN=` chains:
`xz -T1 --filters1=lzma2:dict=1MiB --filters2=lzma2:dict=16MiB --block-list=1:2MiB,2:2MiB,2:0` writes one stream whose
first block declares 1 MiB and later ones 16 MiB, under `-T1` and `-T4` alike. A first block's dictionary bounds its
stream for every invocation not pairing `--block-list` with more than one chain.

**Proof.** `src/liblzma/common/stream_encoder.c` 38, 250, 275, 337; `stream_encoder_mt.c` 225–230, 555–557, 586–589;
`filter_encoder.c:214`; `src/xz/coder.c` 1066–1094. Observed: the command above lists 1 MiB, 16 MiB, 16 MiB and
round-trips.

**Scope limit.** Other producers may vary the chain block by block, the format constraining nothing; streams of a
concatenation may differ with no flag at all; the decoder reads every block's own chain regardless.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D223" and "D240" — the footprint's dictionary term is each stream's first
block's, exact only where this holds, KD214 the case where it does not; `first_block_dict_size`;
`SeekTable::max_dict_over`; `render_human`, which keeps `-M` in its sentence because the published footprint can
understate and the limit cannot; `build_into`, whose `mixed-dict-streams.xz` and `mixed-dict-blocks.xz` (64 KiB, then
1 MiB) are the format's two axes; `the_bound_understates_a_stream_that_raises_its_dictionary_mid_block`.
**Re-verify:** the `sed`s of the cited lines under `$X/src`, then `head -c 6M /dev/urandom | base64 > i23.txt; xz -T1
--filters1=lzma2:dict=1MiB --filters2=lzma2:dict=16MiB --block-list=1:2MiB,2:2MiB,2:0 -c i23.txt > i23.xz; xz --list
-vv --robot i23.xz | awk '$1=="block" {print $2, $3, $NF}'; xz -dc i23.xz | cmp - i23.txt`.
```

```
## XZ24 — one decoder's non-dictionary allocation is a per-backend constant

**Claim.** One payload decoder over a block's chain allocates the dictionary plus a **fixed** amount independent of
the dictionary, the payload and the LZMA2 properties. On x86-64, `liblzma` 5.8.3 and 5.8.4: 32,928 B for an LZMA2-only
chain, at most 33,984 B for any chain the format allows, its dictionary buffer `round16(max(D, 4096)) + 608`;
`xz4rust` 0.2.3: 30,680 B whatever the chain, its dictionary exactly `D`. So a bound on everything beyond `D` bytes is
**34,592 B** for `liblzma` and **30,680 B** for `xz4rust`, for every `D` a multiple of 16 and at least 4096. `liblzma`'s
is four allocations, its LZMA1 decoder's probability arrays sized for the largest `lc + lp`; a filter ahead of LZMA2
adds 152–352 B. `xz4rust`'s is `size_of::<XzDecoder>()`, one `Box`, every buffer inline. **It is not
`lzma_raw_decoder_memusage()`**, which adds 32,768 B of accounting for `-M`.

**Proof.** Observed by a counting `lzma_allocator` on the `lzma_stream`, which every internal allocation honours
(`src/liblzma/common/common.c` 39–50), and by `size_of`. Shapes: `lz/lz_decoder.c` 229 (the coder), 249–255 (the 4096
floor), 262–278 (rounding), 287 (the dictionary, 288 in 5.8.4); `lz/lz_decoder.h` 44, 75; `lzma/lzma2_decoder.c:233`;
`lzma/lzma_decoder.c` 1118–1129; `common/filter_common.c` 390–392. `R/decoder.rs` 2069–2074 (`XzDecoder`), 2127 (the
dictionary's `vec!`), 2258–2308 (the inline inner decoder).

**Scope limit.** x86-64, these versions, `xz4rust` with `alloc,std,bcj,delta,no_unsafe`; struct layouts move with a
compiler, target, feature or release. Steady state: not XZ14's transient stack, not the binding's options object, not
this crate's own buffers, not a stream decoder, not resident memory.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D240" — the third term of `decode_footprint()`, a property of the backend and
not of the file; `decoder_state_bytes`, where the two figures are written; `SeekTable::decoder_bytes`;
`the_published_footprint_bounds_a_live_decode_and_is_not_fiction`, holding `measured <= published <= 2 × measured`.
**Re-verify:** the counting allocator and `size_of` programs the archive's `xzI24` carries, its expected output
`allocs=5 total=1082112 beyond-D=33536 memusage=1114776` and `30680` — 48.3 lands them verbatim; diff `lz/`, `lzma/`
and `simple/` between the system and vendored tags first, the C half linking the system `liblzma`.
```

```
## XZ25 — `xz --list -vv` reads every block header, and a plain `xz --list` does not

**Claim.** The verbose listing parses each block's header for its size, flags, payload size, memusage and chain, so a
file whose block header fails its own CRC32 gets **no `block` lines**: `xz --list -vv --robot` writes "Compressed data
is corrupt", prints the lines already emitted and a zeroed `totals`, and exits 1. The same file's plain `xz --list
--robot` exits 0 with a complete `file` and `totals`, built from the index alone.

**Proof.** Observed over `corrupt-block-header.xz`, one bit flipped in the first header's CRC32. `src/xz/list.c`:
`parse_details()`, the only caller of `lzma_block_header_decode()`, is reached only under `detailed`.

**Scope limit.** Not a truncated file, which both listings fail in the index; which message `xz` picks is XZ9's kind.

**Verified against:** the header's versions.
**Relied on by:** `build_into`'s `corrupt-block-header.xz`, a fixture the walk reads and the oracle cannot;
`the_oracle_refuses_the_fixtures_xz_cannot_list`, the arm noticing a `-vv` that dropped the header parse;
`a_damaged_first_block_header_is_an_unknown_dictionary_and_not_a_zero`.
**Re-verify:** `cargo run -q -p pgdt-xz-seek-fixtures >/dev/null; xz --list -vv --robot
$GEN/corrupt-block-header.xz; echo "vv: $?"; xz --list --robot $GEN/corrupt-block-header.xz; echo "plain: $?"` (1,
then 0).
```

```
## XZ26 — a block header is at most 1024 bytes, and its size is one byte at its front

**Claim.** A block header's first byte encodes `real_header_size = (encoded + 1) * 4` over `[0x01, 0xFF]`, so a header
is 8 to **1024** bytes and never more; `0x00` is not a size but the Index Indicator, the two fields overlapping so one
byte says whether a block or the index begins. `liblzma` states the ceiling as `LZMA_BLOCK_HEADER_SIZE_MAX`.

**Proof.** `doc/xz-file-format.txt` §3.1.1, with §4.1's overlap and "if a Block Header bigger than 1024 bytes is needed
in the future, a new field can be added"; `src/liblzma/api/lzma/block.h` 82 and 340.

**Scope limit.** It bounds the header alone; a header's real cost is its first byte's, and it cannot outrun the block
the index sized, so a read is the smaller of the two.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D216" — the first block header rides the stream header's read;
`read_header`, which sizes the read a header parse asks for; `block::parse`, which reads the size byte and the
indicator; `first_block_header_extent`; `requests` (`walklog.rs`) and `predict` (`drivers.rs`), which derive and
predict the walk's requests with the same bound; `the_read_count_is_one_a_stream_at_two_orders_more_streams`.
**Re-verify:** `sed -n '/^3.1.1. Block Header Size/,/^3.1.2/p' $X/doc/xz-file-format.txt; rg -n
'LZMA_BLOCK_HEADER_SIZE_MAX|lzma_block_header_size_decode' $X/src/liblzma/api/lzma/block.h`.
```

## The deficiencies

**Twelve entries, `KD208`–`KD219`**: the archive's eight live ones in its order, the three 48.1 found, and one this
read found; the watermark moves to `KD219`. Every one is still real at this code.

| Archive | Here | Stance | What the read changed |
|---|---|---|---|
| xzKD1 | KD208 | (a) | "390 MB" is 383 MB (730 GiB at 64 KiB blocks is 11,960,320 blocks at 32 bytes), under a 512 MiB cgroup at rest; what does not fit is the walk's peak, now KD219. "The compact encoding behind the same accessors" names accessors that do not exist: the fields are public (D220), so a compact encoding breaks them |
| xzKD4 | KD209 | (a) | The divergence needs a memory limit of at least 4 GiB − 1, not "past 3 GiB" (the limit is compared with the declared size first, and code 40 is `u32::MAX`). "No fixture without a 3 GiB allocation" is false — both allocations are virtual — so the tradeoff is restated as what closing it gives up: refusing that code under `liblzma` too, a valid file refused |
| xzKD5 | KD210 | (a) | Its index called a closure a promotion: an `xz4rust` release adding the check strikes it. "Under full verification the block's check then fails anyway" is cut: a handcrafted file can carry a matching check over the misaligned decode |
| xzKD6 | KD211 | (c) | The fix also moves `fault`'s mapping of `LessDataInBlockBodyThanHeaderIndicated`, which upstream marks unreached and the synthesized header reaches |
| xzKD7 | KD212 | (c), was (a) | Its tradeoff was a constraint, not a choice: the synthesized header can be re-parsed by `block::parse` before it is pushed, which pins a framing fault on `encode` without a boundary inside `xz4rust` |
| xzKD8 | KD213 | (c) | Its marker argued (a) beside its (c); kept (c). The fix as written was incomplete — the block must also end within the range, or `decode_into` writes past it — and the slot is allocated once a handle, so a block's cost is the copy alone |
| xzKD10 | KD214 | (a) | Its promotion, "a real file of that shape", is met by the corpus's own `mixed-dict-blocks.xz`; it is a caller's input of that shape |
| xzKD12 | KD215 | (a) | Its closure was stated as one cost: the copy alone a `slice_at` branch around the fetch removes, `decode_into` taking any source; a `lends()` meaning *resident* is what the plan's window term needs. "`workers + 2`" windows holds above one worker; one worker holds one |
| xzKD-new-a | KD216 | (c) | Wider than 48.1 listed: `-o` under `--dry-run`, `--verify` under `--dry-run`, and `-T` or `--ignore-check` under `--index` do nothing too |
| xzKD-new-b | KD217 | (c) | |
| xzKD-new-c | KD218 | (c) | `our_bug`'s release `SeamError::Data` and `fill`'s mis-sized-loan fallback share the gap, with no test at all |
| — | KD219 | (c) | New: the walk grows the index records and the table by doubling with no reserve |

**KD209 and KD210 are `xz4rust`'s limits as well as ours**, a dictionary ceiling and a check only upstream can add.
`.claude/skills/upstream-issue/SKILL.md` files each as a `UF<k>` too, "in the change that first leans on the limit",
which is the move: 48.3 invokes it for both, its Upstream field searched and dated then, the watch for KD210 being
`a_misaligned_bcj_start_offset_is_refused_only_by_liblzma`. KD208 sits beside this repo's KD26 without folding into
it: KD208 is what the table costs, KD26 that `pgdt-io` bills none of it.

### The index lines

As they land in `deficiencies.md`, in number order:

```
- **KD208** — the seek table costs 32 bytes a block and 80 a stream, so a large file cut into small blocks holds
  hundreds of megabytes resident: 383 MB for 730 GiB in 64 KiB blocks, and the JSON sidecar wider still.
  **(a) deliberate tradeoff** — the table is a plain value with public fields so a caller persists it (D220); a cap
  refuses a valid file and a compact encoding gives up the fields. Promoted by a real input in that shape. Detail:
  `crates/pgdt-xz-seek/src/table.rs`.

- **KD209** — a block declaring the format's largest dictionary code decodes under `liblzma` and is `UnusableChain`
  under `xz4rust`, whose ceiling is 3 GiB against 4 GiB − 1, reachable only under a memory limit of at least 4 GiB − 1.
  **(a) deliberate tradeoff** — agreeing means refusing that code under `liblzma` too, a valid file refused. Promoted
  by a real file declaring such a dictionary. Detail: `crates/pgdt-xz-seek/src/backend.rs`.

- **KD210** — `xz4rust` does not check a BCJ filter's start-offset alignment, so a handcrafted block naming a
  misaligned offset decodes under it where `liblzma` and `xz` refuse the chain. **(a) deliberate tradeoff** — the
  check in the arm is a second, weaker copy of a rule this design leaves to the backend, and `xz` writes no such file;
  an `xz4rust` release adding it strikes the entry. Promoted by a producer writing such chains. Detail:
  `crates/pgdt-xz-seek/src/backend.rs`.

- **KD211** — an index entry claiming more uncompressed bytes than its block holds is `IndexInconsistent` under
  `liblzma` and `BlockDataError` under `xz4rust`; both refuse the block, only the name differs. **(c) unowned**;
  promoted by a caller branching on the two variants. Detail: `crates/pgdt-xz-seek/src/decode.rs`.

- **KD212** — an `encode` bug in the block flags or header padding of the header the `xz4rust` arm synthesizes is
  reported as `UnusableChain`, blaming the file, since `xz4rust` raises one variant for framing and chain alike.
  **(c) unowned**; promoted by a real `encode` defect reaching a caller this way. Detail:
  `crates/pgdt-xz-seek/src/backend.rs`.

- **KD213** — a range read whose delivery head is block-aligned, into a buffer that could take the whole block,
  pays a copy per delivered byte through the slot anyway. **(c) unowned**; promoted by a caller reading whole blocks
  through `read_range`. Detail: `crates/pgdt-xz-seek/src/range.rs`.

- **KD214** — the published footprint and a range plan's understate a stream whose later block declares a larger
  dictionary than its first, so a caller dividing a budget by it admits too many workers, the memory limit the
  backstop. **(a) deliberate tradeoff** — the exact answer reads a header a block, giving up a plan that reads no
  byte. Promoted by a caller's input of that shape (XZ23). Detail: `crates/pgdt-xz-seek/src/layout.rs`.

- **KD215** — a source already holding the compressed bytes is copied anyway: a range read's fetch builds a window
  out of a range it could borrow. **(a) deliberate tradeoff** — one fetch policy at every worker count (D254), and a
  plan whose window term would hang on a `lends()` meaning resident. Promoted by such a caller for whom the windows
  are memory that matters. Detail: `crates/pgdt-xz-seek/src/task.rs`.

- **KD216** — the `xz-seek` binary accepts flags that do nothing in the combination given (`--robot` without
  `--dry-run`, `-f` beside `-o`, `-o` or `--verify` under `--dry-run`, and `--verify`, `--ignore-check`, `-M`, `-T` or
  `--budget` under `--index`), where D259 refuses one. **(c) unowned**; promoted by a caller who relied on one of them.
  Detail: `crates/pgdt-xz-seek-cli/src/cli.rs`.

- **KD217** — a command line `clap` refuses exits 2, the status D260 reserves for the unsupported-check warning,
  where the binary's own refusals exit 1, so a caller following `xz` reads a mistyped flag as delivered bytes.
  **(c) unowned**; promoted by a script branching on the status. Detail: `crates/pgdt-xz-seek-cli/src/cli.rs`.

- **KD218** — the walk's release-build refusal of a range past the file's end, which stands where a debug build
  asserts, is pinned by a test only a release test build compiles, and no standing command builds one. **(c)
  unowned**; promoted by a change to that refusal or a second release-only arm. Detail:
  `crates/pgdt-xz-seek/src/walk.rs`.

- **KD219** — the walk holds each stream's index records beside the table it assembles, both grown by doubling from
  empty, so a file of many small blocks peaks at several times the table KD208 prices. **(c) unowned**; promoted by
  a walk of such a file under a memory limit. Detail: `crates/pgdt-xz-seek/src/walk.rs`.
```

### The markers

Each sits where the archive's did, retagged; the text below replaces the archive's where the read changed it.

- **KD208**, on `BlockEntry` (`table.rs`): *the table costs 32 bytes a block and 80 a stream, so its size is roughly
  32 × uncompressed size ÷ block size — 383 MB for 730 GiB in 64 KiB blocks — and the CLI's JSON sidecar widens that,
  spelling each field name beside each `u64`. **(a) deliberate tradeoff**: the table is a plain value with public
  fields so a caller persists it in its own envelope (D220), and this is that shape's honest cost. A block-count cap
  would refuse a valid file, and a per-stream base with `u32` deltas would give up the public fields. Promoted by a
  real input in that shape. What the walk peaks at building it is KD219's.*
- **KD209**, in `Xz4rust::new` (`backend.rs`): *`xz4rust` clamps the dictionary to its own 3 GiB `DICT_SIZE_MAX`, one
  property code below what `liblzma` admits, and refuses `props > 39` before computing a size, which reaches
  `UnusableChain` through `UnsupportedLzmaProperties`. The memory limit is compared with the declared size first, and
  code 40 is `u32::MAX`, so the backends differ only under a limit of at least 4 GiB − 1. **(a) deliberate
  tradeoff**: agreeing means refusing the code under `liblzma` too, refusing a valid file. Promoted by a real file
  declaring such a dictionary. `upstream: UF<k>`.*
- **KD210**, on `a_misaligned_bcj_start_offset_is_refused_only_by_liblzma` (`backend.rs`): the archive's text, less
  "and under full verification the block's check then fails anyway", with "an `xz4rust` release that adds the check
  strikes this entry, and this test fails on it" in place of its promotion's first clause.
- **KD211**, the module doc of `decode.rs`: the archive's text, its fix reading *a `SeamError` variant for a block
  body whose length contradicts the header, which `fault` maps `LessDataInBlockBodyThanHeaderIndicated` to rather
  than to `Data`, routed to `IndexInconsistent` from one branch in `BlockDecode::read`*.
- **KD212**, in `seam_error` (`backend.rs`): the archive's first sentence, then *(c) unowned — `xz4rust` parses the header
  whole, so no boundary inside it separates framing from chain, but `block::parse` can re-read the header `encode`
  wrote before it is pushed, pinning a framing fault on `encode`; the byte-identity round trip over every real
  header in the corpus is what catches such a bug meanwhile. Promoted by a real `encode` defect reaching a caller
  this way.*
- **KD213**, on `RangeRead::read` (`range.rs`): *a caller whose buffer can take a whole block, reading from a block
  boundary, pays one copy per delivered byte through the slot, because the two are never compared; the slot is
  allocated once a handle. **(c) unowned**: the fix is a branch decoding into the caller's remaining buffer when the
  head is block-aligned, the buffer holds the block and the block ends within the range, the slot otherwise; it
  reaches the one-worker path alone, a pooled head having decoded before the buffer was in scope. Promoted by a
  caller reading whole blocks through `read_range`; that shape today is `BlockTask::decode_into`, without the
  ordering, clamping or pool.*
- **KD214**, on `Layout::decode_footprint` (`layout.rs`): the archive's text, its promotion *a caller's input of that
  shape, which `xz` writes given two `--filtersN=` chains (XZ23)*.
- **KD215**, on `BlockTask::fetch_window` (`task.rs`): *a source that already holds the compressed bytes (a memory
  map, a `Bytes`, a `Window`) is copied anyway: this builds a window out of a range it could borrow. It costs a copy
  of each block's compressed bytes and the windows the plan charges, `workers + 2` above one worker. **(a) deliberate
  tradeoff**: a `slice_at` branch around this call would skip the copy, `decode_into` taking any source, but one
  fetch policy serves every worker count (D254), and the plan's window term would then hang on a `lends()` meaning
  resident rather than addressable. Promoted by a caller reading through `read_range` over a lending source, for
  whom those windows are memory that matters.*
- **KD216**, on `Cli::validate` (`cli.rs`): *beyond `--index`'s own refusals, a combination that does nothing is
  accepted: `--robot` without `--dry-run`, `-f` beside `-o`, `-o` or `--verify` under `--dry-run`, and `--verify`,
  `--ignore-check`, `-M`, `-T` or `--budget` under `--index` are read by no branch of `run`, so a misremembered
  grammar is a silent no-op where `--index START` is refused (D259). **(c) unowned**: the fix is an arm a pairing
  here, telling a typed flag from a defaulted one, since `-M`, `-T`, `--budget` and `--verify` carry a
  `default_value`. Promoted by a caller who relied on one taking effect.*
- **KD217**, on `Cli::parse_or_exit` (`cli.rs`): *a command line `clap` refuses — an unknown flag, no `FILE`, a bad
  size — exits through `clap::Error::exit` with status 2, the code D260 reserves for the unsupported-check warning,
  while `validate`'s refusals exit 1; a caller following `xz`, as `harness::oracle` does, reads 2 as bytes delivered
  with a warning. **(c) unowned**: the fix is `try_get_matches` and status 1 for every error printed to stderr, 0 for
  help and version, `xz`'s own `E_ERROR` on bad usage (XZ21). Promoted by a script branching on the status.*
- **KD218**, in `Walk::need` (`walk.rs`): *the refusal below, what a release build does where a debug build asserts
  (D219), is pinned only by `the_size_bound_refuses_the_range_in_release`, compiled only with debug assertions off,
  and no standing command builds tests so; `our_bug`'s release `SeamError::Data` and `fill`'s mis-sized-loan fallback
  share the gap with no test at all. **(c) unowned**: the fix is a standing release-profile test run of these
  modules, or the refusal moved into a function every profile's test can call. Promoted by a change to one of these
  arms, or another release-only arm wanting a gate.*
- **KD219**, in `assemble` (`walk.rs`): *the walk keeps every stream's index records, 16 bytes a block, until the
  table is assembled, and grows both those and the table's blocks by doubling from empty, so a file of many small
  blocks peaks during the walk at several times the table KD208 prices, past a cgroup the table alone fits.
  **(c) unowned**: the fix reserves each from the index's record count, which the walk has read before it builds
  either, and drops a stream's records once its blocks are placed. Promoted by a walk of such a file under a memory
  limit.*

## The figures

The spec's rule is "its figures cited by a decision are ported, the rest retired". 48.1 changed which are cited: `xzF0`
went with xzD47's container clause and `xzF3` with xzD69's evidence, while `xzF1` stayed cited by D227. So **the
ported set is `xzF1`, `xzF2` and `xzF4`, not the spec's enumerated `F0`, `F2`, `F3`, `F4`**; the enumeration was the
grilling's reading of citations 48.1 then cut, and its 48.5 row's "and any the harvest kept" defers to this list.

| Archive | Here | Rests on it | Reason |
|---|---|---|---|
| xzF0, the instrument's floor | retired | nothing kept | The archive apparatus's own gate: per-arm IPC spreads against a contended sitting, on the host. This repo's figures are gated by its own apparatus (`measurements.md`, "The apparatus") in the container, and its premise — `instructions:u` holds still where a wall clock does not — is already this repo's ("The deterministic instrument is `perf stat -e instructions:u`") |
| xzF1, the backend ratio | `xzseek-backend` | D227 | The default backend rests on it |
| xzF2, the check implementation | `xzseek-checks` | D269 | The rejection of `crc` for the default build rests on it |
| xzF3, block size and a positioned read | retired | nothing kept | Producer guidance — what `--block-size` costs a positioned read — that no decision, invariant or deficiency here rests on; the "where `F3` and `KD1` cross" sentence (xzKD1, KD208) is the bench corpus's comment, not an entry's |
| xzF4, decoder reuse | `xzseek-decoder-reuse` | D232, XZ19 | The shipped per-block decoder rests on it, and D232's "Reopens" names its re-take |
| xzF5, the pool's cost | retired | nothing kept | The pool's coordination bound: D256 and D277 rest on state assertions in `tests/range.rs`, and `pgdt-io` decodes `BlockTask`s on its own workers (D12) rather than through the pool |

**What 48.5 declares**, each claim's arms as the archive took them, under this repo's apparatus:

- **`xzseek-backend`**: one build with both backends compiled, the backend named at run time, over the bench corpus's
  hub fixture (256 MiB of plaintext in 24 MiB blocks, an 8 MiB dictionary, CRC64, about 19.5×); `xz4rust` over
  `liblzma`, in `instructions:u` and in wall clock, the two counters having said different things (IPC differs).
- **`xzseek-checks`**: `check::safe` over `check::fast`, both decoding with `xz4rust`, one hub-shaped fixture per check
  algorithm plus a `none` control, in `instructions:u`; the per-byte cost of each check is the transferable half.
- **`xzseek-decoder-reuse`**: two builds differing only in `--cfg pgdt_xz_seek_decoder_reuse`, each in a target dir of
  its own (the spec's 48.5 row), one sequential read of the hub. **Its claim is an `instructions:u` difference, not a
  ratio**: the archive's sittings put it near five parts in ten thousand of the read, a memset per skipped
  construction, which no wall clock resolves; `page-faults` sat on a 511-fault lattice and carried nothing.
- The instrument is `harness`'s `bench` binary (`read-all` alone serves the three; its `read-at` and `read-range`
  shapes stay, serving the general-purpose crate, with no figure of their own). The bench corpus is
  `fixtures-gen bench`'s, staged where this repo stages a warm figure's inputs rather than under `XZ_SEEK_BENCH_DIR`;
  the fixtures only `xzF3` and `xzF5` read (`blocks-8MiB`, `blocks-128MiB`, `ratio-3`, and `blocks-1MiB` outside
  `xzF4`'s per-density table) are 48.5's to keep or cut, and the comments naming `F3` and `F5` in
  `fixtures-gen/src/bench.rs` and `harness/src/bin/bench.rs` are re-worded with them.
- The archive's `scripts/measure.py` and its test are deleted (the spec); nothing of their IPC-floor table survives.

## The rest of its `measurements.md`

| Section | Here | Reason |
|---|---|---|
| "The apparatus", "A change is read against a prediction" | struck | This repo's apparatus and the `evidence` skill govern a reading here |
| "Correctness at scale" | retired | Readings taken at archive commits no tree here holds, over code since changed; nothing kept rests on them. D276 keeps the pass itself as what a change is confirmed against, and no at-scale reading stands for the moved crate until it is next run |
| "The koji pass, and what it is for" | struck as a section | The procedure is `harness/src/bin/corpus.rs`'s module doc already, which 48.3 retargets: the renamed package, and a run under `scripts/contained.py`, every hand run here being contained |
| "Machine-local observations" | retired | Wall clocks on one HDD, which the archive itself refused to let anything quote; none is cited by a kept entry. `CLAUDE.local.md` calls the walk's "the only measured figure for that walk", a sentence 48.4's edit of that file drops; the walk's floor is a call count (D216, D274) |

## `P5`, the sketched items, and the rest

**`P5` splits as the spec says.** Two texts, each for 48.4 to land.

The P42 inbox entry:

```
## A tar member resolves only by walking headers through the decompressed stream

**Fact.** tar carries no index: a member's name resolves only by walking 512-byte headers through the uncompressed
stream, so over a compressed tar every lookup is a decode up to the member, on a koji-sized file a whole one. A member's
data is contiguous once found, so a read inside it is a positioned read at the member's offset and nothing else changes;
what costs is finding it, so a reader persists a member index, as `pgdt-xz-seek` has its seek table persisted (D18).

**Why P42 cares.** A tar archive is P42's to read, and `pg_dump --format=tar` refuses compression, but a user's
`dump.tar.xz` is a tar read through `.xz`. Whether P42 reads one, and if so where its member index lives — the cache,
beside the seek table — is this phase's to decide knowing the walk is a decode, not a read.

**Origin.** `xz-seek`'s sketched `P5`, harvested at 48.2, 2026-12-02.
```

The "Future — wanted, unscheduled" item:

```
- **The `xz-seek` CLI addressing a tar member by name.** `xz-seek FILE START [STOP]` with a member path, the range
  relative to the member's bytes, and a member index persisted beside the seek table in the sidecar. Three things are
  settled ahead of it: `-t` and `-l` are `xz`'s `--test` and `--list`, so under the flags-follow-`xz` rule (D259) the
  member path takes another letter or none; the positional arity is fixed at three, so the path arrives as an option
  with a value and never competes with `STOP`, and a mode taking no range refuses one rather than ignoring it; and the
  sidecar is the CLI's flat envelope (D262), so a member index is one more top-level key and a version bump, an old
  reader erroring on it and a present but unusable index never silently re-walked. A member index is per member, so
  its JSON cost is its own arithmetic, not the seek table's. Its oracle is `tar -x`, not `xz -dc`.
```

**The sketched items with no phase are struck**, the archive holding them:

- *The opt-in decoded-block cache, and the verify-before-return mode.* `pgdt-io` retains decoded blocks itself
  (D15), and `read_range` and `decode_into` already verify before handing over (D241); an extraction re-decides it.
- *Where the eighth worker's throughput goes.* A question about `read_range`'s pool, which `pgdt` does not decode
  through (D12); this repo's own scaling is `xz-decode-scaling`.
- *A sibling crate for gzip and zstd.* Built for gzip as `pgdt-gzip-seek` (D127), and zstd is P18's, whose inbox
  already carries the size-contract argument.

**Its STATUS, ledger and history are deleted with nothing to carry.** No ledger row is undated (`M1`–`M29` landed), its
"Decisions worth another look" is empty, and its STATUS's capability table is the code's and this repo's STATUS row
for compressed input. Its "Not started" names `P5` and the two struck sketches above.

## What 48.3 inherits

- **The registers' entries as written above**: `xz-invariants.md`, its header and twenty-six entries, with
  `scripts/xz_invariants.py` and its test; every function a "Relied on by" names carrying `xz: XZ<n>`; the twelve
  index lines and their markers, the watermark at `KD219`; and two `UF<k>` entries through `upstream-issue`, for
  KD209 and KD210. XZ24's re-verify lands the archive's two programs verbatim.
- **Every handle in the code retagged**: `I<n>` to `XZ<n>`; the eight markers, and the text citations of `KD1`,
  `KD4`, `KD5`, `KD6`, `KD8` and `KD10` (in `table.rs`, `decode.rs`, `reader.rs`, `range.rs`, `layout.rs`, `plan.rs`,
  `tests/walk.rs`, `tests/footprint.rs`, `tests/reader.rs`, `fixtures-gen/src/bench.rs`), the watch test's
  `"KD5: …"` assertion message included, each to its number in the table above; `F2` and `F4` (`check/fast.rs`,
  `backend.rs`) to their figure ids, and `F3` and `F5` re-worded where they go (`bench.rs`, both).
- **Comments the read found wrong, which the retag touches anyway**:
  - `tests/walk.rs` cites `I9` for container damage, which is XZ11's; `bench::block_count` cites `I10` for a listing
    without `-vv`, outside XZ10; `tests/taxonomy.rs:170` cites the struck `KD2` as what a test is for.
  - `block.rs` (913–916) calls the corrupt-payload pair "`many-blocks.xz` with one flipped bit", which it is not.
  - `a_block_s_check_ends_at_its_unpadded_size` names, and its body computes, the layout XZ15 says is wrong; the
    cross-check its doc credits is `oracle::parse`'s.
  - `the_corrupt_payload_pair_stops_where_its_two_verdicts_require`'s failure message infers from `xz -dc`'s output
    length what XZ9 says it cannot decide.
  - `tests/footprint.rs:206` puts KD214's marker in `reader.rs`, where it is in `layout.rs`, and
    `the_bound_understates_a_stream_that_raises_its_dictionary_mid_block` raises it mid-stream, at the second block.
  - Comments citing the archive's documents beyond those 48.1 listed: the root manifest's two `measurements.md` lines,
    `tests/taxonomy.rs:14` ("the roadmap says so"), `tests/sweep.rs:21` (D271), `check.rs:126`, `harness/src/oracle.rs:25`
    and `harness/src/bin/bench.rs:40` (`xz-invariants.md`'s header).
- **The corpus pass's procedure**, `harness/src/bin/corpus.rs`'s module doc: its commands take the renamed packages and
  run under `scripts/contained.py`, as every hand run of a built binary here does.

## What 48.4 inherits

- The P42 inbox entry and the "Future" item above, verbatim.
- `CLAUDE.local.md`'s `xz-seek` section shrinks to the archive's path (the spec), and its "Sample datasets" sentence
  calling `xz-seek`'s walk reading "the only measured figure for that walk … quote theirs" goes with the reading this
  slice retired: no figure of the walk exists here, the floor being a call count.
