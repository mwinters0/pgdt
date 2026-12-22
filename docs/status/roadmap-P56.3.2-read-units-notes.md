# P56.3.2 — A pool per read unit: notes

What the next slices inherit. The spec is [`../design/roadmap-P56-one-owner.md`](../design/roadmap-P56-one-owner.md),
"Settled"; "D327" ([`../design/decisions.md`](../design/decisions.md)) is rewritten to it.

## What is there to build on

- **`Holdings` holds two pools, each made lazily**: `Holdings::stored`, which every `LocalFileSource` built over the
  owner reads into (the plain file, `toc.dat`, a directory's entry files, a custom archive's framed reads), and
  `Holdings::plaintext`, which an `EntrySource` takes at its first synchronous read. One `Seats`, one read size and one
  wait policy, each stated to both pools: 56.3.1's callers state them to the owner, which cannot say which unit a
  caller means, and a grant reaching both is safe, since a decoding reader holds the plaintext pool's buffer while
  asking the stored pool and a cut file's reader holds the stored pool's alone.
- **An entry takes its pool at its first read, not when it is built**: `announce_entry_decode` builds a custom
  archive's first entry at the open to size its decode, and made the plaintext pool there otherwise.

## What the pins show

- **A custom and a directory archive's query hold two pools from the parse on**, both at the run's bound; one at the
  open (`crates/pgdt-query/tests/bills.rs`). Every bill is as pinned; the plain file, the tar, the first passes and
  `.xz` are unchanged.
- **`a_decode_reads_on_while_another_s_file_is_cut_under_a_granted_wait`** (`pgdt-io`'s `entry/tests/compressed.rs`)
  times out with the plaintext pool pointed at the stored one: one slot a pool, the decode holding its slot and waiting
  for its input.

## What is still shared

- **The stored bytes' pool serves a custom archive's framed reads beside the archive's own chunk-sized reads**, so a
  framed read still takes a free chunk where no framed buffer fits; the spec puts both in one unit, and D327's Reopens
  names the figure that would move it.
