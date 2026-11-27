# P8.14 — A `COPY` block's piece read beside a run's: notes

Slice 8.14 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md): a `COPY`
block's piece read and folded in `pgdt-dump`'s `scan/piece.rs`, beside a
run's, where "Where it lives" places both. No behaviour changed, so no count
pair: the code moved as it was, its tests unedited but for their imports.

## What `8.7.2` inherits

- **`interior.rs` reaches a `COPY` piece through `pgdt_dump::internal`**:
  `PieceEntry`, `PieceScan`, `ReadScan`, `BlockEndings`, `scan_read`,
  `folding` and `merge`, beside the run's `RunPiece`, `RunFold` and their
  types. `scan_piece` is exported only under `test-support`: nothing but
  `scan_read` calls it outside the tests.
- **A `COPY` piece's recorder is still handed in**, a
  `Recorder<dyn RowObserver>` from `pgdt_model::internal`, as `scan_read`
  took it in `pgdt-mapping`. Whether a run's piece is handed one stays
  `8.7.2`'s.
- **`PieceEndings`, `RowEnding`, `ChunkPass` and `StreamedLine` are out of
  `internal`** and still declared `pub`: a public field or method of an item
  `internal` exports names each (`PieceScan::endings`, `Passes::span`), so
  lowering them would trip `private_interfaces`. **`ScannerExt`
  is gone**: `recording_endings` and `piece_endings` are inherent and private
  to `scan`, which `scan/piece.rs` sits under, and `longest_line` is
  `Scanner::longest`, which it calls directly.
- **The split's tests stay in `pgdt-mapping`'s `interior/tests.rs`**, those
  calling `scan_piece`, `scan_read` and `merge` directly among them: they
  share the serial reference (`reference`, `recorder`, `census_of`) with the
  region tests, which are the split's. Moving them would copy that reference
  into `pgdt-dump`.
- **`pgdt-mapping` no longer depends on `memchr`**: the resync was its one
  use.
- **`measure.py`'s `INTERIOR` declaration names `scan/piece.rs`**
  (`scripts/measurement/figures/declaration.py`), so an edit to a run's piece
  now stales the figures a `COPY` piece's edit does.

## Negative results

- **`internal` still carries items nothing outside `pgdt-dump` names**:
  `Passes`, `LineMapping` and `GivenUp`, which no crate above named before
  this slice either. Left for a repoint; this slice
  removed only what the move left unnamed.
