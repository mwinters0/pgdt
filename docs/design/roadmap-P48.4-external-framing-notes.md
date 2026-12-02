# P48.4 — The external framing retired from the prose: notes

Slice 48.4 of [`roadmap-P48-xz-seek-adoption.md`](roadmap-P48-xz-seek-adoption.md). Nothing in the tree now describes
`pgdt-xz-seek` as vendored or as another repository's: D14 states the crate as a member changed where it falls short,
D127 states `pgdt-gzip-seek` kept extractable beside it rather than awaiting a split, and the P47 spec, `threading.md`,
the `upgrade-deps` skill, `release/about.toml`, `compressed.md`'s header, `runtime-invariants.md`'s header and the
P18 and P24 inboxes say so. The checkout's variable is gone from `source_dirs.py`, `CONTRIBUTING.md` and
`mise.local.toml`; `CLAUDE.local.md` keeps only the archive's path. `docs/design/historical/xz-seek-initial.md` is the
archive's `initial.md` byte for byte. `P5` landed as the 48.2 texts: P42's inbox entry, and the "Future" item.

## What the next slices inherit

- **Two checks skip a record of what was.** `test_source_dirs` no longer reads a dated entry or a phase's spec
  (`RECORDS_WHAT_WAS`), the spec itself naming the variable it retires, while notes and inboxes, which are followed,
  stay checked: the 48.1 and 48.2 notes name the archive by its commit and `CLAUDE.local.md`'s section instead.
  `citations.py` no longer reads `docs/design/historical/` (`FROZEN_DIR`), the imported `initial.md` citing a section
  of its own tree's `process.md` that this one lacks, while a citation *of* a frozen document's heading still resolves.
- **The READMEs.** `crates/pgdt-xz-seek/README.md` is new prose, not the archive's: its survey, the corpus pass's byte
  counts and its "Provenance" and "The name" sections are not carried, and its "Extracting it" section names the four
  directories, the inherited workspace keys and the `cfg` an extraction re-declares, the licence, and the two
  documents. `crates/pgdt-xz-seek-cli/README.md` is the archive's manual with four changes: a build line, KD217's
  usage-error status stated beside the exit codes, the version shown as `<version>` (the workspace's moves at every
  release), and the paragraph on `dictionary_ceiling`'s former name dropped.
- **The crate doc's at-scale sentence** claimed a confirmed pass over a 40 GB file, which no reading here stands for
  (48.2, "The rest of its `measurements.md`"); it now names the corpus pass as the differential it runs.
- **Left as they are**: crate comments calling `pgdt` "the first downstream", which is the general-purpose crate's
  framing and survives an extraction; `XZ_SEEK_BENCH_DIR`, 48.5's.
