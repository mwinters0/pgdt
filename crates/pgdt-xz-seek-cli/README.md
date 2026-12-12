# `xz-seek`

`xz-seek` reads a byte range out of an `.xz` file without decoding the whole
thing first:

```sh
xz-seek dump.xz 65536 131072 > excerpt
```

That prints uncompressed bytes `[65536, 131072)` of `dump.xz` to stdout. The
range is half-open — `stop` is one past the last byte you get — and omitting
`stop`, or writing `0` or `max`, means "to the end of the file":

```sh
xz-seek dump.xz 65536 > rest-of-file
```

`start` is required for a read: `xz -dc` already exists for reading the whole
file, and making `start` optional here would turn a typo'd command into a
730 GB decode.

There is no way to give a negative or end-relative offset — no `-100` for
"the last 100 bytes", no `end-100`. Both collide with how the flags are
parsed or invent a second arithmetic grammar; if you need one, the file's
uncompressed size is one query away and you already have shell arithmetic.

The binary is built from this package, `cargo build --release -p
pgdt-xz-seek-cli`, over the `pgdt-xz-seek` library beside it; `pgdt`'s releases
do not carry it.

## Sizes: `65536`, `64KiB`, or `64Ki` — all the same

`start`, `stop`, and every size-valued flag below accept a plain number of
bytes or a number with a multiplier suffix: `k`/`K` (2^10), `m`/`M` (2^20),
`g`/`G` (2^30), `t`/`T` (2^40), `p`/`P` (2^50), each optionally followed by
`i`, `iB`, or `B`. So `64KiB`, `64KB`, `64Ki`, and `65536` all mean the same
thing.

**Every suffix is base-2**, including the plain letter: `1kB` is 1024, not
1000. That is `xz`'s own reading of these strings, followed here on purpose
— a tool sitting beside `xz` that quietly meant something different by the
same input would be worse than one that agrees with it.

`t`/`T` and `p`/`P` go further than `xz` accepts on its own command line,
whose suffixes stop at `g`/`G`. They are shorthand: every offset `xz-seek`
reads can also be written as `xz` would, in `G` or in plain digits.

`max` is also accepted for `stop`, meaning the same thing as `0` — end of
file. It is not accepted for `start`; there is no "last byte" reading for a
range's beginning. `-M` takes it too, as `xz`'s `--memlimit` does (below).

## The sidecar: walk the footers once

The first thing any read does is find out where the blocks are, and on a
file built from many concatenated streams that walk costs one disk seek per
stream — minutes, on a file with tens of thousands of them. `xz-seek` pays
that once and saves the answer beside the file:

```sh
$ xz-seek dump.xz 65536 131072 > excerpt   # first run: walks the footers,
                                            # writes dump.xz.seektable
$ xz-seek dump.xz 0 65536 > head           # every later run: reads the
                                            # sidecar instead
```

Nothing has to be run up front — the first ordinary read builds the sidecar
for you. If you would rather build it as its own step (so a producer can
ship a file with its sidecar already beside it, for instance), `--index`
does exactly that and nothing else: it walks the footers, writes the
sidecar, decodes no bytes, prints nothing on success, and refuses a
`START`/`STOP` range rather than silently ignoring one.

```sh
xz-seek dump.xz --index
```

**`--seektable <path>`** names the sidecar file, in case you want it
somewhere other than `<FILE>.seektable`. The literal `none` turns the
sidecar off entirely — read or write — which means every invocation pays
the walk again:

```sh
xz-seek dump.xz --seektable /elsewhere/dump.idx 65536 131072 > excerpt
xz-seek dump.xz --seektable none 65536 131072 > excerpt   # always re-walks
```

**A sidecar that will not read back is an error, never a silent re-walk.**
If the file at the sidecar path is truncated, garbage, or was written by a
version of `xz-seek` that no longer agrees with it, or if it parses fine but
cannot describe this file (a different size, or blocks that do not add up to
it), `xz-seek` refuses and tells you which file is at fault:

```sh
$ xz-seek dump.xz 0 100 > out
xz-seek: the sidecar at dump.xz.seektable is not a valid seek-table envelope: expected ident at line 1 column 2

$ xz-seek dump.xz 0 100 --seektable other.seektable > out
xz-seek: the supplied seek table is invalid, at offset 420288; the sidecar at other.seektable does not match this file — delete it and it will be re-walked
```

A file rewritten at the same size can leave a sidecar that still adds up, and
then nothing is wrong until a read reaches a block that is not where the
sidecar says. A damaged file fails the same way, so a read that fails on the
file's bytes names the sidecar its table came from and leaves you to say
whether the file has changed:

```sh
$ xz-seek dump.xz 100000 > out
xz-seek: stream index disagrees with the blocks, at offset 26696; the seek table came from dump.xz.seektable; if dump.xz has changed since it was written, delete it and run again
```

The remedy is the same for all three: delete the
sidecar (or point `--seektable` somewhere else) and the next run builds a
fresh one. None of them falls back to
walking on your behalf — a tool that quietly re-walked and overwrote a bad
sidecar would make its own writer's bugs invisible.

The sidecar's format is documented, not promised: it is a JSON envelope
carrying a version field, and a version mismatch is one more reason a
sidecar is refused rather than silently reinterpreted.

## Where the bytes go

Output goes to stdout by default. `-o`/`--output <PATH>` writes to a file
instead:

```sh
xz-seek dump.xz 65536 131072 -o excerpt.bin
```

**Writing to a terminal is refused** — a byte range is binary far more often
than not, and a terminal is a bad place for it to land by accident:

```sh
$ xz-seek dump.xz 65536 131072
xz-seek: refusing to write to a terminal; use -f to force, or -o to write to a file
```

`-f`/`--force` writes anyway. Neither the refusal nor `-f` has anything to
do with `--index` or `--dry-run`, which print nothing but plan text or
nothing at all, so `-f` beside either is refused — see below.

## Verification: `--verify full|streaming|off`

Every block a read touches has an integrity check, computed as it decodes
and compared against the value in the file. `--verify` controls how
strictly that check is enforced, and the default is `streaming`:

- **`streaming`** (default) — a block is verified as its decode reaches its
  end, which a range read reaches before handing over any of its bytes, even
  where the range ends mid-block (below).
- **`full`** — every block a read touches is fully verified before you get
  any of its bytes.
- **`off`** — no checks are computed at all. `--ignore-check` is a shorter
  spelling of `--verify off`.

On a range read, `full` and `streaming` decode exactly the same bytes in
exactly the same amount of work — the only place they differ is a stream
declaring an integrity check this build does not implement (a rare, reserved
check id). Under `streaming`, such a block still decodes, unverified, and
`xz-seek` warns about it (below). Under `full`, the read is refused before
any byte of that block is produced.

## Warnings, errors, and exit status

Three exit codes, matching `xz`'s own convention: `0` success, `1` error,
`2` warning — a warning only, never on top of an error. A command line that
does not parse — an unknown flag, no `FILE`, a malformed size — is an error
too, exit `1` with a usage message; `--help` and `--version` exit `0`.

A flag the rest of the command line would leave doing nothing is refused,
exit `1`, rather than silently ignored: `--robot` without `--dry-run`, `-f`
beside `-o`, `-o`, `-f`, `-Q`, `--verify` or `--ignore-check` under
`--dry-run`, and those, `-M`, `-T` or `--budget` under `--index`. Only a flag
you typed counts — `--verify streaming` under `--dry-run` is refused, though
it is the default.

**Errors** (exit `1`) are one line naming what went wrong and, on a file
problem, where in the compressed file it happened:

```sh
$ xz-seek missing.xz 0 100 > out
xz-seek: No such file or directory (os error 2)

$ xz-seek dump.xz 0 100 -M 1MiB > out
xz-seek: memory limit exceeded: block at offset 12 declares a 4194304-byte dictionary, limit is 1048576 bytes
```

**The one warning** (exit `2`) fires when a range touches a stream declaring
an integrity check this build cannot compute, under `--verify streaming`
(the default) or `--verify off`. The bytes still come out — this is a
warning about verification, not about the read failing:

```sh
$ xz-seek dump.xz 0 100 -o out.bin
xz-seek: warning: the stream covering this range declares unsupported integrity check 0x5; its blocks were not verified
```

`-Q`/`--no-warn` keeps the warning on stderr but drops the exit code back to
`0`, for a script that wants to know but not fail on it:

```sh
xz-seek dump.xz 0 100 -o out.bin -Q   # prints the warning, exits 0
```

`-q`/`--quiet` (repeatable) turns messages off instead of changing the exit
status: once, it silences warnings; twice, it silences the error report too
(the exit code is unaffected either way). `-v`/`--verbose` adds the file
name to whatever prints:

```sh
$ xz-seek missing.xz 0 100 -v > out
xz-seek: No such file or directory (os error 2) [missing.xz]
```

## Threads, memory, and `--dry-run`

**`-T`/`--threads <NUM>`** sets how many decoder workers a read may use.
`0`, the default, is every core the machine reports; `1` reads serially.

**`--budget <BYTES>`** bounds what those workers hold — one decoded block, one
compressed window and one decoder each, the decoder's LZMA2
dictionary included — defaulting to `1400MiB`, a fixed number, so the default
behaves the same on every machine. `--budget 0` means unbounded. A budget too
small for even one worker is not refused: it clamps to one worker and says so,
rather than failing a read that could still complete, just serially.

**The reported footprint is the whole a read holds**, so there is no second
number to add to it. The dictionary inside it is read from the first block
header of each stream the range touches, which makes it a very good estimate
and not a hard ceiling: a file whose *later* block in a stream declares a
larger dictionary than its first is charged the first's, and `xz` writes such a
file if you give it `--block-list` with more than one `--filtersN=` chain.

`-M` is what cannot be exceeded, per worker, because a block declaring a larger
dictionary than that is refused before any decoder is built. So the report
prints `-M` × the worker count as a **ceiling on** the dictionary it already
charged, never as an addition: `--dry-run` says the dictionary the footprint
charges "cannot exceed" that figure, and `--robot` carries it as its own
`dictionary_ceiling` key beside `footprint`. Files written by `xz` at its usual
presets declare an 8 MiB dictionary, so at the default `-M 64MiB` that ceiling
is eight times what a real file will actually use.

**`--dry-run`** answers "what would this cost" without decoding a byte —
no decode, no allocation, just the plan a real read would follow. It reads
the seek table it plans from: the sidecar, or a walk of the file that writes
one:

```sh
$ xz-seek dump.xz 0 1048576 --dry-run
16 worker(s) (of 24 requested), 68814952 bytes (65.6 MiB), fits within the 1400.0 MiB budget — the dictionary that figure charges cannot exceed 1073741824 bytes (1024.0 MiB): -M (64.0 MiB) × 16 worker(s)

$ xz-seek dump.xz 0 1048576 --dry-run --budget 1
1 worker(s) (of 24 requested), 4300212 bytes (4.1 MiB), which exceeds the 0.0 MiB budget you set — the dictionary that figure charges cannot exceed 67108864 bytes (64.0 MiB): -M (64.0 MiB) × 1 worker(s)
```

The worker count shown is what the budget and the range's own block count
actually admit, which is why it can be lower than what `--threads` asked
for — the "(of N requested)" clause says by how much. The dictionary ceiling
follows the same admitted count, not the requested one.

**`--robot`** renders the plan as one line of tab-separated `key=value`
fields, the block count among them, for a script to parse instead of a
sentence to read. Without `--dry-run` it is
refused:

```sh
$ xz-seek dump.xz 0 1048576 --dry-run --robot
workers=16	requested_workers=24	blocks=16	budget=1468006400	footprint=68814952	fits=true	dictionary_ceiling=1073741824
```

**`-M`/`--memlimit <LIMIT>`** is a different bound from `--budget`: the
largest LZMA2 dictionary any one block is allowed to declare, in bytes,
defaulting to `64MiB` — what `xz -9` produces. A block declaring a larger
dictionary is refused before any backend object is built, which is the
error shown above under "Warnings, errors, and exit status". As with `xz`'s
`--memlimit`, `-M 0` resets the limit to its default and `-M max` lifts it;
`xz`'s `0` lifts it too only because its own default is no limit, where this
one's is 64 MiB.

## `-V`/`--version`

Prints the package version — the `pgdt` workspace's, which every member
shares — which decoder backend(s) this build compiled in, and which
integrity-check implementation it carries — the last two being build-time
choices with no other way to ask:

```sh
$ xz-seek --version
xz-seek <version>
backends: liblzma
check implementation: fast
```
