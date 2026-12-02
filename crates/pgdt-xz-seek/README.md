# pgdt-xz-seek

**Random access into `.xz` files.** Give it an uncompressed byte offset, get the
bytes there — without decoding the file from zero, and over a byte source you
supply rather than a file it opens. A kilobyte from the middle of a file of
24 MiB blocks costs one block, not the file.

The format has always allowed this: xz has carried a mandatory block index since
its first specification, and a threaded `xz` writes multi-block files. What Rust
lacked was the addressing: `liblzma`'s safe API offers neither a stream-index
parser nor a block decoder, and no crate offered a positioned read over a
caller's byte source. The decoder is the borrowed part; **the addressing is the
product.**

```rust
let mut reader = pgdt_xz_seek::Reader::new(std::fs::File::open("dump.xz")?)?;
let mut buf = [0u8; 4096];
let n = reader.read_at(1_000_000_000, &mut buf)?;
```

`read_at` fills the buffer, or the stream ended. Beside it: the seek table the
footer walk builds, a plain value a caller persists and hands back without
walking again; the walk itself as a state machine that fetches nothing, for a
caller whose transport is asynchronous; a block handed out as work, decoded on
whatever thread the caller pleases; and a bounded parallel read of a whole
range. The crate documentation is the guide.

**Checked against `xz` rather than argued.** `read_at` is held to what
`xz -dc | dd` returns over a generated fixture corpus, under every backend the
build compiles, and the seek table to `xz --list -vv --robot`; the damaged
fixtures are held to the error taxonomy.

## Features

- `liblzma` (default) — the decoder backend, over the C library.
- `xz4rust` — a pure-Rust backend behind the same seam. Built alone,
  `--no-default-features --features xz4rust`, no crate in the graph outside the
  standard library permits `unsafe`.
- `fast-checks` (default) — the integrity checks from `crc32fast`, `crc64fast`
  and `sha2`; without it, the `crc` crate's CRCs and a SHA-256 of the crate's
  own, neither permitting `unsafe`.
- `serde` — `Serialize` and `Deserialize` on the seek table.

**Pre-1.0**: no compatibility obligation. The seek table's serialized form is
an installed base all the same, `pgdt`'s cache persisting it, so a field
renamed, dropped or added is a cache-format change there (D220).

## Its siblings

Three packages sit beside it in `crates/`:

- `pgdt-xz-seek-cli` — the `xz-seek` binary, a positioned range read on the
  command line; its own README is its manual.
- `pgdt-xz-seek-harness` — the differential harness: the `xz --list` table
  oracle, the byte sweep, the corpus pass over real files, and the `bench`
  instrument.
- `pgdt-xz-seek-fixtures` — the fixture corpus, generated deterministically
  with the `xz` binary into the package's own gitignored `generated/`.

## Extracting it

This crate is a leaf of the `pgdt` workspace, written to be spun off as a
general-purpose crate. An extraction moves:

- **The four directories**: `crates/pgdt-xz-seek`, `-cli`, `-harness` and
  `-fixtures`. Each manifest inherits the workspace's `version`, `edition`,
  `publish`, lints and two dependency versions (`serde`, `serde_json`; `clap`
  for the CLI), which an extraction states in place, re-declaring the
  `pgdt_xz_seek_decoder_reuse` `cfg` the workspace's `[lints.rust]` declares
  for it. The packages' path dependencies on one another stand as written.
- **The licence**: `MIT OR Apache-2.0`, both texts beside this file, every one
  of the four packages already licensed so.
- **Two documents** their comments and markers cite: `docs/design/decisions/xz.md`,
  the decisions the code cannot explain (each `D<k>`), and
  `docs/design/xz-invariants.md`, what those decisions rely on in `xz` and
  `liblzma` (each `XZ<n>`, marked `xz: XZ<n>` at the code relying on it). The
  `deficiency: KD<k>` and `upstream: UF<k>` markers resolve in the workspace's
  registers, `docs/status/deficiencies.md` and `docs/status/upstream.md`, and
  go with them or are struck.

What checks those claims here stays behind and is rewritten or carried:
`scripts/unsafe_free.py` (the pure build's graph) and
`scripts/xz_invariants.py` (each marker against its entry). The name is an
extraction's to choose.
