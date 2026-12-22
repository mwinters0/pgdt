# P56.2 — lz4's and zstd's first passes one: notes

What the next slices inherit. No decision in the spec moved; the one the code cannot explain is "D326"
([`../design/decisions.md`](../design/decisions.md)), and the spec is
[`../design/roadmap-P56-one-owner.md`](../design/roadmap-P56-one-owner.md).

## What is there to build on

- **The serial pass is `pgdt-io`'s `source/compressed/first_pass/serial/`**: `Pass<C: SerialCodec>`, the shell's
  `CodecPass` for both codecs, and the feed each decode steps over. `SerialCodec` is a value the pass holds, so a hook
  keeps its state there: zstd's `Zstd` holds the charged window, the floor and the warning's latch; lz4's `Lz4` holds
  nothing and answers every hook with nothing.
- **Each adapter's part is `<codec>/first_pass/serial.rs`**: the trait impls over its leaf crate's `Index`, `Forward`
  and `PalletRead`, each mapping the crate's errors; zstd's hooks, `decode_bytes` and `KD233`'s marker are in
  zstd's. The constructors stay in `<codec>/first_pass.rs`, as `impl FirstPass<Pass<Lz4>>` and
  `impl FirstPass<Pass<Zstd>>`, with each codec's `Sizing`, so `Lz4FirstPass` and `ZstdFirstPass` are the same names
  to every caller.
- **56.3 and 56.4 meet two first passes, not three**: gzip's (`deflate/first_pass/`) and the serial one. What 56.4
  moves under the owner — the pass's pool, the hand-over — is the shell's (`first_pass.rs`), over either.
- **Nothing a run is billed moved**: no pool, `Sizing` or charge changed, and 56.1's pins pass as they stand. An error
  still names its codec, the text formatted from `SerialCodec::CODEC` and `A_CODEC`.

## What is still written twice

- **The two `resumed` constructors** keep like bodies: the last checkpoint checked against the file's end, its window
  read through the provider, the resume and the pass windows after it. They refuse in their leaf crate's own error
  (`InvalidIndex`) and zstd's reads its frame head and table besides, so they stay with the adapters; a hook for the
  refusal would make them one, and nothing in P56 asks for it.
