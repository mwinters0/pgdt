# The arc's shape, forecast

**A forecast of the tree as the archive arc ends** ([`roadmap.md`](roadmap.md), "The archive arc"), drawn before the work,
so each phase has something to place against and to correct. It is a prediction and binds nothing:

- **Nothing is held to it.** No script reads it, and `module_graph.py --design` stays for a phase's own settled moves.
- **No spec gives it as a reason.** A placement stands on its own reasons in its own spec, and one that departs from
  the forecast is no defect.
- **Each phase's grilling reads it, says what the phase before showed it had wrong, and redraws it.**
- **P53's last slice before its sitting replaces it** with `overview.md`, which says what is, and deletes this file.

What is settled is in a spec or the register and is cited here, never the other way.

## The layers

**One read contract, three kinds of source, each source one kind.**

1. **Where bytes are**: a local file, a remote object. Nothing beneath.
2. **Which bytes are one stream's**: the whole of what is beneath; a custom entry's chunks without their framing; a
   tar's member; a directory's file.
3. **A stream decoded**: readers claim parcels of its text from one cache, whoever fills them: a reader from a
   checkpoint where the stream is indexed, and where it is not yet, its pass's frontier, ahead of its readers where
   rows are gathered and inside one's read where they are not. Over whatever is beneath, driven on its reader's thread
   where that gives a blocking read and awaited where it declines ([`decisions.md`](decisions.md), "D15").

```
plain dump          file
dump.gz             decoded(file)
tar.zst             member(decoded(file))
custom, compressed  decoded(entry(file))
directory           decoded(file of its own), an entry
-Fc | gzip   (P53)  decoded(entry(decoded(file)))
over HTTP    (P53)  any of them, the file a remote object
```

**Beside the stack, not in it**: the owner of what an opened dump's readers hold, its budget, pools, parcel cache,
standing decoders and runs; the table of indexes by stream, the cache's; and the fold, the one scheduler of a block's
or a run's pieces, in file order, over whatever source cuts them.

**The line the layers above read through**: a block's position resolved to a source paired with its owner, asked to
read, to advise how it is cut, and what a reader of it holds. Above `pgdt-io` a pallet or a parcel is named to word a
message and for nothing else, and no cut names either.

## What is forecast beyond the open phase

- **Every decode is fed windows of bytes read through the read contract**, on either driver, a file's own positioned
  read going, so the two arms differ only in how a window arrives. P53 decides, on P50's probe of it, when a fetched
  entry wants windows of de-framed bytes ([`roadmap-P53-archive-reach-inbox.md`](roadmap-P53-archive-reach-inbox.md), "A
  decode fed windows of bytes through the read contract is returned to here").
- **P52's entries are pieces in the fold's queue**, readers seated across entries as their parcels arrive.
- **`source/` says its layers in its tree**: the transports, the framings and the compressed layer as three named
  groups, the owner's modules a fourth beside them.
- **A reader is told which memory object blocks and which only counts**, in one picture, and why the scan keeps an
  account of its own beside DataFusion's pool.
- **The page an outside reader starts from walks one query down the layers**, plain, compressed and archive, with a
  glossary giving the field's word beside each of ours.

## What a cold reader said

Three readers, each told it was a query engine engineer reading the tree cold, traced one query from its SQL to the
`pread` and placed three features, over the tree at `75e93269`, and three more over P50's at its wrap and P51's at its
own. Their briefs and reports are `runs/blind-read-20261224/`, `runs/blind-read-20261226/` and
`runs/cid/blind-read-20270101/`, on the machine that sat them. **The three agree but where a line says otherwise.**

- **The structure holds.** Each found the whole path, an archive's fork with it, and placed all three features where
  [`concepts.md`](concepts.md) would, two of them without the map.
- **Each asked, unprompted, for the same four things**: a page walking one query down the layers; a glossary with the
  field's words; doc comments that open by saying what the item does, its reasons after; a picture of what wraps what,
  the byte sources for two of them and the memory objects for the third.
- **The prose cost more than the code**: comments arguing decisions and rejected alternatives, sentences built as the
  record's are, and ids that mean nothing without the record.
- **Names that misled two or more**: `partition.rs` in `pgdt-io`, `stream/partitions.rs` and
  `stream/replay/partition.rs`; gzip under `deflate`; which of `ScanBudget`, `Arrangement`, `Ledger`, `DecodeBudget`
  and `CheckpointBudget` enforces the limit; the four middle crates by name.
- **At P50's wrap**: the archive's fork is one step, a source an entry decoded as a file is, and no reader takes two
  `EntryRead`s for one, there being one. All three want `replay` called a scan, where one did. New to it are
  `source/compressed/entry.rs` beside `source/entry/compressed.rs`, which one could not tell apart, and what
  `CompressedEntry`, `CompressedFileSource` and a first pass each own of an entry's first read, which another could not.
- **At P51's wrap**: the same four things are asked for. Two would split `stream/replay.rs`, or the loop that scans in
  it, and the third names its length. New among the names are two types called `Draw`, the provider's and `pgdt_io`'s,
  which all three met, and `Hold`, `ParcelHold`, `Holdings` and `Holder`, which one could not tell apart.
- **Memory is where each stopped**: no `MemoryReservation`, an account of our own beside the pool's limit.
- **The map helped and did not read**: the one reader given it placed faster, could not parse its longest lines, and
  wanted a row a concept with a plain sentence.

## The reading it is checked by

Sat at each wrap of the arc and read against the one above: three fresh agents, Sonnet at medium effort, by the
maintainer's word, each given this brief, one of them `concepts.md` besides, and from P53 on `overview.md`.

- **Who it is**: a query engine engineer who knows DataFusion, Arrow, Parquet readers and object stores, reading the
  tree for the first time to review it.
- **What it may read**: `README.md`, `docs/manual/` and `crates/`; nothing else under `docs/`, no `CLAUDE.md`, no
  `scripts/`. No build, no test, no LSP. About fifty tool calls.
- **Trace**: `pgdt sql --source dump.sql.gz`, its cache present, and `SELECT count(*) FROM public.orders WHERE
  customer_id = 42;`, from the SQL to the `pread`, saying where the table is registered, the scan planned and cut, the
  filter prunes, compressed bytes are decoded, rows become Arrow and memory is bounded; then the lower half over a
  `pg_dump -Fc` archive of gzip entries.
- **Place**: a dump read from S3 with credentials; bzip2; a Bloom filter a row group and column.
- **Log**: each term it had to work out and where it found a definition; each wrong turn; each pair of modules it
  could not tell apart; what surprised it; the five changes that would have saved it most.
