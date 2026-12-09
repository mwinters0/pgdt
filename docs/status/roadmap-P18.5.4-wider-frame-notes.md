# P18.5.4 — a first pass's later, wider frame: notes

What `18.6`, `18.7` and `18.8` inherit from refusing, where a zstd first pass
reaches it, a frame whose decode its run's floor cannot hold beside the one it
was charged (D289;
[`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md), "A window
wider than the spacing").

## What landed

- **`ByteRangeSource::hint_floor`**, taking a `RunFloor`
  (`Ledger::run_floor`: the floor and its `Refusing`, `None` without limit), a
  no-op but on `FirstPass`, which hands it to its codec's pass
  (`CodecPass::bound`; a no-op but zstd's: gzip's window is fixed and lz4's
  pass is charged the legacy bound, D285). It is called before a run's first
  read by `map_file`, a cold query's `Table::settle` and each replay stream
  (`stream/replay.rs`, beside `announce_read_loop`). The DataFusion provider
  reads complete caches only (D90) and calls none. The source hears a
  `RunFloor` rather than the `Ledger` because the ledger reads the source
  (`Holder::park`), so `Floor`, `Refusing` and `RunFloor` moved to
  `ledger/floor.rs`, which reads neither; and zstd's first-pass
  `decode_bytes` moved into `pass.rs`, which `first_pass.rs` reads, for the
  same reason (`module_graph.py`).
- **`pgdt_zstd_seek::Forward::limit_window`**: the engine refuses a frame read
  from its header whose window passes the ceiling, as
  `Error::WindowCeiling { offset, window, ceiling }`, after `Descriptor::read`
  and before `Decoder::whole` and the ring's reset.
- **zstd's `Pass`** keeps the window it was charged and the run's ledger and
  floor; the ceiling is the widest window whose first-pass `decode_bytes`
  adds no more than `floor.holds` to the charged one's. It limits the frontier
  and a forward decode behind it resumed in the open unit, which reads on
  past the frontier where a read asks it to: the first test version, reading
  from 0 after a first read, met the wide frame there and read it whole.
- **`RunFloor::wider_decode_refusal`** words it as `Arrangement::resolve`'s
  decode refusal: `needs` the frame's whole decode, `holds` the floor before
  the charged decode, `least` from the run's `Refusing` at the difference
  (the 18.5.3 notes' "What `18.5.4` inherits"). `offset` is the frame's, which
  the sentence does not print.
- **Tests**: `pgdt-zstd-seek`'s
  `a_frame_wider_than_the_passs_ceiling_is_refused_at_its_header`; `pgdt-io`'s
  `a_later_wider_frame_past_the_runs_floor_is_refused_at_its_header`, on both
  feeds, at the frontier and behind it; `pgdt`'s
  `a_later_long_frame_past_the_runs_floor_is_refused_where_the_pass_reaches_it`,
  which walks the two least allowances `pgdt` names — planning's, then the
  long frame's — to one that reads. `least_allowance` moved to
  `tests/common` for it.

## Negative results

- **The refusal checks one decode's growth**, as settled
  ([2026-12-09](history/2026-12-09.md), "Decisions reviewed: 18.5.3, a
  decoder's charge below the floor"), so the band a lone wide frame is refused
  in at open is wider than the band it is refused in after a narrower frame:
  at open the pass's second decode, which the floors count as shrinkable, is
  charged at the wide window too. That second decode then runs past its
  charge inside the wide frame (`KD233`).
- **A ledger hinted to a source that was carved without that source's
  `WorkerMemory`** — an embedder's own request — has a floor not net of the
  charged decode, so the ceiling it gives is looser by that decode. Every
  front end here carves from the source's recommendation.
