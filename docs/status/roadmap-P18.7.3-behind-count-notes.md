# P18.7.3 — the decodes begun behind a first pass's frontier, counted: notes

What `18.7.4` inherits. The instrument the spec's cold-`query` leg needs
([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md), "What a
resident reading must show") is built. It takes no reading.

## What landed

- **`pgdt_core::internal::behind_begun(holding)`**, called at the top of each
  codec pass's `begin_behind` (zstd, lz4 and gzip), with `holding` meaning the
  decode being left is still held. It counts in `introspect` builds and compiles
  to nothing in others (`pgdt-core`'s `instrument/behind.rs`).
- **`pgdt`'s report writes two lines**, `first_pass_behind_begun` and
  `first_pass_behind_begun_holding`. Both are written at zero too
  (`crates/pgdt/src/introspect.rs`).
- **gzip is counted too**, beyond the row's zstd and lz4. `KD227` names all
  three codecs and the keys name none, so a gzip run reading zero would
  otherwise have been a false reading.
- **Tests**: one per codec pass, each a read behind beginning a decode with
  nothing held, then two begun while holding one (`an_instrumented_pass_…`),
  checked to fail with `holding` forced false; one for the reading itself; and
  one for the report's lines. **All are gated on `introspect`, which
  `mise run check` lints but does not test.** They run with
  `release.py run -- cargo nextest run -p pgdt-io -p pgdt-core --features
  pgdt-io/introspect,pgdt-core/introspect -E 'test(behind) |
  test(an_instrumented_pass)'`, and for `pgdt` with `--features introspect
  --bin pgdt`.

## What `18.7.4` inherits

- **Refuse on `first_pass_behind_begun_holding`, not on `first_pass_behind_begun`.**
  Only the holding count is `KD227`'s third decode. A parse's prepass also
  begins a decode behind the frontier, in `attach_text` over the preamble
  (`pgdt-mapping`'s `whole_file.rs`), so a nonzero `begun` alone does not
  show that the cold `query` moved between units.
- **The counts cover the whole process**: every pass and codec, summed.
- **The run is untimed**: an `introspect` build of the same command, with
  `PGDT_INTROSPECT_OUT` set, beside the timed leg. `measurement.parsing.parse_reported`
  already reads both keys, since it takes every `key=value` line.
