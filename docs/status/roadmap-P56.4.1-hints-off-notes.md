# P56.4.1 — The pool's hints off the read contract: notes

What the next slice inherits. The spec is [`../design/roadmap-P56-one-owner.md`](../design/roadmap-P56-one-owner.md),
"Settled"; "D327" and "D162" ([`../design/decisions.md`](../design/decisions.md)) are rewritten to it.

## What is there to build on

- **`ByteRangeSource` has no `hint_run`, `hint_parked`, `hint_read_size` or `hint_wait_policy`.** The guards
  (`RegisteredRun`, `ParkedReader`) tell the owner, and `announce_read_loop` and `granting_wait` state the read size
  and the wait to it (`Holdings::set_read_size`, `set_policy`). The hints left on the contract govern a source's own
  decode or transport: the floor, the cancellation, the in-flight identity and an archive's entry decode.
- **What a source holds for its own readers is `Sealed::readers`** (`source/holdings/owned.rs`), a crate-private
  `Readers` the guard tells beside the owner: an archive's compressed entry answers its `Decoding`, its decode and the
  `Seats` of its readers, and every other source `None`. `OwnedSource` carries it: `built` takes it, `wrap` and
  `wrapped` keep it, and `ownerless`, `unseated` and `paired` hold none — an oracle's unseated entry keeps its decode
  until it drops, which changes what it holds, never what it reads. It sits on the sealed supertrait, not on
  `BuiltOver`, so no public signature names a crate-private type.
- **A test reads what an owner is told by tapping it** (`Holdings::tap`, `pgdt_io::internal::Told`, behind
  `test-support`): a run's reader beginning and ending, a park and a resume, a read size, a wait, in the order told.
  Every recorder in the suite — `reading_runs.rs`, `wait_policy.rs`, `ledger.rs` in `pgdt-query` and `pgdt-mapping`,
  `climb.rs`, the replay's and the context's tests — taps the pair's owner; the wrappers that only forwarded are gone.
  A tap added per pairing counts each pairing's owner: `ledger.rs`' `Gated`, paired with a fresh owner at every
  `shared()`, taps each.
- **`ShortPool` states its owner's read size and grant on to its file's** by a tap on the unseated owner, which is how
  its test still seats its pool apart from the pass while granting it the leader's wait.

## Negative results

- **An oracle's pair is unseated, so what its loops state reaches a fresh owner** (`pgdt-fixtures`' `Oracle`): the
  structural-scan wait test reads `pgdt_dump::scan` rather than `build_index`, and the back-fill parking test hands
  `backfill_block` an `Oracle` of its own that taps the owner it pairs with. *Rejected:* a door in `pgdt-fixtures`
  naming an oracle's owner, which is fresh on purpose (D327).
- *Rejected:* recording at reads what the owner holds then (its runs, its parks), in place of a tap: a run that
  registers and reads nothing goes unseen, and an order of statements is lost.
- **Every bill and pool is as 56.4 left it** (`crates/pgdt-query/tests/bills.rs`, unchanged).
