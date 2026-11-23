# P8.3.3 — A run's unread statements recorded, a tuple's shortfall lent: notes

Slice 8.3.3 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "Which
statements are read". A cache-format bump (`CACHE_FORMAT_VERSION` 96): a
block's record gains `unread_statement` and `vertical_tab_statement` (D177).

## What the next slices inherit

- **`run_row()` is `Option<Result<RunRow, Unwritten>>`**: `None` outside a
  run's tuple, `Err` naming the construct and its token's file offset where
  the tuple is our shortfall (D175). A reader refusing a run's tuple names
  them from there.
- **`RunEnd::unread` and `RunEnd::vertical_tab`** are absolute offsets of the
  line each first statement begins on — a statement after a `;` on its
  line, that line — and `Builder::on_run_end` rebases them onto the record.
  A statement the run's end closes with no `;` is folded with whatever the
  reader refused it for. `8.4`'s pass building a run's record through the
  `Recorder` must carry them, `Recorder::finish` defaulting both; the
  back-fill's merge leaves them as they are.
- **`Construct` lives in `pgdt-model`** (`persisted/insert.rs`), persisted,
  with `VerticalTab` beside the reader's and the columns' constructs; a run's
  `unread_statement` never holds it.
- **The transcoder reads `\v` as v17 does and refuses the row as
  `VerticalTab` only after the rest of the tuple**, any other construct
  winning, so the record is the same whatever floor `8.8` reads under. `8.8`
  keeps the row where its floor reads `\v`: the bytes written are already
  v17's, `Written::write` truncating them only on the refusal.
- **What a read does with the record is `8.5`'s**: a read under no floor
  refuses at the earlier of the two lines, under a floor of 17 at the unread
  one, each naming the line by its offset; until then every run's table
  refuses by name (`8.3.12`).

## Negative results

- **A `WITH … INSERT` opens no run** (`KD188`): `refused.sql`'s `with_query`
  has its run start at the statement after it, which reads, so its record
  says nothing. The fixture differential's reference reader passes over such
  a statement.
