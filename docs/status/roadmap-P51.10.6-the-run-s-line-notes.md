# P51.10.6 — `scan arrangement` says what is the run's: notes

The line names the budget where some budget would seat another reader and else the source, says nothing of what leaves one
table fewer readers for its own sake, and names the run's bill at a count typed. The rule is "D64"
([`decisions.md`](../design/decisions.md)); the code is `delivery` in `pgdt-mapping`'s `interior.rs`, `Carved` in its
`context.rs`, and `Partitioning::held_back`, by which an open stream says whether its rows or the budget keep it to one
reader.

## What it does not say elsewhere

- **Whether a run gathers or checks is `StatisticsRequest::row_work`**, which `pgdt parse` resolves its arrangement by and
  the pass reads the silence of a table passed by off, so the two cannot part.
- **An entry's own pieces are asked of its source, and the file's of the dump's**: a directory's entries are each a file of
  their own, and its dump's source, a table of contents, is asked nothing.
- **An uncompressed entry of a custom archive, read first, still names the source** whoever's rows it reads, every other
  being as short; indexed, it is cut as a member is.
- **No archive is fetched** (`archive::met` refuses one), so the rule's "as a fetched tar is" has no case; what is true
  of an entry whose whole file is one piece covers it.
- **The whole-range questions are asked only of a table short of the count, or past its file's last cut**, so a dump of many
  blocks whose readers are seated pays nothing for them.

## Evidence

- `crates/pgdt-mapping/tests/first_pass_shortfall.rs`, a test for each case the row lists, `crates/pgdt/tests/remote.rs`
  for the fetched one, and `context/tests.rs` for the bytes. Seven of them fail over the tree before (`old.txt`); those of
  the line kept pass there, as they are to.
- `runs/cid/51.10.6-line/mutations.py` takes each part out in turn, and a test fails for each (`mutations.txt`; two
  survived there, and fail in `mutations-2.txt` once their tests reached them).
- `say.log`, in the same directory, by hand and no figure: the manual's `scan arrangement` line, over a file of five
  24 MiB blocks. The `scan started` beside it there, and the startup lines of the manual's other sample, are an earlier
  build's over the koji dump and were not re-taken: that build's budget at 24 workers is 1 MiB under what this one names.
- No figure is touched and no reading was taken.

## What the next slices inherit

- **51.11**: `Shared::open_partitions` keeps a fetched pass from saying either cause, and
  `a_remote_first_pass_names_its_source_whoever_s_rows_it_reads` and `a_fetched_pass_never_runs_ahead_of_its_readers` hold
  it to that: both move once it is shared under a stated count, a table passed by then going unsaid.
- **51.13**: a line is now missing where every piece of an indexed file has a reader, short of the count or not.
