# P54 — A cache written once

Settled with the maintainer at its grilling. Its second slice is evidence, taken before anything it reads is changed.

## What it does, and why first

A parse of a large compressed dump spends its saves copying. A checkpoint's window is written to a spill file as it is
placed and into a new cache file at every save after, with the whole head, so koji's tar through zstd leaves a cache
nearly its own size, almost all windows, whose last save runs for minutes with nothing said
(`runs/koji-tar-20261215-1636/full/progress`, `koji-tar-parse.log`), and saves grow rarer as the copy grows ("D62").
P54 redraws the cache so each byte of it is written once. It was split from P50 at that phase's grilling and comes
ahead of it: an index for each of an archive's entries multiplies what a cache holds, P52 saves an entry as it closes,
and both land on this format, while every compressed dump's parse gains by it alone.

## Settled

- **No earlier decision binds this phase's design**, by the maintainer's word, least of all one that rejected what now
  fits: every codec and every dump format being read, this is where they are brought together, and the mechanisms and
  limits decided on the way are how we got here, not what the design is held to. What stands is what they served: a
  cache of reasonable size, and a parse that does not thrash.
- **`KD244` is the first slice**: a compressed tar's member cut at its own offsets, the file's boundaries moved back by
  where the member lies, held by a tar of several units. It reads the koji tar's cache, which the format's move makes
  unreadable ([`roadmap-P50-archive-speed-inbox.md`](roadmap-P50-archive-speed-inbox.md), "Both koji archives are
  kept"), so it lands before that move.
- **A checkpoint's window is compressed once, as it is first written**, each alone at zstd's level 1, whatever codec it
  is a window of, and stored with its own length. Why: over a large zstd file the windows are nearly all of the cache,
  and a window is rows' text, a tenth its size so compressed by a probe by hand (`runs/p50-grill-probe/windows.txt`).
  What it costs a first pass and a resumed read is owed a reading. Windows holding only what the next unit refers to
  would shrink them further and need no change of format, a window stating its stored length; not this phase's.
- **A window is written once and no save copies it.** The cache's own file is the store: it begins with an id and
  holds the windows, each appended, compressed, as it is placed, and none rewritten. With no cache the store is the
  file with no name a first pass spills to today ("D115"). Why: a window had two homes, the spill and the cache, and
  every save copied every one so far. It redraws "D114" and "D115": appending was rejected as leaving a killed save
  no whole previous cache, which held of a head and windows that were one file's, rewritten together.
- **What a pass learns is appended beside the cache, in frames**, at the maintainer's suggestion: while a parse is
  unfinished the head is a journal beside the cache's file, naming its id. A frame states its length, its kind, what it
  is of and a CRC-32, and is a closed span keyed by its address, a stream's index or its next checkpoints, each naming
  its window's place, stored length and CRC-32, or the map's small state. One is written as a span closes or an index
  grows, flushed at the save's cadence, and nothing is renamed. Frames are keyed, so they may come in any order, as
  P52's readers will write them, a later one of a key superseding the earlier. A kill leaves every earlier frame whole,
  a torn last one failing its own check and dropped, and what the store holds past the last frame is named by nothing,
  the next run writing over it. A load of an unfinished cache replays them. Why: the head is the map, a list of spans
  each closed once, and a save encoded all of it. Every dump's parse is kept so, a plain one's too, its file holding
  no window. *Rejected*: the head rewritten whole beside the cache and renamed at each save.
- **A finished `parse` leaves one file**, by the maintainer's word, a cache being several only while its parse is
  unfinished: a run's last save, the map complete, writes the head once, whole, in file order and unframed, into the
  cache's file behind a trailer, and removes the journal. Of a head inside and a journal beside, the newer is the
  authority, so a kill at any step leaves a whole cache. A later run changing a finished cache appends frames over the
  head inside it and ends the same way, the file holding one head after. A cache never finished stays its file and its
  journal, an archive only ever queried among them, nothing compacting a journal short of that. *Rejected*: the windows
  copied into one file at the end, the one long save left, and again by each save of a later run.
- **One process writes a cache at a time**, by the kernel's lock on its file, which a killed process leaves none of:
  where today each writes its own file and the last renamed wins, a `parse` that cannot take it is refused at its start,
  naming the cache, a `query` or `sql` goes on, saves nothing and warns once, and a read that would write nothing
  never asks. The lock is for a second `pgdt` alone, a `query` run during a `parse`: no thread of ours is coordinated
  by it, and, being advisory, it stops no other program. It belongs to the open file (`flock`'s kind), so a second open
  of one cache in one process is met as another process's is. *Rejected*: a lock the process owns (`fcntl`'s POSIX
  kind), which that second open passes and the closing of either drops; a lock in memory alone, which another process
  never sees.
- **Nothing is right only because the lock held.** A network filesystem may grant one that another host does not see,
  so two processes writing one cache past it may cost frames dropped or a cache refused, by the CRC-32 of each window,
  frame and head, and never a wrong row.
- **Our own threads are coordinated in memory.** An open cache has one owner of its store's end and one of its
  journal's, each moved under a lock in memory or by one thread the others hand to, whichever its slice finds simpler;
  P52's readers append through them and never to a file of their own accord. A window is whole in the store before the
  frame naming it is appended.
- **A pair that does not match is refused, never replaced** ("D20"): a cache's file with no head inside and no journal
  beside it, a journal with no cache's file, or a journal naming another id, is an unusable cache, which
  `--overwrite-unusable-cache` starts cold over. The refusal names the file to remove, and a file beside a cache that
  pgdt did not write is never replaced, whatever the flag.
- **The cache holds an index for each stream, in one table** in `pgdt-dump`'s `CacheFile`, where it held one: the
  file's own where it is compressed whole, and room for each indexed entry's, which P50 fills
  ([`roadmap-P50-indexed-entries.md`](roadmap-P50-indexed-entries.md), "Settled"), so P50 moves no format. A window
  is addressed by its stream and checkpoint, each stream's windows found through the table and none held by a load;
  every index is loaded with the cache.

- **The map's frontier is appended to, and `KD5` closes here.** A closed span is appended to the map and is what the
  journal writes. Why: the save throttle's gate also decides when the map is rebuilt, a clone of the whole list
  (`splice`), which a cheap save leaves open at nearly every block, so every parse would pay what a `--cache none`
  scan pays today. *Rejected*: rebuilds on a throttle of their own, the quadratic kept and a second gate beside it.
- **A stream's windows are budgeted as a share of its stored bytes**, one rule for every codec, the maintainer's for an
  `.xz` block's checkpoints (`KD242`) made the shared one: what a person sees beside the cache is a share of the dump's
  own size, never of its plaintext's. A checkpoint is placed at the shipped spacing where the budget affords its
  window and at the first place after where it does not, judged as the pass goes, the windows stored with the new one
  against the share of the compressed bytes passed, a first pass not knowing its plaintext's length; so a cache
  stopped short is inside it too, and an archive's entries, each budgeted by its own bytes, are inside it together.
  Where it binds units are fewer and wider: fewer pieces to split, more decoded before a selective query's rows, and
  one too wide for its budget read piecewise by one reader (`KD35`). gzip's and lz4's windows never near it; zstd's, up to
  a twelfth of the plaintext ("D286"), do. `KD242` stays unowned and adds a codec to this rule, no policy.
- **The share is a setting**, a flag naming it: raising it places checkpoints closer up to the shipped spacing and no
  closer ("D113"), and none keeps only the checkpoints needing no window. An index is used at the share it was built
  at, which it records: a first pass resumed goes on at that share and says so where the flag differs, another
  density being another cache.
- **The flag is `--checkpoint-budget`, and its default is set from this phase's figure**: the least round share that
  leaves a default-level zstd dump at its shipped spacing with room, 10% where the figure reads such a dump's windows
  at or under about 8% of it, and otherwise the next round share above, the maintainer confirming the number before it
  ships. Why: at 5%, the `.xz` rule's, a default zstd dump's units are twice as wide, and a reader holds a unit
  decoded; koji's tar sits near a tenth by the probe, and a budget binding now and then is the worst of both, one
  checkpoint passed over making a unit twice as wide and the block budget sized by a file's widest
  (`CompressedFileSource::over`). *Rejected*: 5% for every codec; a default for zstd apart, gzip and lz4 reaching
  neither. Windows holding only what is referred to would likely put zstd under 5% as it is spaced, which nothing
  has read; the default is this phase's meanwhile.
- **Syncing.** Nothing syncs a cache today and no frame is synced; the last save syncs the cache's file once before it
  removes the journal, so a loss of power may cost the latest frames and never a finished cache. Nothing orders a
  window's reaching the disk before its frame's, so **a replay stops at the first frame naming a window the cache's
  file does not hold**, what came before it being the cache; and the cache's file has its header on the disk before
  the first frame is written, so the journal is never left without its pair. *Rejected*: the windows synced before
  every save, each then waiting on the disk; the whole unfinished cache refused, hours of a parse lost.
- **A filesystem that refuses every lock is written without one**, the run warning once, where refusing would end
  every `parse` there.

## Where the new parts live

- **The window store**, a window appended compressed and read back: `pgdt-io`, beside the window provider under
  `source/compressed/`, in place of the spill. A first pass places windows and every codec's arms read them; `open`'s
  caller hands it the file, as it names the spill's directory today, so `pgdt-io` names no cache. It is a second module
  there naming the zstd crate, beside zstd's adapter, which the concept map says.
- **The cache's file, its id, trailer and head; the journal, its frames and their replay; the last save; the lock;
  the pair's check**: `pgdt-dump`'s `cache/`, a frame holding the model's spans and `pgdt-io`'s index pieces both, and
  `pgdt-dump` the lowest crate above the two ("D68").
- **The table of indexes by stream**: `pgdt-dump`'s `CacheFile`, a stream keyed as `pgdt-core`'s position names the
  file or an entry.
- **A span's and the small state's persisted shapes** stay `pgdt-model`'s, `persisted/`, the format's version at that
  crate's root moving as the slices say.
- **The map's frontier**: `pgdt-mapping`'s forward pass and `pgdt-dump`'s map builder, where the rebuild is.
- **A locked cache's refusal** is `pgdt-core`'s, its wording `pgdt`'s, and what the lock is relied on for an entry of
  [`runtime-invariants.md`](runtime-invariants.md).

## What must pass

Held by tests:

- A kill at any step leaves a cache that loads: inside a frame, between a window and the frame naming it, and at each
  step of the last save.
- Frames in any order, and a parse stopped and resumed any number of times, come to the head one parse straight
  through writes.
- A second `parse` is refused and a second `query` saves nothing, the first writer another process or another open in
  this one; a killed writer leaves no lock.
- A pair that does not match, and a damaged window, are each refused.
- A journal whose latest frames name windows the cache's file was cut short of loads as the frames before them.
- A later run changing a finished cache leaves one file holding one head.
- `KD244`: a compressed tar of several units is cut at its member's offsets.

Timed, small being the standing rule's ([`roadmap.md`](roadmap.md), "Standing rules"):

- A first pass is no slower past small, `gzip-first-pass` and `frame-first-pass` taken again, nor a plain dump's
  parse, which journals now. A zstd first pass slower by more than that for its windows' compression is the
  maintainer's to weigh, not decided here.
- `per-block-quadratic` taken again: mapping and saving go as the block count, with a cache and with none.
- One new figure: a finished cache's size over a `.gz`, a `.zst` and an `.lz4` dump, and the bytes a parse writes to
  make it, its size and its journal's; over the `.zst` one at more than one share, with a repeat query over each, none
  being timed over zstd today. It is the budget's reading and is taken before the budget's slice.
- `gzip-resident` and `zstd-resident` stay inside their bounds, the journal's buffer and the compression in them.
- No default-level zstd input of the new figure passes over a checkpoint at the default share.
- By hand, no figure: koji's tar parsed again, for its cache's size, no save a person waits on, and one file at its
  end.

## Slices

| Slice | What it delivers |
|---|---|
| 54.1 | `KD244`: a compressed tar's member cut at its own offsets, held by a tar of several units and read over koji's tar through its cache, before the format moves |
| 54.2 | The cache's figure, no reader changed: a finished cache's size over a `.gz`, a `.zst` and an `.lz4` dump, the bytes a parse writes to make it, and a repeat query over the `.zst` one, taken as the tree stands |
| 54.3 | `KD5`: the map's frontier appended to, a closed span joining it with no rebuild; `per-block-quadratic` taken again with no cache |
| 54.4 | A window stored compressed, with its own length: the window store in place of the spill, a cache's windows found through a table, the cache still written whole; what it costs a first pass and a resumed read, read |
| 54.5 | One process writes a cache at a time: the file's lock, a second `parse` refused, a second query saving nothing, a filesystem refusing locks, and its invariant |
| 54.6 | The cache's file is the store: a window written once, the head beside it while a parse is unfinished and inside it once finished, one file; the table of indexes by stream; a pair that does not match refused; the last save's sync |
| 54.7 | The journal: the head beside a cache appended in frames as spans close, in any order; its replay, and what a power cut leaves; a kill at any step; a later run over a finished cache; `per-block-quadratic` taken again with a cache |
| 54.8 | The budget: a stream's windows a share of its stored bytes, `--checkpoint-budget`, the share an index records; its default set from 54.2's figure taken again at more than one share |
| 54.9 | koji's tar parsed again by hand: its cache's size, no save a person waits on, one file at its end |

Each makes the next one's mistakes visible. 54.1 needs the cache a later slice makes unreadable. 54.2 is read before
anything it reads moves, so every later slice has its before. 54.3 reworks a tested path and reads nothing new, and
gives 54.7 the closed span it writes. 54.4 is a new module and the windows' stored form, shipping a smaller cache
alone; 54.5 lands the lock before 54.6 makes two processes writing one store a hazard. 54.6 leaves the head written
whole beside the cache and renamed, as a save writes it today, which 54.7 replaces with frames: the file's layout and
the frames are two reviews. The format's version moves at 54.4, 54.6, 54.7 and 54.8, and not again for P50's rows. A
slice changing what a person meets, a second file, a refusal, a flag, corrects the manual in the same change.
