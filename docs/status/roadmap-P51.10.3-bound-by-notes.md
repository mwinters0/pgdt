# P51.10.3 — A run its budget alone holds back says so: notes

A first pass that its run's budget alone keeps from decoding ahead of its readers says `bound_by="budget"` on `scan
arrangement`, with what the pass and the count asked would hold; one its source leaves to one reader at any budget says
`source`, with no bytes. The rule is "D64" ([`decisions.md`](../design/decisions.md)); the code is
`Partitioning::unafforded`, which the pass's advice and an unread entry's both state, `Holdings::short_of_a_decode`, and
`shortfall` in `pgdt-mapping`'s `interior.rs`.

## What it does not say elsewhere

- **The advice carries the whole bill and not a number**, the source not being told the count, which is the leader's.
- **The budget is asked last**: one worker, rows nothing records, a fetched stream and an entry no run reads are each the
  source's, whatever the budget holds.
- **With no `--jobs` the line is not said**, the carve lowering the count to what the budget holds, and `resolved the
  arrangement` saying so ("lowered from 24 by the stated allowance").

## Left

- **Tables read after the pass has ended are arranged inside its bill**, so a zstd or lz4 dump with several in its last few
  parcels says `jobs=3 asked=4 bound_by="budget"` at its end though the pass ran at the count, and no `--memory` raises
  that budget. It was so in 51.10.4's build; found here, it widens `KD267`. **A one-table dump whose budget is short says
  its line there too**, a block's being said once it is read, and more `--memory` seats what it asked for
  (`runs/cid/51.10.3-review/order.log`); the manual says how to tell the two apart. 51.10.5
  is to leave the first unsaid, and to name no bytes for blocks read again after the pass; the readers stay `KD267`'s.

## Evidence

- `runs/cid/51.10.3-bound-by/say.log`, by hand and no figure, 51.10.4's build beside this one over a dump of ten tables
  (`cells.txt`, `say.sh`): at 800 MiB and 4 jobs, zstd, lz4 and gzip each named the source and now name the budget, with
  the bytes `resolved the arrangement` gives 4 workers at 6 GiB in each. The metadata level still names the source, and
  every other line is unmoved.
- `mutations.py`, in the same directory, takes each part out in turn, and a test fails for each (`mutations.txt`; two
  survived there, and fail in `mutations-2.txt` once their tests were made to ask).

## What the next slices inherit

- **51.10.5**: `streams`, in `crates/pgdt-mapping/tests/first_pass_shortfall.rs`, makes its tar's last member long so that
  no table is first read after the pass has ended. That case becomes a test, and the comment there goes. The manual's
  sentences on a line after `first pass complete` ("Status on stderr") are of the tree before it.
- **51.11**: once a fetched pass is shared under a stated count, its budget may be what holds it back:
  `Shared::open_partitions` leaves `is_fetched` out of what may be short, and
  `a_fetched_pass_never_runs_ahead_of_its_readers` holds it to that. Its tables left as the pass ends are to go unsaid
  by 51.10.5's rule, which lands first for it.
- **51.13 cannot meet the line at a pass's end**: its first parses above one job read a file of one table, or a gzip one,
  and `cache-written`'s 32-table dumps are read at one. `control_zst_long_tail` is read by one cold query at one job.
  Neither check reading `arranged_jobs` covers a first pass (`parse_reader_problems`, `strict_cell_problems`).
