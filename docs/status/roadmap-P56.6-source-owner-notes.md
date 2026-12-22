# P56.6 — A source and its owner one value: notes

What the next slices inherit. The spec is [`../design/roadmap-P56-one-owner.md`](../design/roadmap-P56-one-owner.md),
"Settled"; "D327" ([`../design/decisions.md`](../design/decisions.md)) is rewritten to it.

## What is there to build on

- **The pair is `pgdt_io::OwnedSource`, in `source/holdings/owned.rs`**: a source and the `Holdings` it was built over,
  dereferencing to the source. It is made four ways only: `OwnedSource::from` or `built` for a source built over an
  owner, which answers its own through the sealed `BuiltOver` (the plain file, a directory, an entry's file, an entry, a
  tar's member, which now holds its file as a pair); `wrap` or `wrapped` for a wrapper, keeping the inner's owner,
  `wrapped` handing back the wrapper's own type beside the pair; `ownerless` for a type implementing the public marker
  `Ownerless` (the compressed and fetched sources, the remote one, the suite's in-memory sources); and `unseated`, behind
  `test-support` ([56.6.1](roadmap-P56.6.1-unseated-notes.md)).
- **Every boundary passing the two together takes it**: `Recognized::Source`, `Opened::source`, `MapRun::source`,
  `Dump` and `Table` (their `source()` answers the pair), `ReadContext::source`, `BlockSources` (the file and each
  block's), `block_source` and `entry_source`, `EntrySource::new`, `in_file`, `EntryFileSource::open`,
  `MemberSource::new`, `announce_read_loop`, `scan`, `scan_preamble`, `ReaderThread::new` and `reads` (its `source()`
  is what a reader parks with), `Width::probe`, `Holder::park`, and the guards: `ReadingRun::register(&pair)`,
  `ParkedReader::park(&pair)`. `CacheMode::open_source(pair)` takes one argument.
- **The fixtures' oracles pair their own** through `pgdt_fixtures::Oracle`, which `build_index`, `build_map` and
  `backfill_block` take: an `Arc` or a pair is read through the same source under a fresh owner, and a
  `LocalFileSource` or `CompressedFileSource` in hand is opened again by its path, the oracle reading through a
  descriptor of its own.

## What the suite states now

- **The helpers carry the file's own owner**: `pgdt-query`'s `tests/common` (`mapped`, `dump_over`, `Cold`) and each
  test file's opener take or answer a pair, and the suite's wrappers over a local file are built by `wrap` or
  `wrapped`, or answer `owned()` over an `Arc` of their file, so a parse through any of them registers with, grants to
  and sizes the pools its reads take from. A fresh owner is stated only by a type declaring `Ownerless` or by `unseated`.
- **The interior tests' `ShortPool` is paired `unseated`**: its file's pool must seat the test's `SEATED` run alone,
  so the pass registers with a fresh owner while the grant and the read size reach the file's through the hints it
  forwards.
- **`pgdt-io`'s own tests of a compressed source's pools** state a run to the source through `test_support::heard`,
  the guard's source half alone: nothing there is the owner's until 56.4.

## What 56.4 meets

- **The guards still call the source half** (`hint_run`, `hint_parked`), for a compressed source's own pools and an
  entry's decode. Dropping it leaves the wrappers recording runs and parks (`pgdt-query`'s `reading_runs.rs`,
  `replay/tests.rs`' `Recording`, `pgdt-mapping`'s `context/tests.rs`' `Announced`, `ledger.rs`' `Parks`) watching
  nothing; each then reads the pair's owner.
- **A compressed source built over the owner stops being `Ownerless`** and gains `BuiltOver`: every `ownerless` call on
  one, the suite's and `Recognized::alone`'s, then becomes the pair the first pass or the open makes.
