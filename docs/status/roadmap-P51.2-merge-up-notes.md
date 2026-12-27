# P51.2 — A piece's row groups merged up as it is absorbed: notes

A block merges whenever it passes its cap, whatever pieces it has out, and a piece gathered at a finer size is folded in
at the size the block has reached: "D82" ([`decisions.md`](../design/decisions.md)), `Groups::merge_up`
(`crates/pgdt-mapping/src/statistics/gather/gatherer.rs`).

## What 51.3 inherits

- **The fold may absorb a piece at any time, the rest still gathering**: nothing in the gatherer asks for a drain to
  merge. `gathered_in_pieces` (`gather/tests.rs`) already folds the oldest piece alone while its siblings stay out, in
  half its rounds, and holds the block to its cap after every fold.
- **One thing there still rests on the drain**: `BlockGatherer::join`'s doc says no other observer updates the account
  while a piece is half moved, pieces being folded with none gathering. A rolling fold ends that. The move is one update
  at each end and by differences between, so it should stand, but it was read only over drained windows: 51.3 owes the
  instrument's test, `crates/pgdt/tests/statistics_account.rs`, over its own fold, and that sentence rewritten.
- **A piece is made at the size its block holds then**, so under a rolling fold only those out as a block merges are
  merged up, and one of them can be several doublings behind.

## What was read

- **No leg of the instrument's test reaches `merge_up`**, a block passing `BLOCK_MAX_ROW_GROUPS` only past 4 GiB at the
  default size. It was read by hand with both constants cut: `runs/51.2-merge-up/`, `README.txt` what it was to show,
  `trial.py` putting the change in and out, `loop.log` the output. Every leg held, and a charge left unmoved in the
  merge failed it. 51.3 can run the same trial over its fold.
- **What a merge-up costs in time is unread.** It runs on the leader, a group and a column at a time, and only for the
  pieces out as a block doubles, so at most one window of them a doubling; the phase's sitting times a pass whole.

## Negative results

- **The piece is not doubled in place, then joined.** Its first group is held open apart from its closed ones, so an
  even-numbered one takes the front of every list at each doubling. Folding each group into the block's open one is one
  pass whatever the ratio, by the two steps a row's group already takes, absorbed and closed.
- **The move of whole lists stays where the sizes agree** (`Groups::append`), the case of nearly every piece: folding
  group by group there would read every keyed bound's text again.
