# P48.3 — The move: notes

Slice 48.3 of [`roadmap-P48-xz-seek-adoption.md`](roadmap-P48-xz-seek-adoption.md). The archive's four packages at
`28bfc22` are workspace members — `crates/pgdt-xz-seek` (its `src/` the vendored copy moved, byte-identical before the
retag, and its `tests/`), `pgdt-xz-seek-harness`, `pgdt-xz-seek-fixtures` (the archive's `fixtures-gen`) and
`pgdt-xz-seek-cli`, its binary still `xz-seek` — and `vendor/` and `scripts/vendor_xz_seek.py` are gone. The registers
hold what 48.1 and 48.2 harvested: `decisions/xz.md` (D212–D279), `xz-invariants.md` (XZ1–XZ26) with
`scripts/xz_invariants.py`, KD208–KD219, and UF7 (KD209) and UF8 (KD210), each searched upstream on 2026-12-02.

## What the next slices inherit

- **No byte a cache persists moved.** The library's `src/` changed only in comments and crate paths, so `SeekTable`'s
  serde form is the archive's; `the_serialized_table_is_the_documented_fields` (the crate's tripwire) and `pgdt-query`'s
  `a_saved_cache_hands_its_seek_table_back_to_recognition` and `saved_index_round_trips_exactly` run in the ordinary
  suite and say so. No `CACHE_FORMAT_VERSION` bump.
- **The harness builds only with a backend named for it** (D266: it resolves none of its own), so `check.py` names
  `pgdt-xz-seek/default` wherever a cargo run selects it by `-p` — its alone lint, and an `--affected` round's clippy,
  nextest and doctests (`NAMED_FEATURES`). Rejected: a default feature in the harness turning the library's on, which
  is the passthrough D266 rejects and would put `liblzma` back into the pure build's `--all-targets` lint through the
  library's dev-dependency.
- **The pure build is a linted and tested feature set** (`FEATURE_BUILDS`, `pgdt-xz-seek` under
  `--no-default-features --features xz4rust`, `tested`), and its graph is held by `scripts/unsafe_free.py`, which
  `check.py` runs through its test. Its whole suite is the round's `tested` check (`check.py --tested`, in the image),
  which reaches `tests/taxonomy.rs`'s `BackendUnavailable` arm, `backend::DEFAULT` and `check::imp` as that build routes
  them, and `the_word_names_the_module_that_computes_the_checks`' safe arm; it passes, 208 tests
  (`runs/p48.3-unsafe-free-suite/nextest.log`). Only a set offered to an embedder is `tested`: the allocator, engine
  and profile legs and the instrument stay lint-only, and `release.py suite`, which selects `nextest` by name, never
  runs it (history, 2026-12-02, "Decisions reviewed: the unsafe-free build's suite").
- **`pgdt_xz_seek_decoder_reuse` is declared in `[workspace.lints.rust]`**, a member inheriting the workspace's lints
  being unable to declare a `check-cfg` of its own; every member therefore accepts that one spelling. An extraction
  re-declares it in the package's manifest.
- **`serde_json` moved to `[workspace.dependencies]`**, the CLI and the library's tests naming it beside `pgdt`.
- **Every handle and document citation in the four packages is this repo's**, and each `xz: XZ<n>` and `deficiency:
  KD<k>` marker resolves both ways. Left as they were, being strings or fixture input rather than citations: the
  `FIXTURES` descriptions' `R5`–`R7`, requirement handles of the archive's `initial.md`, which 48.4 imports frozen;
  the corpus stamps' `fixtures-gen` (a rename would rebuild the corpus for nothing); `build_into`'s row numbers, which
  count the archive spec's fixture table; `rng.rs`'s word list.
- **48.4 inherits**: the crate has no README while its manifest's `include` names one, so its extraction section lands
  with it; `source_dirs.py`'s `XZ_SEEK` row still names the deleted `vendor_xz_seek.py`; `repoint.py`'s `vendor/`
  exclusion and its test now guard a directory that does not exist; D14, D127, `release/about.toml`'s comment and
  `compressed.md`'s header still describe the vendored copy.
- **Comments the reads found wrong are fixed** (48.1's and 48.2's lists), and with them a test named for the wrong
  axis: `the_bound_understates_a_stream_that_raises_its_dictionary_mid_stream` (XZ23 renamed with it). Each bin root
  forbids `unsafe` (D27), and the fixtures' and CLI's doc links rustdoc could not resolve are code spans.
- **48.5 inherits**: the harness binaries' procedures in their module docs build on the host and run under
  `contained.py`, since `release.py build` names one binary per package and the harness has five; the bench corpus's
  staging still reads `XZ_SEEK_BENCH_DIR` and cites `CLAUDE.local.md` (`pgdt_xz_seek_fixtures::bench::staging_dir`,
  `main.rs`); the measurement register's `depends` paths name `crates/pgdt-xz-seek/src/` in place of
  `vendor/xz-seek/src/`.
- **The library's modules form one cycle of thirteen**, which `module_graph.py` refuses: it is in `OWED`, for 48.7.
- **The move's comments raise the `repoint` meters**, the live record and the decision register both past their
  budgets: a repoint round, which also trims the rustdoc that re-argues an entry (48.1, "What 48.3 inherits").
