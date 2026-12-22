# P56.3.1 — Runs registered with the owner: notes

What the next slices inherit. The spec is [`../design/roadmap-P56-one-owner.md`](../design/roadmap-P56-one-owner.md),
"Settled"; "D324" and "D327" ([`../design/decisions.md`](../design/decisions.md)) now say a run registers with the owner.

## What is there to build on

- **The guards take the owner, and live beside it in `holdings.rs`**, `source.rs` naming nothing of it, which keeps the
  module edges one way: `ReadingRun::register(holdings, source)` and `ParkedReader::park(holdings, source)` tell the
  owner and then the source, and their drops tell both. `Holdings::set_read_size` and `Holdings::set_policy`
  are public, stated by `announce_read_loop(source, holdings, read, run)` and `granting_wait` beside the source's hints.
- **The source half is still called**, for what a compressed source holds of its own and an entry's decode. 56.4 drops
  it from the guards and the loops, the entry's decode hearing the guard instead (`EntrySource::hint_run`,
  `hint_parked`, which keep only the decode's `Seats`).
- **No plain or archive source forwards a pool hint**: `LocalFileSource` takes the trait's defaults, `EntrySource` and
  `EntryFileSource` answer them with nothing (each is held to declaring every method), `DirectorySource` takes the
  defaults. `MemberSource` still passes them to its file, which is the compressed file a tar inside one lies in.
- **The owner travels further**: `BlockSources::holdings` (a replay's sub-streams register through it),
  `ReaderThread::new(source, holdings, whose)` and `ReaderThread::parks` (a draw parks through it, `Holder::park` taking
  the source and the owner), `Width::probe(source, holdings, …)`, and `scan`, `scan_preamble` taking it after the
  source. `KD203`'s marker is on `Holdings::park`.
- **`CacheMode::open_source(source, &holdings)`**: the suite states a plain file's own (`LocalFileSource::holdings`), a
  wrapper's inner's, and a fresh one for a compressed or fetched source.

## What the suite states that a reader should know

- **A helper handed an erased source states an owner of its own**: `pgdt-query`'s `tests/common`'s `mapped`,
  `dump_over` and `Cold`, `pgdt-fixtures`' `build_index`, `build_map` and `backfill_block`, `pgdt-mapping`'s interior
  tests' `reads`, and a few result-only tests. Such a test's plain file's pool hears no run and no grant, so it checks what
  is read and never what the pool held. Tests pinning pools or waits read through the file's own owner: `bills.rs`
  through `CacheMode::open`, `wait_policy.rs` and the interior tests' `ShortPool` through their inner file's, which
  `ShortPool` registers its `SEATED` run with for the test's life.
- **Wrappers recording hints still see them**, the guards calling the source half; 56.4, dropping it, leaves them
  watching nothing, and each is then rewritten to read the owner.
