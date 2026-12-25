# P50.10 — One first pass for every codec: notes

A gzip file's first pass is the pass every codec shares (`Pass<C>`, `compressed/first_pass/serial/`), over a frontier
that runs its tasks ahead within its own step (`Frontier`, `deflate/first_pass/ahead.rs`); the decision is
[`decisions.md`](../design/decisions.md), "D326". It fit, so nothing that blocks it is filed for P51; what P51's inbox
gains is that a zlib stream inflated ahead needs another frontier and no other pass.

## What the slices after inherit

- **For the wrap, no figure has been read of this.** `gzip-first-pass` is where the join would show: each step of a
  gzip file's frontier now goes through the feed the other codecs' do.
- **For the seams round before the wrap, two things are left as they stand.** `serial` and the `Serial*` traits name a
  pass whose frontier may run tasks ahead; and `CodecPass` has one implementor, `Pass<C>`, so the shell could be written
  over `SerialCodec` and that trait go.
- **For P51, the wait is the frontier's alone**: `Step::waits` from a decode behind it is a bug the pass panics on, so a
  decode behind that inflates ahead has to be given the shell's await too.

## What else is so

- **Two things a gzip file's own pass did were not needed.** A pass resumed and placing nothing since answered the index
  it was handed, and a decode resumed in the open pallet had its index cut to the last checkpoint; `pgdt_gzip_seek`'s
  `index()` answers both already.
- **A step given any input takes some** is what lets one feed serve both frontiers, a step that moved nothing being read
  as the stream's end. `a_pass_fed_a_few_bytes_at_a_time_reads_every_file_whole` holds the parallel pass to it.
- **`KD156` is closed, every codec's**: a window the store refuses has its checkpoint taken back, so the index a stopped
  pass answers resumes. The join would else have given a resumed gzip pass the defect it was the exception to.
- **A zlib stream's completion line counts `members`**, as a gzip file's does, where it counted `frames`.
