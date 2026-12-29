# P49 — what the merge to `main` allocates

Register entries P49 wrote on `he`, each under a `TBD<n>` until the merge gives it a number
([`roadmap-P49-postgres-19.md`](roadmap-P49-postgres-19.md), "How this phase runs"). For each: move its text to the
register it names, allocate the next number there, move that register's watermark, and replace the `TBD<n>` wherever
`rg -w 'TBD<n>'` finds it. Delete this file when it holds none.

The next free is `TBD2`.

## `TBD1`: an out-of-band row, blocking P49, taken before 49.2

**A run over a source declining the read on a reader's thread is held to no limit on decodes.** In
`a_run_s_piece_decodes_the_parcel_it_is_in_once` (`crates/pgdt-mapping/tests/parcels_alive.rs`) the two arms so read, at
two readers and at four, lose their limit of three decodes more a pallet. They keep the rows, the parcels alive against
the bill, and that no place is told. The three arms over a source that declines nothing keep theirs, five past the
file's parcels. The test's comment says why.

- **Why**: such a piece views no parcel between two chunks, so one is dropped whenever the other readers decode enough
  while its thread waits. The count is the scheduler's, with no bound to state: of 239 parcels the four readers make up
  to 308 decodes where 284 are allowed, and 12 copies at once on 14 CPUs fail 39 runs of 48
  (`runs/49.1-parcels-load/README.txt`). *Rejected*: a wider number, which a busier machine passes; the limit kept at two
  readers, where no run has passed it and the cause is the same.
- **It lands in a commit of its own**, the test alone, checked before 49.2 begins.
- **At the merge**: where `main`'s test has already lost the limit, take `main`'s and drop this entry, no number
  allocated.
- **The decodes made again are P51's to answer**, a fetched dump's each fetched again too, by the code and no run. A
  `KD<k>` owned by 51.11 was asked of `main`'s session on 2026-12-29. Where `main` holds none at the merge and 51.11 has
  not answered them, file one.
