# P51.9.3 — A gzip task's reach: notes

The word is defined in [`concepts.md`](../design/concepts.md), in its read vocabulary, and sized by "D121"
([`decisions.md`](../design/decisions.md)). `Reaches` (`deflate/first_pass/ahead.rs`) is how a file is cut into them,
`EntryCodec::pass_reaches` how many an archive's file is.

## What still says "chunk"

- **The figure's leg key**, `leg_binaries.GZPASS_REACH_BINARY`, by `M404`'s rule: a stored sitting of `gzip-first-pass`
  is read back by it, and 51.13's sitting is where it is renamed.
- **In the gzip crate, a run of values copied or searched at once** (`native/sink.rs`, `speculate/members.rs`), and the
  compressed input a decode pulls, the input chunk, which is a read's.
- **Dated history entries and the phase's spec**, which are not rewritten.

## What the next sitting meets

- **The leg is a build of another name**, `gzip-1mib-reach`, so it is built cold once. The old name's,
  `runs/pgdt-gzip-1mib-chunks` and `alloc-builds/image/gzip-{1,4}mib-chunks`, are read by nothing and deletable.
- **`repeated_gz` is generated again**: its generator's comments say "reach", and an input's stamp hashes the script
  whole (`input_stamp`). Nothing that writes its bytes changed.
- The two gzip sections of `measurements.md` were rendered again from the sittings they were taken at; no figure moved.
