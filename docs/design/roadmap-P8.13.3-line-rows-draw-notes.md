# P8.13.3 — A line's rows drawn: notes

Slice 8.13.3 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), the draw
half `8.13.1` left (the 2026-11-26 history entry, "8.13.1 split: the carve,
then the draw"). The decision is `decisions.md`'s D191; `KD197` is struck.

## What the next slices inherit

- **The draw is the carry's**: `draw_absorbing` draws `line_rows(chunk)`,
  charged as a line, wherever `ChunkCarry::writes_rows` holds at the absorb
  — the scanner in a run, or a carried line opening `INSERT INTO` — so every
  loop that draws takes it unchanged, `interior.rs` included, whose carry
  never writes a run's rows. A held line's charge passes it (`max`, as
  `held_line` carves), an excess sits beside it. A `ChunkedScanner` resumed
  inside a run reads its carry as standing there (`ChunkCarry::standing`), so
  a replay entered at a checkpoint draws from its first chunk.
- **The stop is the scanner's** (`Scanner::rows_drawn`, set by `feed` off the
  same predicate): a scanner absorbed with no rows drawn stops at a run's
  opening line, after handing out its `RunStart`, so its reader declares the
  run in the chunk that stops and the next chunk reads the line inside the
  run. A statementless run (an entry the next one ends) writes no row and
  does not stop.
- **Keyed per chunk**: the term is keyed where what the reader holds begins,
  so each chunk re-keys it, releasing and drawing anew — it may wait behind
  an earlier line, holding nothing.
- **A replay holds it past its batches** (`hold_again`, pinned by
  `a_replay_draws_its_line_s_rows_again_past_each_batch_in_a_run`): each
  emit inside a run returns the draw and stands aside, as D159 and D163
  require of a yield, and draws what the absorb drew again on resuming. While a batch is
  yielded the scanner still holds the line's rows undrawn, as a `COPY` held
  line is.
- **A mapping pass draws the term uncarved**: no pass knows its dump holds
  runs before reading it (D190's `Rejected`: a term on every reader), so a
  pass's readers draw `2 × chunk` each on the room its lines share, parking
  or waiting where it is short, and a floor under it refuses a pass at the
  first run, naming the run's opening line. The forward pass, the back-fill
  and a run's re-read all draw it.

## Negative results

- **The rows of every line a chunk writes are not summed**: `Run::read`
  drops the last line's rows as it reads the next, so a chunk holds one
  line's rows at a time, and the larger of a held line's charge and the term
  bounds them.
