# P51.4.1 — A block widened by one piece a fold, or entered at the width where its end is stated: notes

The rule is "D341" ([`decisions.md`](../design/decisions.md)). It is held in three places: `Laps` counts the pieces out
(`crates/pgdt-mapping/src/interior/width.rs`), `Region::end` carries a stated end to the cut
(`crates/pgdt-mapping/src/interior.rs`), and `ChunkedScanner::block_ends_in_hand` searches the leader's chunk
(`crates/pgdt-dump/src/scan/chunked.rs`). It closes a block's part of `KD22`; an `INSERT` run's is 51.6's.

## What was read

By hand and in no figure, `runs/51.4.1-stated-end/`: `README.txt` holds each prediction and what became of it, `run.sh`
takes them all again. Three builds in one sitting: the tree before the ramp, 51.4's, and this one.

- **`KD22`'s probe reads twice its file at 4, 8 and 24 jobs**, where 51.4 read 70 times, and its wall is one job's
  within 0.03 s at the metadata level. What is left is the blocks that cross the end of a chunk, one a chunk, each
  offered to the split and read a chunk further.
- **`mid.sql.xz` back-filled at four jobs takes 6.8 s**, the tree before the ramp 11.4 and 51.4's 17.2: with no piece cut
  past an end, the compressed file is read 1.04 times, against 1.52 and 1.83.
- **Its first parse is no faster than 51.4's**, 15.5 and 16.0 s against 15.5 and 16.1, the tree before the ramp 12.2. The
  review's trial read 15.1, which this sitting does not repeat. 51.4.2 starts from here.
- **One piece wider a fold has its price at 24 jobs**: one large `.xz` table, metadata level, takes 2.22 s, 51.4's 2.06 and
  the tree before the ramp 1.78. At four they are level. A back-fill of it is level with the tree before, 1.76 s.
- **Plain blocks of 300 and 600 MiB, no count stated, settle at four readers in every pass of all three builds**, and
  their medians are within 0.01 s of each other. Over the 600 MiB blocks some passes read 1.20 to 1.28 times the file
  and the rest 1.16, 2 of 5 of this tree's, 3 of 5 of 51.4's and none of the tree before's. That is unattributed; the
  pass's `scan lap` lines would say whether more blocks ended at a width under trial.
- **Each part taken out fails a test** (`mutations.log`).

## What the next slices inherit

- **A block just past a chunk is read about three times**, a first piece of two chunks and the leader's own beside it, the
  most any size reads (`crates/pgdt-mapping/tests/short_blocks.rs`).
- **The first lap of a block is longer**: 69 pieces at 24 readers, so a block shorter than that counts no lap at that
  width. **51.13's** opening-lap column reads slower than the tables on file by that and not by the machine; a block
  whose end is stated opens with 24.
- **51.6** has only lexing to find a run's end, so the leader's search serves a block alone.
- **51.8.1**: an entry still being indexed states no exact extent, so once its blocks are shared among readers they are
  widened a piece a fold, as the forward pass's are.
- **A back-fill refuses a file changed under its map the same way at any count**: a block with no terminator by its
  stated end is `CachedBlockChanged`. At one job a file of the same size holding no terminator at all was refused as
  `UnterminatedCopyBlock`. An archive's unread block raises what it did.
- **What a block read again reads is still whole chunks** (`KD264`): the end bounds where a piece is cut, not how far its
  last read runs.
