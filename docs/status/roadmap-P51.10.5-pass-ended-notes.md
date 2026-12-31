# P51.10.5 — What a run says once its own first pass has ended: notes

`scan arrangement` names bytes only where some allowance seats what was asked, and says nothing of a table first read
after the run's own first pass has ended. The rule is "D64" ([`decisions.md`](../design/decisions.md)); the code is
`Carved` in `pgdt-mapping`'s `context.rs`, which `arrange` and `shortfall` ask in `interior.rs`, and
`Arrangement::most_budget`.

## What it does not say elsewhere

- **The bytes are held to the most the run's request is carved at any allowance**, at the count recommended before an
  allowance lowered it, and never to which run built the index: so an entry this run indexed names them where an earlier
  run's index of another was carved for too, and a gzip dump's blocks read again do, its pass billed past its index.
- **Whether the pass has ended is asked of the whole file** and not of the block's own source: a tar's member states its
  length while the file round it is still being indexed. An archive's entry read for the first time has a pass of its own,
  which cannot have ended before it.
- **Read again is said by the read**, `ReadContext::again`: a back-fill's, a strict check's and a query's census alike.
- **A pass that ends while a block is being arranged** has it arranged again, unless the pass placed the cut already.
- **An embedder's own cost is its budget outright**: `ArrangementRequest::worker_memory` says that a run short of a reader
  names no bytes past what it comes to at the count.
- **A file of one piece names no bytes**, whichever run indexed it: no allowance seats a second reader of it.

## Left

- **The line speaks for the run off the first table short**, so an archive's entry of one piece, or a table whose rows are
  passed by, can say `source` of a run that shares the rest; an indexed file whose block the budget does not hold names the
  source too, with one reader's bytes; and the budget's bytes are that table's bill and not the run's. Each is 51.10.6's
  ([why](history/2026-12-31.md)).
- **A back-fill keeps a flag of its own**, so a run can say a second line, as before.
- **Every reader `KD267` names is still missing**; only what is said of them has moved.

## Evidence

`crates/pgdt-mapping/tests/first_pass_shortfall.rs`, a test for each case the row lists.
`runs/cid/51.10.5-carved/mutations.py` takes each part out in turn, and a test fails for each (`mutations.txt`). The
arranging again above has none, being a race between two threads. No figure is touched and no reading was taken.

## What the next slices inherit

- **51.10.6**: `Carved` keeps the dump's own file only where it was not indexed, and `most_budget` is at the count
  recommended before an allowance lowered it, not at the one `asked=` says.
- **51.11**: a fetched pass's tables left at its end go unsaid already, `Carved` asking the file and not its transport. Its
  bill moves `most_budget` with it.
