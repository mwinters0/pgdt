# P18.5.2 — a zstd window's refusals: notes

What `18.5.3`, `18.6` and `18.7` inherit from proving D288
([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md), "A window
wider than the spacing").

## What landed

- **The ceiling, held**: `pgdt-zstd-seek`'s
  `a_window_past_the_largest_libzstd_decodes_is_refused_from_its_header` refuses
  a window one past `WINDOW_MAX`, stated by a window descriptor or by a single
  segment's content size, at the header and where a pass reaches it after
  another frame, and reads a descriptor stating `WINDOW_MAX` itself; `pgdt-io`'s
  `a_first_frame_declaring_a_window_past_the_largest_is_refused_at_open` holds
  `open` to the same refusal at the first frame's offset, behind skippable
  frames too. D288 cites the first as its Evidence.
- **D288's `zstd --long=31` clause, settled from source**: the CLI pledges a
  regular file's size (`programs/fileio.c`, `FIO_compressZstdFrame`, at
  `v1.5.7`); libzstd shrinks a pledged size's window only up to 1 GiB
  (`ZSTD_adjustCParams_internal`, `maxWindowResize`) and writes a single
  segment wherever the window holds the size (`ZSTD_writeFrameHeader`). So
  `--long=31` declares `WINDOW_MAX` over a stream or a file past it, a file
  between 1 GiB and `WINDOW_MAX` its own size as a single segment, and nothing
  it writes is refused.

## What `18.5.3` inherits

- **The floor refuses no charge**, run rather than read:
  `runs/p18.5.2-floor-probe/probe.log` parses and queries the `long` fixture
  cold under `--memory` 64 MiB, 600 MiB and 2 GiB, every run exit 0, the first
  two at `memory_bytes=0`. `Ledger::floor` refuses a line drawn past it
  (`LineOutgrowsMemory`); a source's charge past the cap only carves the
  budget down, to zero under `MEMORY_RESERVE`, and the reader holds its
  decoder regardless.
- **A query's below-floor warning names the chunk, not the decoder**: under
  both small allowances it says one reader of the source holds the 1 MiB read
  chunk, the decoder's charge appearing nowhere in what a user reads.
- **A test for 18.5.3 needs no large file**: the fixture's few KiB carry the
  128 MiB window's whole charge, since a charge is read off the header.

## Negative results

- **No test pins the non-refusal**: a test holding today's behaviour would
  have to be reversed by whichever answer 18.5.3 takes but one, so the
  probe's log is the record instead.
- **libzstd itself also refuses a single segment past `WINDOW_MAX`**: a
  single-segment frame's window is its content size
  (`ZSTD_getFrameHeader_advanced`), held to `windowLogMax` like any other, so
  our header refusal and libzstd's agree on both forms.
