# P55.4.2 — Planning changes nothing in a source: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md), "D7"; no cache
format moved and no charge did.

## What is there to build on

- **`ByteRangeSource::partitions` takes a chunk and a budget beside its range**, and answers for a run reading by them,
  whatever the source was last announced. A compressed source decides its arm by the two
  (`DecodeBudget::parcel_path_under`), which the arm a read takes asks with what is announced; a plain file and an
  entry price a reader at the chunk and read no budget.
- **The chunk is an argument too, on `default_worker_memory` and `parcel_decode_bytes` with it**, and so of
  `ArrangementRequest::of` and `planned`: the row names the budget alone, but planning announced the read chunk with it,
  which resizes the same pools and moves the same arm, and the charge a replay is carved by was read off that
  announcement. What prices a reader reads nothing a source was told, but the decode of an archive's entries, told
  once as the archive opens (`hint_entry_decode`).
- **What a source is told, only a read loop tells it** (`announce_read_loop`, and the replay's floor beside it):
  `BlockSources::announce` is gone, and `pgdt`'s announcement of the chunk ahead of each carve with it. A sub-stream
  announces to the file and to each block's own source as it starts on it, so 55.4.3 registers a run there and in the
  mapping passes' loops, and has no plan to exempt.
- **A mapping pass asks under its own `ScanOptions`** (`interior.rs`, `arranged` and `shortfall`), the terms it
  announced.

## What holds it

- `a_plans_question_is_answered_under_its_own_terms_and_moves_no_pool`: a local compressed source announced one set of
  terms, on either arm, asked under others; its answer is theirs and its two pools and its arm stand.
- `a_replay_reads_each_block_through_its_own_source`: neither `span_term` nor `plan_partitions` announces a chunk, a
  budget or a floor to the file's source or a block's, and the replay announces each once.

## The count that remains

55.4.3's first gate reads this slice against its own parent too, some 40 minutes and so handed off: `cd scripts && uv
run measure.py --count-pair 61fe8c0e..<this slice's commit>`, beside 55.4.3's own. Nothing here runs a row or a chunk,
a plan's questions being a few calls a block, so a resolved rise would be codegen's.
