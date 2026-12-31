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

**"The header's versions"**, which every entry's "Verified against" names, are those of 2026-12-02's read: **XZ
Utils 5.8.4** for what `xz` prints, accepts, exits with or encodes; **XZ Utils 5.8.3 as `liblzma-sys` 0.4.8 vendors it,
under `liblzma` 0.4.8**, for what the decoder does; **`xz4rust` 0.2.3** where an entry says so; and the 5.8.3 format
specification for the format. `$GEN` in a re-verify is the corpus directory, `crates/pgdt-xz-seek-fixtures/generated/`;
`X` is `~/.cargo/registry/src/*/liblzma-sys-0.4.8/xz` and `R` is `~/.cargo/registry/src/*/xz4rust-0.2.3/src`.

Sources: XZ Utils as `liblzma-sys` vendors it, `~/.cargo/registry/src/*/liblzma-sys-<version>/xz/`, the `liblzma`
binding and `xz4rust` beside it, present wherever the crate has been fetched (`cargo fetch` on the host; a build in the
release image fills `target/release-image/cargo-home/registry/src/` instead); the format specification is that tree's
`doc/xz-file-format.txt`. **Identifiers are `XZ<n>`**, allocated on discovery and never reused; **`XZ1`–`XZ28` are
allocated**, a struck entry's number spent with it.

---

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
**Re-verify:** `python3 scripts/release.py run -- cargo run -q -p pgdt-xz-seek-fixtures >/dev/null; xz --list -vv
--robot $GEN/many-streams.xz | grep ^block; xz --list -vv --robot $GEN/reserved-check.xz | grep ^block | grep -c
Unknown-5` (one per block).

---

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
**Re-verify:** `python3 scripts/release.py run -- cargo test -q -p pgdt-xz-seek-fixtures
reserved_check_decodes_with_a_warning; grep -n "TELL_UNSUPPORTED_CHECK\|LZMA_UNSUPPORTED_CHECK" $X/src/xz/coder.c`.

---

## XZ3 — `xz -9` declares a 64 MiB dictionary whatever the input's size, and no preset declares more

**Claim.** The LZMA2 property byte `xz -9` writes encodes 64 MiB even for an input far smaller; the encoder does not
shrink the declared dictionary to fit. `-9`'s is the largest any preset declares.

**Proof.** Observed: 100 KB of random bytes and 70 MB of zeros under `xz -9 -T1` both declare property byte `0x1c`,
64 MiB.

**Scope limit.** Preset-specific; says nothing of `--lzma2=dict=` given explicitly.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D236" — the default memory limit admits every preset, `-9` included; `default`
(Builder's, the library default's one reader; `xz-seek`'s `-M` default restates it); `build_into`, whose `large-dict.xz` is 100 KB of input declaring 64 MiB;
`a_dictionary_over_the_limit_is_refused_before_anything_is_built`.
**Re-verify:** `head -c 100000 /dev/urandom | xz -9 -T1 -c | od -An -tx1 -j 12 -N 5` (`02 00 21 01 1c`).

---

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

---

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
**Re-verify:** `python3 scripts/release.py run -- cargo test -q -p pgdt-xz-seek --lib
every_block_in_the_corpus_decodes_to_the_bytes_xz_produces`.

---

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
**Re-verify:** `python3 scripts/release.py run -- cargo test -q -p pgdt-xz-seek-fixtures the_recipes_are_deterministic`.

---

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
`oracle::parse`, which derives the unpadded size from the id, and `check_value_length`, which holds the printed value
to the id's size.
**Re-verify:** `xz -t $GEN/reserved-check.xz; echo $?` (2); `sed -n '69,79p' $X/src/liblzma/check/check.c`.

---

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
derailed; `BlockDecode::produce`, which concludes from progress against a payload of known length where the return
code is a success; `Liblzma::decode`, which passes the binding's success value through as progress.
**Re-verify:** `grep -n 'LZMA_BUF_ERROR' ~/.cargo/registry/src/*/liblzma-0.4.8/src/stream.rs`.

---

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
python3 scripts/release.py run -- cargo test -q -p pgdt-xz-seek --lib decode::tests::each_corrupt_payload_fixture`.

---

## XZ10 — the robot listing groups its lines, and its `file` line is the file's size

**Claim.** In one `xz --list -vv --robot` listing a `name` line and then the `file` line come first, then **every**
`stream` line, then **every** `block` line, then `summary` and `totals`, never interleaved. The `file` line's
compressed size is the file's size on disk, stream padding included; a `stream` line's runs from its header through its
footer, excluding the padding after it, so a successor starts at offset + size + padding.

**Proof.** Observed over the corpus. The oracle enforces the stream lines' order and their preceding every block line
on every listing it parses; the `file` line's place, and `summary` and `totals`, it does not read.

**Scope limit.** XZ1's `--robot` stability; says nothing of `--list` without `-vv`, which prints no `block` lines.

**Verified against:** the header's versions.
**Relied on by:** `oracle::parse`, which refuses a stream line after a block line and fills a stream's first block
from the block lines once the listing is read; `tiles` and `table_for`, which hold the streams and padding to the
file line and that to stat.
**Re-verify:** `python3 scripts/release.py run -- cargo test -q -p pgdt-xz-seek --test oracle`.

---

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

---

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
**Re-verify:** `python3 scripts/release.py run -- cargo test -q -p pgdt-xz-seek --lib block::; python3
scripts/release.py run -- cargo test -q -p pgdt-xz-seek --test oracle --test walk; xz --list -vv --robot
$GEN/filter-delta.xz | grep ^block | head -1 | cut -f16`.

---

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
**Re-verify:** `python3 scripts/release.py run -- cargo run -q -p pgdt-xz-seek-fixtures >/dev/null; od -An -tx1 -j 24 -N
3 $GEN/corrupt-payload-check.xz` (`01` first); `sed -n '178,198p' $X/src/liblzma/lzma/lzma2_decoder.c; sed -n '668,676p'
$X/src/liblzma/lzma/lzma_decoder.c; python3 scripts/release.py run -- cargo test -q -p pgdt-xz-seek --lib
decode::tests::each_corrupt_payload_fixture`.

---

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

---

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
**Re-verify:** `sed -n '476,481p;626,646p;713,731p' $X/doc/xz-file-format.txt; python3 scripts/release.py run -- cargo
test -q -p pgdt-xz-seek --lib table::tests::total_size_rounds_the_unpadded_size_up_to_four`.

---

## XZ16 — `xz4rust` refuses an empty input slice, whatever the output slice holds

**Claim.** Against `xz4rust` 0.2.3. `XzDecoder::decode(&[], out)` is `Err(XzError::NeedsLargerInputBuffer)` for any
`out`, an empty one included, fresh or mid-block: the second guard at the top of `XzInnerDecoder::decode`.
`should_buffer_error` raises the same variant on a no-progress call when neither buffer grew, reset by any call making
progress, so a caller treating no progress as fatal never meets it.

**Proof.** `R/decoder.rs` 3045–3047, and 3011–3032 for the heuristic; confirmed by running it a quarter of the way into
a real block's payload.

**Scope limit.** `liblzma` refuses neither slice empty (`lzma2_decoder.c`); an empty *output* slice is XZ17.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D233" — the seam takes either slice empty and the xz4rust arm pays for it;
`Xz4rust::decode`, which never forwards an empty input; `push_trailer`, the call that takes its place once the payload
is spent.
**Re-verify:** `sed -n '3036,3050p' R/decoder.rs; python3 scripts/release.py run -- cargo test -q -p pgdt-xz-seek --lib
backend::seam::tests::xz4rust_refuses_an_empty_input_slice_and_tolerates_an_empty_output_one`.

---

## XZ17 — an empty output slice is no error to `xz4rust`, which takes only the input that needs no room

**Claim.** Against `xz4rust` 0.2.3. `XzDecoder::decode(payload, &mut [])` mid-block is
`Ok(XzNextBlockResult::NeedMoreData(n, 0))`: nothing produced, not the stream's end. `n` counts what needs no room, a
chunk's control, size, properties and range-coder bytes and an LZMA chunk's input where the call holds fewer than 21
bytes, and is 0 otherwise. `decode.rs` meets it only positionally: it offers an empty output slice once the block's
output is complete, where every intact block of the corpus, its payload in one input chunk, has already consumed it, so
the block's last call is `decode(&[], &mut [])`, XZ16's case, or carries the room a BCJ tail needs (XZ18). A chunk
ending before the marker that closes the payload leaves the marker for a call of its own, which takes it into an empty
output slice.

**Proof.** `R/decoder.rs`: the states ahead of `LzmaRun` (395–488) read input and look at no room, and 371–382 move the
short input into `temp_buf`. The 0 is observed over `many-blocks.xz` block 0, a quarter of its payload in. The payload
being spent first is measured over the corpus, not proven.

**Scope limit.** A block whose LZMA2 framing left bytes after its last output byte would reach the empty-output path
mid-payload, which the decode loop calls the index understating the block; the format allows one and no `xz`
writes one.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D233"; `Xz4rust::decode`, passing an empty output through unchanged; `push_trailer`;
`BlockDecode::produce`, which treats a call moving nothing as fatal.
**Re-verify:** `python3 scripts/release.py run -- cargo test -q -p pgdt-xz-seek --lib
backend::seam::tests::xz4rust_refuses_an_empty_input_slice_and_tolerates_an_empty_output_one; python3 scripts/release.py
run -- cargo test -q -p pgdt-xz-seek --lib decode::tests::every_block_in_the_corpus_decodes_to_the_bytes_xz_produces`.

---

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
only through the trailer push; `push_trailer`, resumable through its offset into the trailer; `BlockDecode::produce`,
which re-enters it with an empty input.
**Re-verify:** `grep -n "filtered = self.size\|fn flush\|buf: \[u8; 16\]" R/bcj.rs; python3 scripts/release.py run --
cargo test -q -p pgdt-xz-seek --lib a_chain_that_holds_bytes_back_drains_through_a_buffer_narrower_than_the_tail`.

---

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
**Re-verify:** `sed -n '2228,2233p;1367,1377p;3101,3113p' R/decoder.rs; python3 scripts/release.py run -- env
RUSTFLAGS="--cfg pgdt_xz_seek_decoder_reuse" CARGO_TARGET_DIR=/state/target/decoder-reuse cargo test -p pgdt-xz-seek
--features xz4rust` (the flags in a target directory of their own, as `release.py build --rustflags` needs).

---

## XZ20 — `xz`'s size-suffix grammar is base-2, and stops at gigabytes

**Claim.** Every size-valued option parses through `str_to_uint64` (`src/xz/util.c`): leading blanks skipped; `max`,
the option's own maximum; or decimal digits then an optional suffix, one of `k`, `m`, `g` in either case, optionally
followed by exactly `i`, `iB` or `B`. All three are base-2 — `1kB` is 1024 — and there is no `t` or `p`; anything else
is `Invalid multiplier suffix`, naming `KiB`, `MiB` and `GiB`.

**Proof.** `src/xz/util.c`, `str_to_uint64` (101), whose comment drops base-10 as of "little need"; 5.8.4 changes only
how the offending text is printed. Observed: `--block-size=1TiB` is refused, naming the three.

**Scope limit.** Says nothing of an option's own bounds or of non-size options.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D259" — the shared grammar is a strict superset, adding t and p base-2, though
`-T` refuses max and a leading `+`, which xz's own takes; an upstream kB of 1000 or a T of 10¹² breaks that silently
and towards wrong bytes; `parse_magnitude`.
**Re-verify:** `sed -n '/^str_to_uint64/,/^error:/p' $X/src/xz/util.c; echo hi | xz -T1 --block-size=1TiB -c 2>&1 |
head -2`.

---

## XZ21 — `xz` has exactly three exit statuses, and its status is monotone

**Claim.** `E_SUCCESS 0`, `E_ERROR 1`, `E_WARNING 2` (`enum exit_status_type`, `src/xz/main.h`), "the same as used by
gzip and bzip2". `set_exit_status()` is `if (exit_status != E_ERROR) exit_status = new_status;`, so a warning never
downgrades an error. `--no-warn` (`set_exit_no_warn`) and `-q` (`message_verbosity_decrease`) are independent: one
governs the status, the other the message. A command line it cannot parse exits `E_ERROR` (`message_try_help()` then
`tuklib_exit(E_ERROR, …)`), and `--help` and `--version` exit `E_SUCCESS`.

**Proof.** `src/xz/main.h`, `src/xz/main.c`, `src/xz/args.c` (431, 435; `parse_real`'s `default:` arm),
`src/xz/message.c` (`message_help`, `message_version`); 5.8.4 identical in each cited region.

**Scope limit.** Signals exit by the shell's convention; which conditions are warnings is per condition.

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D260" — three codes with their meanings and the monotonicity, `-q` and `-Q` on
separate axes; `report::fail`; `report::warn`; `Cli::parse_or_exit`, bad usage `1` and help and version `0`.
**Re-verify:** `sed -n '/enum exit_status_type/,/};/p' $X/src/xz/main.h; sed -n '/^set_exit_status/,/^}/p'
$X/src/xz/main.c; grep -n 'tuklib_exit' $X/src/xz/args.c $X/src/xz/message.c`.

---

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

---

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
`plan::max_dict_over`; `render_human`, which keeps `-M` in its sentence because the published footprint can
understate and the limit cannot; `build_into`, whose `mixed-dict-streams.xz` and `mixed-dict-blocks.xz` (64 KiB, then
1 MiB) are the format's two axes; `the_bound_understates_a_stream_that_raises_its_dictionary_mid_stream`.
**Re-verify:** the `sed`s of the cited lines under `$X/src`, then `head -c 6M /dev/urandom | base64 > i23.txt; xz -T1
--filters1=lzma2:dict=1MiB --filters2=lzma2:dict=16MiB --block-list=1:2MiB,2:2MiB,2:0 -c i23.txt > i23.xz; xz --list
-vv --robot i23.xz | awk '$1=="block" {print $2, $3, $NF}'; xz -dc i23.xz | cmp - i23.txt`.

---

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
not of the file; `decoder_state_bytes`, where the two figures are written; `plan::decoder_bytes`;
`the_published_footprint_bounds_a_live_decode_and_is_not_fiction`, holding `measured <= published <= 2 × measured`.
**Re-verify:** diff `lz/`, `lzma/` and `simple/` between the system and vendored tags first, the C half
linking the system `liblzma`; then the two programs below, expecting
`allocs=5 total=1082112 beyond-D=33536 memusage=1114776` and `30680`.

```sh
# liblzma: count every byte the raw decoder asks for. This links the *system*
# liblzma, so it stands in for the vendored one only while the two allocate
# alike; diff lz/, lzma/ and simple/ between their tags first (`xz --version`).
cat > /tmp/i24.c <<'EOF'
#include <lzma.h>
#include <stdio.h>
#include <stdlib.h>
static unsigned long long total; static int n;
static void *a(void *o, size_t m, size_t s) { (void)o; size_t k = m * s;
  void *p = malloc(k + 16); if (!p) return NULL; *(size_t *)p = k;
  total += k; n++; return (char *)p + 16; }
static void f(void *o, void *p) { (void)o; if (p) free((char *)p - 16); }
int main(void) {
  unsigned d = 1u << 20;
  lzma_options_lzma o; lzma_lzma_preset(&o, 6); o.dict_size = d;
  lzma_filter c[2] = { { LZMA_FILTER_LZMA2, &o }, { LZMA_VLI_UNKNOWN, NULL } };
  lzma_stream st = LZMA_STREAM_INIT; lzma_allocator al = { a, f, NULL };
  st.allocator = &al;
  if (lzma_raw_decoder(&st, c) != LZMA_OK) return 1;
  printf("allocs=%d total=%llu  beyond-D=%llu  memusage=%llu\n",
         n, total, total - d, (unsigned long long)lzma_raw_decoder_memusage(c));
  lzma_end(&st); return 0;
}
EOF
cc -O2 -o /tmp/i24 /tmp/i24.c -llzma && /tmp/i24
# allocs=5 total=1082112  beyond-D=33536  memusage=1114776

# xz4rust: the boxed struct, under this crate's feature set, built in the image
# by the toolchain the tree pins, which a scratch crate outside it does not name.
python3 scripts/release.py run -- sh -c 'export RUSTUP_TOOLCHAIN=$(rustup show active-toolchain | cut -d" " -f1) \
  && D=$(mktemp -d) && cd "$D" && cargo init --name xzsize -q . \
  && cargo add xz4rust@0.2.3 --no-default-features \
       -F alloc,std,bcj,delta,no_unsafe -q \
  && printf "fn main() { println!(\"{}\", size_of::<xz4rust::XzDecoder<\047static>>()); }\n" \
       > src/main.rs \
  && CARGO_TARGET_DIR="$D/target" cargo run -q'
# 30680
```

---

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
**Re-verify:** `python3 scripts/release.py run -- cargo run -q -p pgdt-xz-seek-fixtures >/dev/null; xz --list -vv
--robot $GEN/corrupt-block-header.xz; echo "vv: $?"; xz --list --robot $GEN/corrupt-block-header.xz; echo "plain: $?"`
(1, then 0).

---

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

---

## XZ27 — `xz`'s `--memlimit` reads `0` as its default and `max` as no limit

**Claim.** A memory limit of `0` resets it to the default, and `max` is `UINT64_MAX`, no limit. `xz`'s
decompression default is no limit, so its `0` and `max` decode alike: `hardware_memlimit_get` returns `UINT64_MAX`
for `0`, and the man page calls the two "currently equivalent".

**Proof.** `src/xz/xz.1`, the last item of `--memlimit-compress`'s list, which `--memlimit` cites; `src/xz/hardware.c`,
`hardware_memlimit_get`'s "0 is a special value that indicates the default"; `src/xz/args.c`, `parse_memlimit`,
which reads the value through `str_to_uint64` up to `UINT64_MAX` (XZ20).

**Scope limit.** Says nothing of a percentage limit, nor of the multithreaded soft limit (XZ22).

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D259" — `-M` takes the two words as XZ Utils means them, over its own default;
`parse_memlimit`.
**Re-verify:** `sed -n '/can be reset back to its default/,/(no memory usage limit)/p' $X/src/xz/xz.1; sed -n
'/^hardware_memlimit_get/,/^}/p' $X/src/xz/hardware.c`.

---

## XZ28 — `xz4rust` refuses a block body past its declared sizes in the call that takes the byte

**Claim.** Against `xz4rust` 0.2.3. Where the block header declares both sizes, a call that takes a compressed byte or
puts out an uncompressed one past either answers `MoreDataInBlockBodyThanHeaderIndicated` itself, never a later call; and
the body ends only with both sizes met, `LessDataInBlockBodyThanHeaderIndicated` answering otherwise. So one byte offered
behind a payload of the declared length, and taken without an error, says the payload had ended.

**Proof.** `R/decoder.rs`, `dec_block`: 2773–2777, the comparison behind every call of the filter chain, ahead of its
result being looked at; 2800–2810, the two equalities a finished body is held to.

**Scope limit.** A header declaring neither size is held to nothing. A body wanting output room the call does not have
takes no byte and earns no error (XZ17).

**Verified against:** the header's versions.
**Relied on by:** `decisions/xz.md`, "D234" — a fault in the trailer is classed by position, its first byte offered in a
call of its own; `push_trailer`.
**Re-verify:** `sed -n '2747,2811p' R/decoder.rs; python3 scripts/release.py run -- cargo test -q -p pgdt-xz-seek
--features xz4rust --lib data_error`.
