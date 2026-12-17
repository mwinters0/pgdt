# P54.7 — The journal: notes

What the next slices inherit. The decisions are [`../design/decisions.md`](../design/decisions.md), "D318" and
"D114"; the frames are `crates/pgdt-dump/src/cache/file/journal.rs`.

## What it read

- **With a cache, mapping and saving go as the block count**: `per-block-quadratic`
  ([`../design/measurements.md`](../design/measurements.md), "Per-block cache saving goes as the block count"),
  taken with `preamble-prepass` (`runs/measure-20261217T060750/`).
- **`preamble-prepass` reads past the warm floor slower than October's sweep did, and P54 is a small part of it**:
  beside 54.3's binary, the two interleaved by hand, no figure, the tree's prepass takes 2% more instructions and
  2 to 4 ms, its save a journal and a sync, and its whole `parse` of the same file 9% fewer instructions, mapping
  alone the same (`runs/p54.7-probe/`). The rest has no name: two sittings two months apart, or a commit between
  them; the same probe over a build of the sweep's commit would say which.

## What later slices owe

- **54.8 takes `cache-written` again**, whose trace counts the journal's bytes and its saves. Read by hand over the
  shipped build, no figure (`runs/p54.7-trial/out.txt`): over `split_zst` and `split_gz` every block's close is now a
  save, and all of them together write one map beside the cache, where 54.6's fewer each wrote it whole. A plain
  dump's parse, which journals now, has no reading of its own: the plain legs of `gzip-first-pass` are the spec's "nor
  a plain dump's", and P54's wrap owes it and `frame-first-pass`, `gzip-resident` and `zstd-resident` a re-take ("What
  must pass").

## What is there to build on

- **A save's frames may come from several readers in any order** (`the_frames_of_a_save_may_come_in_any_order`), so
  P52's readers may each add an entry's as it closes, through `CacheStore`; the save frame ending them is what makes
  them the map's, so one owner must write it once theirs are in.
- **A span's key is its place in the map**, not its offset: an archive's blocks not yet found all lie at one offset.
  A place is fixed from an archive's open, but for the large objects' spans a walk inserts, past every block.
- **What a save writes is told from the map** (`Mark`), so a pass that changes a span in a way none does today,
  anything but its place, its text, its block's record or what its body is, changes `Mark` too.
  `a_parse_stopped_over_and_over_saves_the_map_it_holds` reads each save back (`check_saves`), and with
  `a_cut_archive_is_parsed_as_far_as_it_is_whole` fails where one part of `Mark` is not compared.
- **An archive's entries are one frame**, written whole at each save that placed one: a tar's, and a custom archive's
  that states no places. Small beside its blocks in koji's; P52, saving an entry as it closes, is where it could show.
- **54.8's share is the stream's**, so it belongs in the index a `Stream` frame carries, or the frame itself.
- **A begun cache syncs its file once**, before its first save, which no figure prices. A power cut in a scan's first
  moments can so leave a cache's file without its journal, refused as a pair that does not match; syncing the journal
  and the directory too closes that, and slowed the suite's tests where its temp directory is on a disk.

## Negative results

- **A mark of what a pass changed, set by the pass, was not taken**: the sites changing a map are in three
  crates, and one forgetting costs a block on a resume and nothing sooner.
- **A frame whose payload is held whole to state its length** costs a block's statistics encoded, unbilled; the length
  is written once the payload has passed.
