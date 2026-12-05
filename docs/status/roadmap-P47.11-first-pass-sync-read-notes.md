# P47.11 — a gzip first pass's synchronous read: notes

What the reader rows, `47.7` to `47.10`, inherit from a local gzip first pass
giving the synchronous read
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The fix"; [`../design/decisions.md`](../design/decisions.md), "D126", "D280").

## What landed

**`BlockingRead` holds an open-end read, `read_at_most`, beside the exact
one**, answering as `ByteRangeSource::read_at_most` does: the plain file
within its length as it stands, the local compressed file within the
plaintext its index states, both through `read_within`.

**A local first pass gives one from its first read.** Its body is
`Shared::read_pulled`: the frontier's job, run under the pass's lock on the
calling thread, handing over there where it meets the end, and the indexed
source's synchronous read once it has. The pass's async read is that body on
its kept thread, so the two share one pass, and its lock, not `turn`, is a
local read's turn; `turn` serialises a fetched feed's reads alone. The serve
loop the two share is `Pass::pull`. A fetched first pass declines before the
end and after it.

## What the reader rows inherit

- **Ask at the reader's start, on the runtime.** Tasks ahead of the frontier
  run on the runtime `blocking_read` was asked on. Asked outside one, that
  reader's reads lift none of their own: the frontier runs what an earlier
  async read's lift allows, or none.
- **A loop reading to an open end now holds one on a cold `.gz`**, by
  `read_at_most`, short only at the end: `47.9`'s serial loop reads a cold
  gzip on its kept thread through it, and that row's placement run is where
  the frontier shows on the loop's thread.
- **It blocks on the pass's lock and on a task ahead**, beside the file and
  the pool. A pulled frontier waiting for a task no blocking thread has
  started runs it on the calling thread, as it did on the kept one.
- **The hand-over runs on whichever thread meets the end**, under the lock,
  retiring the kept thread where an async read had started one.

## Negative results

- **Nothing was timed, and no placement run was read.** The serial loop has
  no kept thread before `47.9`, so a run now would show only the crossing
  that row removes (the spec's "Slices", `11`). `gzip-first-pass`'s A/A is
  `47.12`'s.
- **A child module holding the shared body made a module cycle**, the pass's
  state and the body each naming the other, so the body is in
  `first_pass.rs` and the loop below it in `pass.rs`. `first_pass.rs` now
  stands further past its soft function limit than it did, a seams round's.
