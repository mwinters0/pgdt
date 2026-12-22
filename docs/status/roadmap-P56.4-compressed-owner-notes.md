# P56.4 — The compressed arms and the first pass under the owner: notes

What the next slices inherit. The spec is [`../design/roadmap-P56-one-owner.md`](../design/roadmap-P56-one-owner.md),
"Settled"; "D324" and "D327" ([`../design/decisions.md`](../design/decisions.md)) are rewritten to it. The row was
split at the read contract: 56.4.1 is the remainder ([2026-12-22](history/2026-12-22.md), "56.4 split at the read
contract").

## What is there to build on

- **What a compressed source holds is held by its owner through `Held`** (`source/holdings.rs`): a trait the owner
  tells, under the lock its `Seats` change under, as a run registers or ends, a reader parks or resumes, and a loop
  states its read size or its wait. `Holdings::hold` keeps each weakly, as long as its source lives, and settles it at
  once for the runs, parks, read size and wait as they stand. Two implement it: `DecodeBudget` (its chunk and parcel
  pools, which it apportions as before, and its standing decoders, which it now owns rather than making one per
  call), and the first pass's `Shared` (its chunk pool, at `POOL_DEPTH` under the runs' bytes).
- **The owner's `Seats` is an `Arc`** (`Holdings::seats`), which a budget's `ParcelCache` and `Standing` count their
  readers by, so a compressed file's decoders and retained parcels follow every run registered with the dump's owner.
  `Holdings::together` answers the runs as one, which a gzip pass's tasks ahead are afforded by.
- **Every compressed source is `BuiltOver`**: `CompressedFileSource`, `FetchedCompressedSource` and `FirstPass` hold
  the owner they were built over, and none is `Ownerless`. The public constructors make an owner of their own, as
  `LocalFileSource::open` does; `with_index_in` on either arm builds over a given one, which only the hand-over states.
  `Recognized::built` pairs what `open` and `open_remote` build with its own owner; `Recognized::alone` is left to the
  plain remote object, behind `http`.
- **The hand-over replays nothing**: the indexed source is built over the pass's owner and sized as it is built. A
  cancellation and the in-flight identity are told the transport alone, which the indexed source fetches through;
  the pass's `Hints` and `Runs::replay` are gone.
- **No compressed source acts on `hint_run`, `hint_parked`, `hint_read_size` or `hint_wait_policy`**, and `MemberSource`
  stopped forwarding them to its file. The guards and the loops still call them, for an archive's compressed entry's
  decode (`EntrySource::hint_run`, `hint_parked`) and for the suite's wrappers recording them.
- **The suite registers a run through the owner**: `test_support::read_under` and `heard` take a `BuiltOver` source or
  a pair (`Registers`) and tell the owner and the source as the guard does; the codecs' `arms` answer pairs. Tests of a
  compressed source's pools state read size and wait to `owner()`.

## What the pins show

- **Every bill and pool is as 56.3.2 left it** (`crates/pgdt-query/tests/bills.rs`): a first pass's file still holds
  three pools after its hand-over, the pass's chunk pool beside the indexed source's two. *Rejected:* one chunk pool
  for the pass and its indexed source, which would make it two — a fetched indexed source's chunk pool never waits
  (`FetchedCompressedSource::budget`), and a pass's takes the loop's grant, so the one pool would need two policies.

## What 56.4.1 meets

- **The four pool hints are acted on by one production source**, an archive's compressed entry (`EntrySource`), and
  declared as nothing by `EntryFileSource` and `MemberSource`, which the "every method" tests hold them to. Taking them
  off `ByteRangeSource` leaves the guards telling the entry's decode alone, which the spec has the guard registering
  the reader tell.
- **The wrappers recording hints still see them** (`pgdt-query`'s `reading_runs.rs`, `wait_policy.rs`, `replay/tests.rs`'
  `Recording`, `pgdt-mapping`'s `context/tests.rs`' `Announced`, `interior/tests.rs`, `ledger.rs`' `Parks`), as do
  `test_support`'s `ParkCounting` and `read_under`/`heard`'s source half; each then reads the pair's owner.
