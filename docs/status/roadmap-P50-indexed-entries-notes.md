# P50 — An archive's large entries read again by index: notes

What P51 and the phases after it inherit, and what the spec does not say. The decisions are
[`../design/decisions.md`](../design/decisions.md), D313, D326 and D330 to D336, with D305 and D308; the spec is
[`../design/roadmap-P50-indexed-entries.md`](../design/roadmap-P50-indexed-entries.md). The slice notes this
consolidates are in git at `ab47b549`.

## What the phases after it build on

- **A compressed entry is read as a compressed dump is.** `CompressedEntry` (`source/entry/compressed.rs`) runs the
  first pass every codec shares over the entry's stream, files its index with the dump, and reads by that after; a
  custom archive's chunks are put together by position under it (`ChunkedStream`). An uncompressed custom entry is cut
  at places its first read kept (`PlacedChunks`). Both kinds of place are `ArchiveEntry::places`, in the archive's map.
- **A pass is one type over a codec, `Pass<C: PassCodec>`** (`compressed/first_pass/pass.rs`), and its shell
  (`FirstPass<C>`) the one place a read waits for it. A gzip file's tasks ahead are its frontier's alone. **For P51**, a
  zlib stream inflated ahead needs another frontier and no other pass; `Step::waits` answered by a decode behind the
  frontier is a panic, so a decode behind that inflates ahead has to be given the shell's await too.
- **What a dump is, is asked of `OpenedDump`**, its owner's, never of a source. A row of its table must reach no source
  holding the dump, or neither is freed: a source files its codec and a pass its decodes, never themselves. A transport
  built over an owner would leak the same way; `RemoteSource` holds none.
- **Parcels are shared by sharing the index**, their key the `Arc<dyn Codec>` a source decodes by: a plan building a
  source a block hands each the same `Arc`, or each decodes the other's parcels again.
- **For P52, first passes over one owner share one chunk pool `POOL_DEPTH` deep**, so under a granted wait the readers
  past four wait on it. One charge covers a first pass and an indexed read alike ("D333"), so an allowance lowers an
  archive's count further than a compressed dump's.
- **Both koji archives' caches are kept** (`runs/p50.11-koji-archives-20261225-0345/full/`), and any change of the
  cache's format refuses them. Each archive gave every answer it was held to: the plain dump's rows, columns and types
  of every table, and `pg_restore`'s rows of the columns read by index.
- **An indexed custom archive's cache is larger**: koji's is 157 MB where one holding no index was 13 MB.
- **An archive's figure is `archive-entries`**, nine legs over archives `scripts/generate_archive_input.py` writes, its
  A/A clean in all nine cells. No leg states no `--jobs`, and none reads an uncompressed archive again.

## What the phase's price reads

Its sitting is `34730d76` against `4a9aa2d5`, the commit before P56 (`runs/p50.13-sitting-20261225-1412/READING.md`), so
it reads P56 and P50 both. **Every cell it names is the maintainer's to accept and was accepted**, none reworked; each is
filed for P58 with what is known of its cause
([`../design/roadmap-P58-cost-of-shape-inbox.md`](../design/roadmap-P58-cost-of-shape-inbox.md), "P50 accepted its archive
cells, and found what two of them are").

- **A repeat query of an archive is about 70% faster than it was, and no run's bill rose** (`bills.rs`).
- **Two must-pass lines were missed**: a zstd archive's first parse is 8% slower than the baseline's, level now with its
  plain twin's; and a gzip archive's repeat query is about 5% slower than its twin's.
- **Not sat, and P53's sitting takes them**: `backfill-reread`, `parallel-peak-rss`, `parallel-scan-throughput` and
  `long-line-resident`, past the arc's cut; `reserve`, `xzseek-checks` and `xzseek-decoder-reuse`, which no two-build
  sitting of the arc has read.
- **Three pairs do not settle a cell near 5%**, and a sitting's CPU over a query wider than the machine's cores is not
  its work: one of 32 entries runs the same instructions for up to twice the CPU on twenty-four CPUs that it does on four.

## Negative results

- **A tidier feed, every decode given windows read through the read contract, was probed and not landed**; its reading
  is P53's ([`../design/roadmap-P53-archive-reach-inbox.md`](../design/roadmap-P53-archive-reach-inbox.md), "A decode fed
  windows of bytes through the read contract is returned to here").
- **Callgrind counts a `rep stosb` once a byte**, so a change moving a zeroed buffer reads there with the wrong sign:
  account by caller, or by `instructions:u`.
- **A scan of 32 entries holds bytes unbilled whatever holds them**, a plain file's too: the first scans planned draw the
  allowance, each after runs at one reader's floor with its whole batch span (`KD38`, `KD220`; `M428`). Its readers past
  what their budgets retain decode some parcels again (`KD258`).
- **An oracle's rows are summed inside its container**: `nerdctl run` piping 13,710 fewer rows out said so on stderr
  alone.

## What is left as it stands

- **A pass's errors say "file"** of an entry's stream too: "the lz4 file ended before the length it was opened at".
- **zstd's parcels can be long**, a run of blocks sharing one entropy table being one, so a read of one reads as much of
  the archive whatever the spacing.
- **Over a file giving no synchronous read an uncompressed entry stays one partition**; none reaches it until P53.
