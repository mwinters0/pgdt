# P54 — A cache written once: notes

What P50 and the phases after it inherit, and what the spec does not say. The decisions are
[`../design/decisions.md`](../design/decisions.md), D62, D114, D115, D314 and D317 to D319; the
lock's guarantee is [`../design/runtime-invariants.md`](../design/runtime-invariants.md), "RT37";
the files' bytes are `crates/pgdt-dump/src/cache/file/layout.rs` and the journal's frames
`cache/file/journal.rs`.

## What is unread

- **Three figures stand as 54.4 took them and are not taken again for this phase**, by the maintainer's
  word: `gzip-first-pass`, `frame-first-pass` and `gzip-resident`, each from before
  the lock, the store, the journal and the budget. So two of the spec's timed lines are unread for
  the tree as it wrapped: a first pass no slower past small, a plain dump's parse with it
  (`gzip-first-pass`'s plain legs), and gzip's residents inside their bounds, zstd's and lz4's read by
  55.6. A later phase's reading that concerns is read against a build of an earlier commit.
- **What would read the phase's whole price** is a sitting of two builds, unpublishable:
  `measure.py --alone --baseline 9c1f0a97 --figure frame-first-pass,gzip-first-pass`, that commit
  being 54.1's parent, then `--separation` over it. Dry-run, not taken.
- **The price that is read is 54.4's alone**: a zstd first pass slower past small for its windows'
  compression, accepted (D114).

## What P50 and P52 build on

- **The table of indexes is `CacheFile::streams`**, a stream keyed by its entry's name, the file's
  own by none. A load and a save take every stream in it; what hands a save an entry's index, and a
  source its own back, is P50's, and moves no format.
- **`CacheStore` (`cache/file/write.rs`) is the one owner of both files**, each call having it alone
  under the writer's lock in memory: P52's readers reach it through the same lock (`Shared`), as a
  first pass's windows do (`WindowKeeper`).
- **A save's frames may come from several readers in any order**
  (`the_frames_of_a_save_may_come_in_any_order`), so P52's readers may each add an entry's as it
  closes; the save frame ending them is what makes them the map's, so one owner writes it once
  theirs are in.
- **A span's key is its place in the map**, not its offset, an archive's blocks not yet found all
  lying at one. A place is fixed from an archive's open, but for the large objects' spans a walk
  inserts, past every block.
- **What a save writes is told from the map** (`Mark`), so a pass that changes a span in a way none
  does today changes `Mark` too. `a_parse_stopped_over_and_over_saves_the_map_it_holds` reads each
  save back (`check_saves`).
- **An archive's entries are one frame**, written whole at each save that placed one: small beside
  koji's blocks, and where P52, saving an entry as it closes, could show it.
- **The budget rides on the window store** (`WindowStore::budgeted`), so whoever opens a pass states
  it once; P50's entries, each a stream of its own, want one `PassWindows` each, its `passed`
  counted from the entry's start.
- **`Forward::withdraw` takes a placed checkpoint back** in each codec's pass, which hears after
  placing one whether it was kept. A pass withdrawing one whose window its store refused would close
  `KD156`, a line a codec.
- **`Partitioning::counted_from` moves a file's advice to a stretch of it**, the one place an arm
  over part of a file takes its file's cuts. P50's entries answer their own pallets and need none.
- **A provider answers a window's stored form, and one place decompresses it**
  (`WindowProvider::stored_window`), so a window put in a cache's file from elsewhere is bytes never
  decoded. A seekable zstd file's are the one kind no pass places.

## What guards it

- **`a_kill_at_any_step_leaves_a_cache_that_loads` reads the files at every `step`** between two
  writes and halfway through each write to either: a new write owes a `step`.
- **`a_compressed_tar_s_tables_are_cut_at_its_pallets`** (`crates/pgdt-query/tests/wrapped.rs`) is the
  one test holding a member of several pallets.
- **`cache-written` reads the bytes off a trace**, one parse under `strace`, and refuses what it
  cannot account for (`parse_trace`). Its inputs are `split`, `control`'s rows in 32 tables: over
  one `COPY` block no save falls partway.
- **Two caches of one dump do not compare byte for byte**, each opening with an id of its own, so
  the koji wrap recipe compares what `info --json --detail` says of each.

## What koji's tar read

`pg_dump -Ft | zstd` of koji, parsed by hand under `strace`
(`runs/p54.9-koji-tar-20261217-1555/`, `HANDOFF.md` saying what each output is); no figure.

- **The cache is 9.4% of the dump**, where it was nearly the dump's own size, every byte written once
  but the header's mark; one file at its end, and no save a person waits on: the last, synced, under
  half a second, where it ran over nine minutes.
- **At 15%, the default then, the budget left out no place of it; 10%, the default now, leaves out
  17** ([`roadmap-P55-blocks-in-units-notes.md`](roadmap-P55-blocks-in-units-notes.md)), 12% being the least
  whole share that leaves this dump alone, by arithmetic over its windows
  (`runs/p55.7-share-20261220/out.txt`).
- **The last sync had little left to write**, the kernel writing back as the pass goes. A disk other
  work keeps busy would be waited on longer, which is what reopens D114.

## Attributed to nothing

- **`preamble-prepass` reads past the warm floor slower than October's sweep did**, and P54 is a
  small part of it: beside 54.3's binary, by hand, its save costs 2 to 4 ms
  (`runs/p54.7-probe/`). The same probe over a build of the sweep's commit would say what the rest
  is.
- **The `long` frame's parcel path holds about a window less at one reader, and gzip's one-job cells 3
  to 6 MiB more**, between 54.4's sittings and those before, other commits lying between.

## Negative results

- **The frame a window is stored in must be written as a stream.** Compressed whole into a buffer, a
  `long` frame's 128 MiB window wants up to as much again while the pass's decodes are live; streamed,
  libzstd's own window stops at 512 KiB (`a_stored_window_s_frame_declares_a_bounded_one`). One past
  1 MiB stored is compressed twice wherever the budget's room is under its whole length.
- **A frame whose payload is held whole to state its length** costs a block's statistics encoded,
  unbilled; the length is written once the payload has passed.
- **An error is no reason to refuse at the open**: a cache that cannot be opened or made is asked for
  again before the pass reads, so a mistyped dump is named by its own failure and not its cache's.
- **A long trace on a container's stdout is cut short**, the run exiting 0, so a trace is left in
  files on a mount.
- **An open reads a small file whole**, its check for an archive asking for more than the file holds,
  so a test whose source waits for a read of the file's end puts that source in place past the open.
- **A second `parse` with nothing to scan writes a finished cache's map again**, through the journal
  and back inside (`CacheStore::finish` asks only whether the map is finished): half a second over
  koji's, and the cache reads the same after.
