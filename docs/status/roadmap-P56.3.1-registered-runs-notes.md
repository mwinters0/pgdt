# P56.3.1 — Runs registered with the owner: notes

What the next slices inherit. The spec is [`../design/roadmap-P56-one-owner.md`](../design/roadmap-P56-one-owner.md),
"Settled"; "D324" and "D327" ([`../design/decisions.md`](../design/decisions.md)) now say a run registers with the owner.

## What is there to build on

Where the source and its owner are two arguments below, 56.6 makes them one value
([notes](roadmap-P56.6-source-owner-notes.md)).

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

- **The helpers carry the file's own owner since 56.6**, but the fixtures' oracles (`build_index`, `build_map`,
  `backfill_block`), which state one of their own by name. Tests pinning pools or waits read through the file's own
  owner: `bills.rs` through `CacheMode::open`, `wait_policy.rs` through its inner file's, and the interior tests'
  `ShortPool`, paired `unseated`, registers its `SEATED` run with its file's for the test's life.
- **Wrappers recording hints still see them**, the guards calling the source half; 56.4, dropping it, leaves them
  watching nothing, and each is then rewritten to read the owner.
