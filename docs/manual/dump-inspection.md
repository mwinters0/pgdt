# Dump inspection

`pgdt` tells you what is in a dump file — tables, roles, indexes, functions,
everything `pg_dump` wrote. It takes two
commands, and the split between them is the thing to learn first:

```sh
pgdt parse --source mydump.sql   # reads the dump, writes mydump.sql.pgdt
pgdt info  --source mydump.sql   # reports what that cache holds
```

**`parse` reads your dump. `info` never scans it.** On a
5KB dump the difference is invisible; on a 784GB one, `parse` is an hour of
disk and `info` is instant. Splitting them means a command that reads like a
question — "what is in this file?" — can never turn into an hour of I/O you
did not ask for.

An archive, which `pg_dump` writes under `--format=custom`, `directory` or `tar`,
is the exception: it opens with a listing of its own, which `info` reports with no
`parse` first unless the archive was compressed whole or is at a URL (below, "Archives:
`--format=custom`, `directory` and `tar`").

Run `parse` once per dump file. Everything after that is `info`, answered from
the cache, and `query`, which answers from the cache *and* the blocks it
needs — row data is never cached, so `query` always reads the file.

## `parse`: reading the dump

```sh
pgdt parse --source mydump.sql
```

It scans the file end to end, writes the cache beside it
(`mydump.sql.pgdt`), and prints the same listing `info` prints — under
`--postgres-invalid-values strict` naming under each table what it left
unchecked, as `info --detail` does. Pass
`--cache <path>` to put the cache somewhere else — worth doing when the dump
sits on a read-only mount, since the default location is next to the dump.

**An interrupted parse is not wasted work.** The scan banks its progress at
`COPY` block boundaries as it goes, so a run killed at minute 50 of 60 leaves
most of those 50 minutes on disk. Run `parse` again and it picks up where it
stopped:

```
$ pgdt parse --source koji.dump
resumed a previous scan at byte 612000104448 of 784019857152
...
```

Resuming is the default, and there is no flag for the opposite: **delete the
cache** if you want a scan from byte 0, both its files where it has two (below). Running `parse` against a file
that is already fully cached costs nothing and says so — unless it asks for
statistics the cache does not hold, or is `--postgres-invalid-values strict`
over tables no `strict` parse checked, when it re-reads only those tables
(see "`--statistics-level`" below).

The finished result is identical either way — a resumed scan and a
straight-through one produce the same index, byte for byte.

**A value PostgreSQL refuses stops it**, at the first, as it stops a restore of
the dump: `parse` fails naming the table, the column, the line — by the
number the restore's own error gives it and by its byte offset — and the value,
and the cache holds the scan as far as it last banked.
`--postgres-invalid-values ignore` goes on past each instead, recording them
in the cache, so a later `parse` without it fails on the first just the same
where it records statistics of that value's column.
`--postgres-invalid-values strict` checks every value rather than those it
reads for statistics, re-reading the tables the cache holds that no `strict`
parse checked — a resumed scan before it reads on — and, where the cache
already covered the whole file, saying so on the line above the listing.
Which values it checks, and what to do about one, is
[`type-handling.md`](type-handling.md), "When a value does not match its type".

**So does a `COPY` row ending otherwise than the first row of its table's
data**, whatever `--postgres-invalid-values` says: a dump converted to CR LF
line endings reads as the dump it was converted from, but one mixing LF and
CR LF rows in a table, or holding a raw carriage return in a row, fails
`parse` — and `query`, which maps the dump the same way — naming the table
and the line, as a restore of it fails. A table whose rows end in a bare
carriage return, which no `pg_dump` writes, is not split into its rows.

**Ctrl-C stops it cleanly.** On `SIGINT` (Ctrl-C) or `SIGTERM` (`docker stop`,
`kill`), `parse` stops at the next block or chunk boundary, writes everything
it has scanned to the cache, says where it stopped, and then ends by that same
signal — which a shell reports as 130 or 143, and which stops a script that
called it, as Ctrl-C stops any other command there:

```
$ pgdt parse --source koji.dump
^C
interrupted at byte 41231843328 of 784019857152 — the cache at koji.dump.pgdt holds the scan so far
re-run `pgdt parse --source koji.dump` to continue
```

An interrupt that arrives before the first banking says so instead — `nothing
was scanned or written`, and the re-run it suggests starts from the beginning
rather than continuing. No cache file is left behind in that case, so nothing
is named. An archive's listing is known from the start, so one interrupted says how many
of its tables are not read, and leaves a cache. One that arrives after the scan has finished — while the listing
prints — finds nothing to stop: the cache is whole, and the process ends at
once, cutting the listing short; `pgdt info` prints it from the cache.

**Run as a container's init process** — `docker run image pgdt …` makes it
one — no signal sent to `pgdt` but `SIGKILL` can end it unhandled, so an interrupted
`parse` exits 130 or 143 instead of dying by the signal, and every command,
`parse` before its scan included, exits 128 plus the number of any signal that
would end it elsewhere: `docker stop`'s `SIGTERM` and Ctrl-\'s `SIGQUIT` among
them. A crash's signal — `SIGSEGV`, `SIGBUS` and the like — still ends it as a
crash; sent by hand, it is ignored.

A clean stop loses only the block it was reading. A **second** Ctrl-C exits
immediately without waiting for the write, and so does `kill -9` or a crash —
they fall back to the last banking, losing any block that finished since. A
power cut does too, or to a banking shortly before it, where the latest had not
reached the disk: the scan goes on from there, the next command saying so where
what it finds is damaged rather than cut short. One in the
scan's first moments can leave the cache without its `.head`, which is refused
as below. `parse` banks often enough that the skipped work stays a small
fraction of the scan, each banking writing only what the scan has learned since
the last, and it spaces them by what one costs rather than by a fixed interval.
On a large dump, where blocks are minutes apart, every block is banked as it
finishes. Nothing is ever left *corrupt*, wherever a kill lands: every banking
before it stands. One before the first banking can leave the cache's files
behind, which every command reads as no cache at all. One in the instant
`--overwrite-unusable-cache` replaces an unfinished cache can leave half of the
old one, when the next command names the file to remove. `pgdt info` states how
far the cache goes.

**Until a `parse` finishes, a cache is two files**: `mydump.sql.pgdt` and
`mydump.sql.pgdt.head`, which holds what the scan has learned so far. Keep the
two together, moving or deleting both. The `parse` that finishes the scan leaves
one, `mydump.sql.pgdt`, having waited for it to reach the disk, so a power cut
after that costs nothing. A cache only `query` or `--preamble-only` ever wrote
usually stays two, and works as well. A cache missing one of its two, or paired
with another's, is refused, and left as it is, the message naming what to
remove:

```
Error: mydump.sql: the cache at mydump.sql.pgdt is missing its map, which is at mydump.sql.pgdt.head until a parse finishes it — remove mydump.sql.pgdt, name a different cache path, or have a scan replace it (`--cache <path>`; `--overwrite-unusable-cache`)
```

Take care with a finished cache beside another's `.head`: removing that `.head`
alone gives you the cache back, where `--overwrite-unusable-cache` scans again
from the start. A file named `mydump.sql.pgdt.head` that pgdt did not write is
refused too, and nothing replaces it: move it, or name another cache path.

**One command writes a cache at a time.** While a `parse` runs, or a `query`
reading through the dump to find its table once it has begun saving what it
learns, a second `parse` over the same cache is refused at its start:

```
Error: koji.dump: another run is writing the cache at koji.dump.pgdt — wait for it to finish, or name a different cache path (`--cache <path>`)
```

A `query` is not refused: it answers as it always does, saves nothing of what it
learned, and says so once on stderr (`another run is writing the cache, so this
one saves nothing to it`). It saves nothing either where another run wrote the
cache after it began, rather than put its own, older findings over them. `info`, `pgdt sql`,
and a `query` of a table the cache already covers write nothing, so they read
the cache whoever is writing it.
Nothing needs cleaning up after a killed run: the hold it had on the cache ends
with it. Where the cache is on a filesystem that supports no such hold, pgdt
warns and carries on without; run one command at a time there. On an SMB (CIFS)
share not mounted with `nobrl`, another command may be refused even the reading
of a cache until the run writing it ends.

### `parse --preamble-only`

If you only want the header block — server and `pg_dump` versions, extension
and user-defined-type counts — `--preamble-only` stops at the start of the
first table's data instead of reading the whole file. Its cost does not depend
on the dump's size: preamble-only on a 5KB dump and on a 500GB one take the
same time, because `pg_dump` always writes every `CREATE EXTENSION`/`CREATE
TYPE` ahead of any table's data, `COPY` blocks or `INSERT` statements alike.

It leaves an ordinary — partial — cache, which `info` then reads like any
other. The table listing stays empty until you run a full `parse`, and the
roles, tablespaces and object kinds `info` names are those the header block holds,
the rest coming later in the file. An archive's lists every table, each `not read`,
and every object, its own listing standing at its start.

### `.xz` files are read directly

If your dump is `.xz`-compressed, hand it over as it is — there is nothing to
decompress first, and no flag to pass:

```sh
pgdt parse --source mydump.sql.xz
pgdt info  --source mydump.sql.xz
pgdt query --source mydump.sql.xz --table public.widgets
```

Everything works exactly as it does on an uncompressed file: the same listing,
the same cache (written to `mydump.sql.xz.pgdt`), the same rows. Recognition
is by content, not by name, so a compressed dump called something other than
`.xz` is still read as one, and a file *named* `.xz` that is really plain text
is still read as plain text.

**gzip is read the same way** — what `pg_dump -Fp --compress` writes at any
level, `pg_dump | gzip`, gzip files concatenated, and what `bgzip` writes —
though the first command to read one pays for something an `.xz` file does
not need (below, "gzip files: the first pass builds the index").

**zstd and lz4 are read as gzip is** — what `pg_dump -Fp --compress=zstd`,
`zstd:long` or `lz4` writes, what the `zstd` and `lz4` tools write, files
concatenated, and zstd's seekable format — the first command to read one
paying for the same first pass, but for a seekable file on local disk (below,
"zstd and lz4 files").

**One `.xz` file in three is slow to seek into, and pgdt says so when it is.**
An `.xz` file made of a single compressed block has nothing to seek by, so
reading anything but the start of it means decoding from the beginning:

```
diagnostics:
    [warning] this .xz source has no seek structure: its largest block holds 1503238553 byte(s) of plaintext (1 block(s)) — a read behind another decodes it again from byte 0 unless that block is held; recompress with `xz -T0` or `--block-size=<size>` for random access
```

You would feel it only on a large one, and the warning says how large its block
is: a single-block file the budget has room to hold four times over, with room
to spare for the decoder itself, is decoded once and read from there, whatever
`--jobs` says. A bigger one is decoded again on every backward read. A `parse` of it from the start decodes it three times:
to check the block its first read stopped inside, for the rows, and at the end
of the scan to collect the schema text it saves. A `query` pays it at each read
behind the last. How large a block there is room for depends on the read-buffer
budget, which is carved out of your memory allowance (below, "`--jobs` and
`--memory`"). The remedy is in the message —
recompressing with `xz -T0` or an
explicit `--block-size` produces a file pgdt can seek into. Files that
`xz` produced with threads, or that were made by concatenating several `.xz`
files, are already seekable and earn no warning.

**What is checked is what the file carries.** Each block is checked against
the check its stream declares — `xz` writes CRC64 by default — as its last
byte decodes, and a mismatch stops the run. A stream written with
`xz --check=none` carries none, and nothing in it is checked.

You can also ask a file what shape it is in, at any time and without reading
it: `pgdt info --detail` prints one line naming the container's blocks,
streams and largest block. It comes out of the cache, so it costs nothing and
works from a `--cache` alone:

```
$ pgdt info --source mydump.sql.xz --detail
compression: xz — 5700 block(s) in 1 stream(s), largest block 134217728 bytes uncompressed
```

`largest block` is what pgdt's read buffers have to clear **four times over**,
with the read buffer and the decompressor's own working memory beside it —
roughly 10 MB more, for the reasons below under "`--jobs` and `--memory`", which
says what of `--memory` is left for them. The
alternative way to learn it is `xz --list`, which on a file of many
concatenated streams reads every one of their footers.

Note that pgdt has to read the file's block index before it can read anything
else. On a file built from many concatenated streams — the shape a chunked
download or a `cat a.xz b.xz` produces — that index costs one disk seek per
stream, which on a very large file on a hard disk is minutes. You pay it once:
`pgdt parse` saves the index in the cache beside the dump, and every command
after that takes it from there. A file compressed in one go with `xz -T0` or
`--block-size` never has the problem at all — its index is a single read
whatever the file's size.

If the cache stops matching the file it sits beside — you replaced the dump,
or pointed `--cache` at another file's cache — pgdt says so rather than
quietly working around it. Where the file's size or its compression differs
from what the cache records, all three commands refuse, `parse` included: a
cache that does not describe this file describes some *other* file, and
scanning would write over it. One of the same size and compression is read,
with a warning where the file's modification time is not the one the cache
records, unless `--strict-identity` says it must be (below). Delete it, or point `--cache` somewhere else,
and `parse` builds a fresh one — or, where the file really is replaced under
the same name, pass `--overwrite-unusable-cache` (below).

### gzip files: the first pass builds the index

A gzip file says nothing about where inside it a read could begin. So the
first command to read one reads it from start to end — its **first pass** —
and records as it goes a place a later read can begin about every 24 MiB of
the dump, with the 32 KiB of history a read starting there needs. The cache
that command saves keeps them, and every command after it reads the file as
an `.xz` file is read: in **pallets**, the runs between those places, each
decoded whole from its start, by as many readers as
`--jobs` and `--memory` buy, a backward read decoding only from the start of
its pallet. Run `parse` once and nothing after it pays the first pass again.

```
$ pgdt parse --source mydump.sql.gz --statistics-level metadata
2026-12-30T00:10:21.001665615Z  INFO running inside a stated memory allocation limit_bytes=4294967296 limit_read_from=/sys/fs/cgroup/memory.max jobs_flag=(not stated) memory_flag=(not stated)
2026-12-30T00:10:21.00248248Z  INFO resolved the arrangement jobs=12 (recommended by the source) memory_bytes=1287421131 (discovered: /sys/fs/cgroup/memory.max states a limit of 4294967296 byte(s)) statistics_bytes=1544572853 (discovered)
2026-12-30T00:10:21.00253056Z  INFO preamble scan started bytes=at least 0 chunk_size=1048576 jobs=12 memory_bytes=1287421131
2026-12-30T00:10:21.002563171Z  INFO first pass started, inflating in parallel while it builds the index source=mydump.sql.gz codec=gzip workers=12
2026-12-30T00:10:21.015199989Z  INFO preamble scan complete bytes=1048576 reached_eof=false
2026-12-30T00:10:21.025774813Z  INFO scan started bytes=at least 0 resumed_from=425 chunk_size=1048576 jobs=12 memory_bytes=1287421131
2026-12-30T00:10:21.026476982Z  INFO scan arrangement jobs=1 asked=12 bound_by="source"
2026-12-30T00:10:21.954953387Z  INFO first pass complete, the index built source=mydump.sql.gz codec=gzip pallets=128 members=1
2026-12-30T00:10:21.980044598Z  INFO scan complete bytes=3221227790 reached_eof=true
```

**The workers share the first pass's decompressing, and its scan where that is
work too.** Where a `parse` only maps the dump, decompressing is where the
first pass spends its time, so pgdt decompresses ahead of the scan on the
workers the `first pass started` line names, and one reader scans what they hand
it in order. That is why `scan arrangement` says `jobs=1` on such a pass,
whatever was asked: it is expected, and says nothing is short. Where the
`parse` gathers statistics or checks rows, scanning costs as much, and from
`--jobs 3` a worker scans wherever text is ready for one and decompresses ahead
wherever none is, so the two keep pace with each other at any count. A
directory archive's `.gz` files are read so too, and in a file of 4 MiB or less,
which one worker decompresses, the rest scan. With no `--jobs`, a gzip file on disk
takes the CPUs this process was given where the `parse` gathers statistics or
checks rows, or as many as a file of its length can keep busy where that is fewer (below,
"`--jobs` and `--memory`"). Where it only maps the dump, it takes one worker for each physical
core among the CPUs this process may run
on, or as many as its CPU quota allows where that is fewer — on a machine with
two hardware threads to a core, half its CPUs, the
second thread of a core having bought nothing measured — and never more than
the file has 4 MiB stretches of compressed bytes. `--jobs` states the count,
`--jobs 1` reads serially. The read-buffer budget is charged one first pass,
about 2 MiB, once what the pass holds of text not yet read, about 17 MiB, and
for each worker past the first a read chunk and what it holds
decompressing ahead, about 109 MiB, no more of those than the file has such
stretches; where the `parse` gathers statistics or checks rows, one worker fewer
decompresses ahead and each is charged 28 MiB of text to scan, with three times
that once for the text kept ready. A `--memory` too small for that many lowers
the count as it lowers an `.xz` file's readers (below, "`--jobs` and
`--memory`"). Once the index is built the file recommends its CPUs, as an `.xz`
file does.

**What the workers buy depends on how the file was written.** A file whose
writer ended a deflate block every so often — `pg_dump -Z` over zlib or
zlib-ng at its default level, and `gzip` — gives each worker a place to start,
and its first pass runs several times faster than one worker reads it. A file
whose writer ended no block before its last bytes, as zlib-rs's level 1 does and
zlib-ng's in its default build, gives the workers nowhere to start: they
stop looking once one has found nothing, and the file is read at its serial
pace at any `--jobs`. That pace is itself slower than a level-6 file's of the
same dump. Either kind is seekable once its index is built.

**A `parse` stopped during the first pass resumes from the last place it
saved**, its started line naming the place (`checkpoint=`) and how far into
the dump it lies (`plaintext=`):

```
2026-10-29T15:00:58.736495037Z  INFO first pass started, resuming from a saved checkpoint and inflating in parallel while it builds the index source=mydump.sql.gz codec=gzip checkpoint=115 plaintext=2894120859 workers=12
```

Until the first pass reaches the end, nobody knows how large the dump is —
gzip records its size only modulo 4 GiB — so `scan started` says `bytes=at
least …`, an interrupted `parse` says `interrupted at byte … of at least …`,
and `info` says `the total is not known until a scan reaches the end`.

**The history a read needs is written to disk as the pass goes, not held in
memory**: to the cache's own file, once — or, where the cache is turned off or
another command is writing it, to a file with no name, gone with the process
whatever ends it, in the system's temp directory (`TMPDIR`) or the cache's. It
grows by up to 32 KiB for each 24 MiB of the dump,
about a 768th of it — some 1 GB for a 784 GB dump. A run that cannot make its
file stops at the first
place it records history, 24 MiB in (a smaller dump never does), and one that cannot write to it — a disk filling partway
through the pass — or read it back stops there; each names the cache, or the directory:

```
Error: cannot make the file a gzip first pass holds its windows in, in /tmp: Read-only file system (os error 30)
```

**A `query` that settles its table before the first pass has reached the end
of the file says so** before its rows, since it reads them with one reader
for that reason alone:

```
note: this gzip source has no complete index yet, so it is read with one reader, through the first pass that places its checkpoints as it goes; once a read reaches its end, its reads are cut at those checkpoints, and so are a later run's through any cache this run saves
```

**One kind of gzip file stays slow to seek into, and pgdt says so.** A place
a read can begin falls where the writer ended a deflate block — or, inside a
block coded with deflate's fixed codes, between any two of its symbols — so,
a `--checkpoint-budget` aside (below), only a writer that coded more than the 24
MiB spacing in one block of codes it chose itself can leave a pallet wider than
twice that, which every read inside
it decodes from its start — that, or a member whose header claims to be
BGZF's while holding more than BGZF's 64 KiB. No zlib-family writer does, at any
level; an encoder that does is named by the warning, from the first pass's
end on:

```
diagnostics:
    [warning] this gzip source has no seek structure: its largest pallet holds 67108864 byte(s) of plaintext (3 pallet(s)), its writer having coded more than the 25165824-byte spacing its checkpoints are placed at in one dynamic deflate block — every read inside a pallet decodes it from its start; recompress with `bgzip` or `gzip` for random access
```

**A BGZF file — what `bgzip` writes — states where each member ends**, so a
local one needs no first pass: pgdt walks its members' headers when it opens
it, gathering them into pallets of about 24 MiB, and reads it as an `.xz` file
from the first command, with its CPUs. The walk is said on stderr as the
`.xz` seek-table walk is, and reads every header in the file once, so a cache
saves it too:

```
2026-10-29T15:01:12.363338492Z  INFO BGZF member walk started source=mydump.sql.bgz codec=gzip
2026-10-29T15:01:13.890568826Z  INFO BGZF member walk complete source=mydump.sql.bgz codec=gzip pallets=128 members=49346
```

A file that opens as BGZF but whose chain of members does not hold — damaged,
or with a member after the first that is not BGZF's — is said at
`WARN` (`BGZF member walk stopped: …`) and read by a first pass like any gzip
file. A BGZF file read over HTTP is read by a first pass too (below).

**Every gzip member carries a check, and it is checked.** The first pass holds
each member to its CRC-32 and length as it decodes it, and records a checksum
of each pallet besides, or of each parcel where a pallet holds several (below);
every later read is held to that, or in a BGZF file to its members' own. A mismatch stops the run.

`info --detail`'s compression line names a gzip file's pallets and members:

```
compression: gzip — 128 pallet(s) in 1 member(s), largest pallet 25274047 bytes uncompressed
```

`largest pallet` is what the read buffers have to clear four times over, as
`largest block` is for an `.xz` file; a gzip file's pallets being about 24 MiB,
one reader of it asks a little less than a 24 MiB-block `.xz` file's, its
decoder holding less. Where the first pass's budget left a checkpoint out
(`--checkpoint-budget`, below), the line says how many parcels the pallets hold,
`128 pallet(s) of 160 parcel(s)`: a parcel is the run from one place the spacing
owes to the next, and each place left out still ends one, whose own check a
read compares as it passes it. A reader then holds a parcel at a time, about 24
MiB however wide its pallet, over HTTP as on this machine, so it is the largest
parcel the read buffers clear four times over.

### zstd and lz4 files

A zstd or lz4 file is read as a gzip file is (above): its first pass reads it
from start to end and records the places a later read can begin, the cache
keeps them, and every command after it reads the file in pallets between them,
with its CPUs. A `parse` stopped during the pass resumes from its last saved
place, and a `query` that settles its table before the pass ends says so, both
as for gzip. What differs:

**The first pass decompresses on one worker.** A zstd or lz4 file gives a second
one nowhere to start decompressing until the pass has been there. Where `parse`
only maps the dump, that worker scans too. Where it gathers statistics or checks
rows, a second worker lets it decompress ahead of the scan, if the memory allowance
holds the text it keeps ready, and each worker past the second scans beside the
first, until the parse takes about as long as decompressing alone would. With no
`--jobs` such a `parse` may use the CPUs this process was given, or as many as a file of
its length can keep busy where that is fewer (below, "`--jobs` and `--memory`"), a
worker scanning only once there is text ready for it, so a file the decompressing holds
back keeps few of them busy.
An archive's data is read so too, in a `--format=tar` archive compressed whole
and, compressed, in a custom archive or a directory one's `.zst` or `.lz4` file;
its `.gz` file is read as a gzip dump is (above):

```
$ pgdt parse --source mydump.sql.zst
2026-12-11T07:59:07.866063519Z  INFO first pass started, decoding serially while it builds the index source=mydump.sql.zst codec=zstd
2026-12-11T07:59:08.637963688Z  INFO first pass complete, the index built source=mydump.sql.zst codec=zstd pallets=5 frames=1
```

**A zstd file's places are as far apart as its window makes them.** A read
beginning inside a zstd file needs the history the frame's header declares, its
*window*, so pgdt places them every 24 MiB or every twelve windows, whichever is
further. What `pg_dump --compress=zstd` writes declares a 2 MiB window, so its
pallets are 24 MiB, as gzip's are; but the history it saves for each is the
whole window, about a twelfth of the dump over all of them. Each is compressed
as it is saved, which takes rows of text to between a quarter and a tenth, so
the cache grows as the pass goes, by some 7 GB
for a 784 GB dump whose rows compress as well as that last. Each is written
once; what of it has not reached the disk when the final table is read, a
`parse` waits for before it ends, with nothing on stderr meanwhile. An lz4
file's history is at most 64 KiB a place, none where its blocks are
independent, as the `lz4` tool writes them by default.

**`--checkpoint-budget` bounds what that history may take**, on `parse` and
on a `query` that runs the first pass: a share of the compressed dump's own
size, `--checkpoint-budget 5%`, or `none`. Left unstated it is 10%. A place
whose history would pass the share of the dump read so far is left out, and the
pallet before it runs on to the next, 24 MiB further, or twelve windows, or sooner
to a place needing no history, the place left out still ending a parcel whose
check is compared as a read passes it: the cache
is smaller, and a later `query` decodes more before the rows it wants and cuts
the dump into fewer pieces. At zstd's default level, which `pg_dump
--compress=zstd` takes, a dump's history is some 7 to 10% of it, so the share
left unstated leaves out few places or none; a higher level makes the dump
smaller and not its history, so it may leave out more. A larger share never
places them closer than that spacing. `none` leaves out every place that needs any history, so a dump
compressed as one stream is one pallet, but an lz4 one of independent blocks. It bounds a gzip and an lz4 file's
history alike, whose own is far under it, and bears on no `.xz` file, nor on a
local BGZF file or zstd file in the seekable format, whose places are their
writers'. A few places left out of many earn no warning: the compression line's
parcels show them. Where it left out at least as many as it kept, and a pallet
is wider than 48 MiB for it, `info` and `parse` say so once the whole file is
indexed:

```
diagnostics:
    [warning] this zstd source's cache holds few places a read can start at: its first pass left out 2 for the budget it kept them within, so its largest pallet holds 63062226 byte(s) of plaintext (1 pallet(s)) and every read inside a pallet decodes it from its start; remove the cache and parse the source again within a larger budget for random access
```

A cache keeps the share it was begun under. A run stating another over it reads
it, and goes on with an unfinished one, as it is, and says so on stderr; remove
the cache to place them again.

**`pg_dump --compress=zstd:long` is slow to seek into, and pgdt says so.** Its
window is 128 MiB, so its places are 1.5 GiB apart, and every read inside a
pallet decodes it from its start. Any zstd file holding over 48 MiB of text
whose window is wider than 4 MiB is warned so, but one in zstd's seekable format
(below), whatever `--checkpoint-budget` left out of it: a larger share never
places them closer.

```
diagnostics:
    [warning] this zstd source has no seek structure: its largest pallet holds 102006512 byte(s) of plaintext (1 pallet(s)), its checkpoints placed 1610612736 bytes apart after its first frame's window — every read inside a pallet decodes it from its start; rewrite it in zstd's seekable format (`t2sz`, `zeekstd`) for random access
```

It also costs memory a smaller allowance cannot give back: one decode of a
zstd file is counted at four of its windows, over 512 MiB for `long`, whatever
`--memory` says. A run whose allowance cannot hold one reader's decode is
refused before it scans any of the dump, naming the allowance that would read it (below,
"`--jobs` and `--memory`"):

```
Error: not enough memory to decode this compressed input: one decode of it takes 514 MiB, whatever the allowance, and the 1 GiB allowance stated leaves one reader 49.3 MiB once the 320 MiB kept for statistics, other reads and the allocator is set aside — this workload needs at least 1.6 GiB available, stated as its allowance (`--memory`)
```

A file whose later frame declares a wider window than its first is refused the
same way where the first pass reaches that frame, if the allowance cannot hold
its decode. A window wider than the largest libzstd decodes — wider than any the
`zstd` tool writes, `--long=31` included — is refused from its header, and so is
a frame of either codec that names a dictionary, which nothing could supply.

**A local seekable zstd file needs no first pass.** zstd's seekable format — what
`t2sz` and `zeekstd` write — ends in a table of its frames, which pgdt reads
when it opens a local file, with each frame's header, so the first command reads
it with its CPUs. Its frames are gathered into pallets of about 24 MiB, a frame
being the one place a read can begin, and the read is said on stderr as the
BGZF walk is:

```
2026-12-11T08:00:14.381050524Z  INFO zstd seek table read started source=mydump.sql.zst codec=zstd frames=98
2026-12-11T08:00:14.38359552Z  INFO zstd seek table read complete source=mydump.sql.zst codec=zstd pallets=5 frames=98
```

A table whose frames are too large to seek by — one wider than 24 MiB making a
pallet wider than 48 — is warned (`this zstd source's seek table is too coarse to seek by`), naming
smaller frames as the remedy. A table that does not hold is said at `WARN`
(`zstd seek table set aside: …`), and the file read by a first pass like any
zstd file, its checksums unapplied; but a frame header that pass would refuse —
a reserved bit set, a window past the largest, a dictionary — is refused at
open, before any row.

**What is checked is what the file carries.** A frame's own checksum — which
the `zstd` and `lz4` tools write by default — is checked as the first pass
decodes the frame, and one a seekable file's table lists for a frame as the
frame is decoded; a mismatch stops the run. `pg_dump` writes none, so its zstd
and lz4 output has nothing to check the first pass against; pgdt records a
checksum of each pallet as the pass decodes it, or of each of its parcels where it
holds several, and every later read is held to that.

`info --detail`'s compression line names a zstd or lz4 file's pallets and frames:

```
compression: zstd — 5 pallet(s) in 1 frame(s), largest pallet 25165824 bytes uncompressed
```

### Archives: `--format=custom`, `directory` and `tar`

An archive `pg_dump` writes with `-Fc`, `-Fd` or `-Ft` is read as the plain dump of
the same database is: name it as `--source`, to every command, a directory archive
by its directory. It is recognized by its content, whatever it is called.

```sh
pgdt info  --source mydb.dump                          # needs no parse
pgdt query --source mydb.dir --table public.widgets    # reads that table alone
pgdt parse --source mydb.tar.zst                       # reads them all
```

Every archive `pg_dump` 13 to 18 writes is read, its rows as `COPY` data or as
`INSERT` statements, and its data compressed by gzip, lz4 or zstd or not at all; a
tar's never is. The cache sits beside the archive, and beside a directory rather than
in it: `mydb.dir.pgdt`.

**An archive whose data is not compressed is read inside a file compressed whole**, by
gzip, `xz`, zstd or lz4: any `mydb.tar.gz` of a tar `pg_dump` wrote, `pg_dump -Ft |
zstd`, `pg_dump -Fc -Z0 | zstd`. It is read as a compressed plain dump is (above), so
`info` finds no cache until a `parse`, of which `--preamble-only` is enough to list
every table.

**`info` answers before any `parse`** of any other on this machine. An archive opens with a table of
contents naming every object in it, so its tables and their columns, its roles, its
object kinds and its versions are known without a row being read. What only the rows
say, how many there are, waits for a `parse`, or for a `query` of that table:

```
Scan completion: 1 of 6 table(s) read (250 of 959 stored bytes)

database: shop
  server version: 18.7
  ...

archive: --format=custom, version 1.16, gzip, created 2026-12-12 17:51:21 by its writer's clock

...

logs.events (not read)
    columns: event_id bigint, widget_id integer, message text, logged_at timestamp with time zone
public.widgets (5 rows)
    level: data
    columns: id integer, name text, description text, is_active boolean, created_at timestamp with time zone

6 COPY block(s), 5 row(s) in 1 block(s), 5 not read
```

`Scan completion` counts tables, and the bytes of their data the file holds, as
it is stored there, left out while any table's place, or where the file ends, is unknown
(below). The `archive:` line gives the format and its version, the compression — of a directory,
what its tables' files were found in, `gzip and uncompressed` where they differ — and when
`pg_dump` began, by the clock of the machine it ran on: the archive states no
time zone.

**`query` reads the data its table's rows come from and no other's**, parsed or not — its
own, its [descendants'](descendants.md), and TimescaleDB's catalog where it has one — and adds what
it learned to the cache, so an archive queried and never parsed lists that table
as read and the rest as `not read`. `pgdt sql` reads what the cache holds: it
lists the tables read so far and names each other one on stderr, until a `parse`.

**Reading one is not yet fast.** A table's data, compressed or in a
`--format=custom` archive, is first read from its start: by one reader where it is not
compressed, whatever `--jobs` says, as a gzip dump's is in a directory's `.gz` file, and otherwise
as a zstd dump's is under a stated `--jobs` ("zstd and lz4 files", above). The cache then keeps where a
later read can begin, so a query of the table skips to the rows it needs and splits
them among readers, as in a compressed dump; stopped before the table's end, it keeps
nothing of it. **With no `--jobs`, an archive holding compressed data takes one count for
every table**, from the one that can be split furthest: one worker until a table has been read, then
the CPUs this process was given, or fewer where no table read has that many places to begin at. A
directory's long `.gz` file is the exception, read the first time by a
worker for each physical core or as many as a CPU quota allows, as a gzip dump is. `parse` reads one
table at a time, and one that gathers statistics or checks rows takes from the start as many of
those CPUs as the longest table not read yet can keep busy, counted by the bytes it is stored in as
a dump's are (below, "`--jobs` and `--memory`"), a worker scanning only
once there is text ready for it. An archive `pg_dump` wrote through a pipe does not say where
its tables' data is, so until they are read any of them may be long, and one of short tables alone takes
those CPUs too, for nothing; what that can cost its statistics, and the `--jobs` that keeps them, is
under "`--jobs` and `--memory`" below. An interrupted one keeps every table it finished and reads the one it
was in again. An uncompressed table's data in a
directory or a tar is read as a plain dump's is, by as many readers, and in a tar
compressed whole by as many as a plain dump compressed the same way.

**Each table of a directory archive is a file of its own**, read by the name it is found
under, as `pg_restore` reads it: one compressed by `pg_dump` or by hand — `gzip
mydb.dir/*`, `toc.dat` and all — is decompressed as it is read, and one decompressed by
hand is read as it is. Where any table's file is compressed, an uncompressed one beside it is
read by up to as many readers as `--jobs` says, or as the compressed ones take with none
stated, each reader holding what a decompression takes besides. The cache records
the name and size of `toc.dat` and of each table's file, and one that differs, is gone or
is new refuses it, naming the file ("When `info` says it cannot answer", below). Their
modification times, which copying a directory often renews, are only warned of.

**`--map` lists each object by the ID `pg_restore --list` gives it**, its
definition and its data apart:

```
[3234, 3557) 220; TABLE public.widgets
...
[7836, 8086) 3473; COPY public.widgets (5 rows)
```

and of a directory names the file each lies in, and where in that file — in `toc.dat`,
by that name and in its decompressed bytes, where one was compressed by hand:

```
toc.dat [3186, 3505) 220; TABLE public.widgets
...
3473.dat.gz [0, 246) 3473; COPY public.widgets (5 rows)
```

A value refused inside a table's data has its place named the same way, as an offset in that
entry's uncompressed data — `offset 93 of entry 3473 (TABLE DATA public.widgets)` —
and, by a `parse`, its line as the server's own `COPY` error would, from 1 at the table's first row.
Data that is itself damaged is named by the entry's ID alone, with where in the archive,
or what its decompression says of it.

**A tar does not say where each table's data is, nor does a custom archive written to a
pipe** — `docker exec db pg_dump -Fc mydb > mydb.dump` writes one — so the file is read to
find it, and a line on stderr says so. `info` finds nothing it needs there. A
`query` reads as far as its table, decompressing only that table, and a `parse`
each table where the last one ended; in a tar either passes over a table from its
header, unless the tar is compressed whole, when what lies between is decompressed.
What either finds is kept in the cache, and a later run looks on from there.

**An archive cut short is read as far as it is whole** — a `pg_dump` that
stopped, or a copy that did. A `query` of a table whose data is all there
answers, and one of any other table fails, naming it. `parse` reads and saves every
table it can, then fails naming the first entry it cannot, each time it is run:

```
Error: mydb.dump: the archive is cut short: the file ends before the data of entry 3476 (TABLE DATA public.escapes) does, and only the tables whose data is whole can be read
```

Once a run has found that, `info` says on its `archive:` line where the file stops.
In a directory archive, a file missing or cut short — a compressed one ending inside
its compression too — costs its own table alone: `parse` reads every other first, and
names the file. A `parse` also checks that every large object the directory lists
has its file, opening none, so one cut short goes unseen.
Each table's data carries its compression's own checksum where `pg_dump` wrote
one, as it does for gzip, and a read of the whole table is held to it. A read that
stops early, as a `LIMIT` in `pgdt sql` does, is not.

**An archive always names its database**, the collation its text is ordered by and
its encoding, as a plain dump does only under `--create`
([type handling](type-handling.md#text-ordering-is-bytewise-and-your-servers-may-not-be)).

These are refused, each by name. Of one at a URL or compressed whole, it is `parse` and
`query` that say so, `info` saying only that it finds no cache:

| What | What to do |
|---|---|
| An archive at a URL | Copy it to this machine. |
| An archive whose data is compressed, compressed whole again, `pg_dump -Fc \| gzip` | Decompress the file; `pg_dump -Fc` compresses its own. |
| A directory archive packed with `tar`, `tar czf mydb.tar.gz mydb.dir/`, or any other tar not opening with `toc.dat` | Extract it and give the directory holding `toc.dat`. |
| The `toc.dat` of a directory archive | Give the directory itself. |
| A file of a directory archive that is a symbolic link to one, or otherwise not a regular file | Put the file itself there. |
| An archive of another version | Dump it again with a `pg_dump` from 13 to 18. |
| A damaged table of contents | Nothing after it can be found. |

Large objects are accounted for and not read, as in a plain dump.

### Reading a dump over HTTP

`--source` takes a URL as readily as a path, on all three commands:

```sh
pgdt parse --source https://example.com/dumps/mydump.sql
pgdt info  --source https://example.com/dumps/mydump.sql
pgdt query --source https://example.com/dumps/mydump.sql --table public.widgets
```

Nothing is downloaded whole. pgdt asks the server for the byte ranges it
actually needs, so a `query` answered from a cache reads one block's worth of
bytes rather than the file. **The server has to support ranged requests**; one
that ignores `Range` and answers with the whole object is refused by name,
before any of it is fetched.

**The cache goes in the working directory.** With a local dump it sits beside
the file; a URL has no "beside", so the default is the URL's last path segment
plus `.pgdt`, in whatever directory you ran the command from —
`https://example.com/dumps/mydump.sql` becomes `./mydump.sql.pgdt`. `--cache
<path>` states somewhere else, and `--cache none` turns it off where the
command allows. A URL that names no object — a bare host, or a path ending in
`/` — is refused: there is no dump named there to read.

That default means two same-named dumps from **different hosts**, read in one
directory, share a cache file. If their sizes differ the second run refuses,
naming the URL it refused for; if they match, it reads the first one's map and
says under `diagnostics:` in its listing that the cache was written for a
dump fetched from somewhere else. `--strict-identity=location` turns that warning into a refusal, and
`--cache <path>` keeps them apart in the first place.

**No credentials are sent, ever.** A URL carrying `user:password@` is refused
rather than quietly stripped, so nobody is left believing a password went out.
For a private object, use a **presigned URL**: the signature rides in the query
string, which pgdt preserves on every request it makes and keeps nowhere else. The
cache records the URL without it, and what pgdt prints shows the URL ending `?…`,
so a command it suggests you re-run needs the whole URL put back.

`http://` and `https://` are the schemes read over the network. `file://` is
accepted too and means a path on this machine, so having learned that
`--source` takes URLs you are not then wrong about the local case. Every other
scheme is refused by name. If you have a local file whose first path segment
contains a colon, write it `./that:file` so it is read as a path.

**A compressed dump is read over HTTP too.** A URL whose bytes turn out to be
`.xz` — whatever it is named, recognition being by content here as everywhere —
is read block by block, fetching each block's compressed bytes and decoding
them locally. What that costs depends entirely on the cache. With one, a query
is a cache read, an identity check and one block's bytes. **Without one, the
first run walks the file's stream footers, and that is several round trips per
stream** — a footer, an index, a header and a padding probe each: a dump
compressed as thousands of small streams costs tens of thousands of requests
before any row is read. pgdt says so on stderr before it starts. A run
that writes a cache pays it once — keep that — and if you would rather not pay it
at all, fetch the file once and parse the local copy.

**A gzip dump over HTTP is read by its first pass**, as a local one is,
fetching the object once from start to end; with no footer to walk, nothing
is paid before the first row. By default one worker decompresses it and scans
it: state `--jobs` and that many share the work as they do a local file's, all
from the same one download. **A BGZF file over HTTP is read by a
first pass too, not walked**: the walk reads every part of the file, and the
scan would then fetch it all a second time. Its first pass takes its pallets
from its members' headers, so under a stated `--jobs` it decompresses in
parallel as well. Either way, keep the cache the run writes, and later runs
fetch only the pallets they read.

**A zstd or lz4 dump over HTTP is read by its first pass** too, one download, and
by one worker unless `--jobs` states more. A seekable zstd file is passed rather than read from its table,
for the reason a BGZF file is; where its table lists checksums, the run fetches
the table first, two small requests, and holds each frame to its checksum as
the pass ends it. A table that does not hold is said at `WARN` (`zstd seek
table set aside: …`), and the file read without it, its checksums unapplied.

**A network failure stops the run**, naming the URL and what went wrong. It is
not treated as an interruption, because nobody asked for it — but a `parse`
banks its progress to the cache as it goes, so re-running it continues from
where the last save left off rather than from byte 0.

**Ctrl-C is answered at once**, rather than at the end of the request in
flight: that request is dropped where it stands, and the run reports and exits
exactly as an interrupted local `parse` does.

**This is correctness, not speed.** A remote read uses one reader by default
and the same 1 MiB requests a local read uses, both of which were chosen
against local devices; a compressed one fetches each block's or parcel's
compressed extent whole. Nothing here is tuned for a network yet, and no more than
one download runs at a time over a zstd or lz4 dump's first pass, so more workers
finish it sooner only where one falls behind the network.

### `--strict-identity`: when a moved file should stop the run

Size is not the only thing pgdt knows about your dump — it also records the
file's modification time when it writes the cache. By default that time is
**advisory**: a dump that was copied to another machine, restored from backup
or simply `touch`ed still has the same bytes, and refusing to read it would be
refusing a file that is perfectly good. `parse` and `info` say so in their
listing and carry on; `query` says so on stderr, before any row, and carries
on.

`--strict-identity` turns that into a refusal, for a pipeline where the file
genuinely should not have moved. It takes a comma-separated selection, and the
flag on its own means `time,location`:

```sh
pgdt query --source mydump.sql --table public.widgets --strict-identity=time
```

- **`time`** binds the modification signal: a local file's modification time,
  of a directory archive its `toc.dat`'s and each table's file's,
  and for a URL the server's `Last-Modified` and its `ETag`: a strong tag
  decides it wherever both the cache and the server have one, then
  `Last-Modified`, and a weak tag (`W/"…"`, which promises equivalent content
  rather than the same bytes) only where neither side has a `Last-Modified`. A
  cache written against a different signal stops the run instead of reporting
  it — and so does a source that has none to offer at all, since the honest
  answer there is that it cannot give the guarantee you asked for. A weak tag
  can show a change and never confirm there was none, so tags that match where
  either is weak stop the run too, where without the flag they are not
  mentioned.
- **`location`** binds where a source was fetched from — the URL a remote cache
  records, without its query string, so one object under two presigned URLs is
  the same place. So are two objects only the query tells apart,
  `download.php?id=1` and `?id=2`: give each its own `--cache <path>`. A local
  file was not fetched from anywhere and records no origin, so two local runs
  always agree and this binds nothing there.
- **`advisory`** is the default, stated: nothing binds between runs and the
  check below stays on — the same as leaving the flag off.
- **`none`** binds nothing at all, and is the only way to turn off the check
  below.

`advisory` and `none` each stand alone, so naming either beside another term
is refused.

The flag asks the same question of all three commands, so `info` stops too
rather than reporting, and the refusal reads the same on each: the dump you
named, then the cache, what failed and what it compared — the two entity tags,
the two modification times (seconds and nanoseconds since the Unix epoch,
which `date -d @<seconds>` reads back), the signal one side lacks, or for
`location` the two origins — which is more than the diagnostic says. The dump's name leads it because
a cache's own is not always enough — over HTTP the cache is named after the
URL's last segment, so `mydump.pgdt` does not say which `mydump` asked for
it. It does need a source to ask about: cache-only
`info`, with no `--source`, is answering from the cache alone and there is no
identity there to bind, so the flag is refused as a usage error.

**A file that changes while pgdt is reading it stops the run**, and `none` is
the only thing that turns that off.
That is a different question from the one above: between runs, a moved file is
usually the same bytes in a new place, but *during* a run, bytes changing
underneath a read that has already returned some of them cannot produce a right
answer — the map or the rows would be mixed from two versions of the file. So
pgdt checks as it banks the cache, once more when the run finishes, and
whenever a read fails or bytes do not parse — a file cut short or rewritten is
often first met that way — and stops if the file moved, saying so rather than
reporting the short read or the bad row. **Over HTTP the server does the checking**, on every
request: each ranged GET names the version the run opened on — its `ETag`, or
its `Last-Modified` where it sent no tag or only a weak one (`W/"…"`, which a
server will not match a version against) — so an object rewritten mid-scan is
refused on the first read after it happens rather than at the next save. A
server that sends neither, or a weak tag alone, gives nothing to name, so no
check could see a change: such a run is refused before it reads the dump's
data — an uncached `.xz` file's seek table is fetched first — and
`--strict-identity=none` reads it anyway, with no in-flight check at all.
`info`, which reads none of the dump, is not refused.

```
$ pgdt parse --source https://example.org/mydump.sql
Error: https://example.org/mydump.sql: nothing can tell whether the dump changes while it is being read — the server states neither an entity tag nor a `Last-Modified`, so no read can be pinned to the version this run opened on — so the run was refused before reading it; read it anyway binding no identity signal (`--strict-identity=none`)
```

```
$ pgdt parse --source mydump.sql
Error: mydump.sql: the dump changed while it was being read — its stored size went from 4096 to 8192 byte(s) — so nothing more was saved and no cache was removed; re-run against a file nothing is rewriting, or read it anyway binding no identity signal (`--strict-identity=none`)
```

**Nothing more is saved and nothing is deleted.** The check says when the change
was noticed, never when it happened, so what the run read since its last save is
suspect and is not written down; the cache on disk, which this run may itself
have saved before the change was noticed, is left exactly as it is. Re-run once
the file has settled, or pass
`--strict-identity=none` to read on, warned of a change to a file on this
machine and not of one to a dump at a URL, which nothing then checks.

**Rows already printed are not taken back.** `pgdt query` writes rows as it
reads them, so a query that stops this way may have printed some rows read
from the changed file first; the non-zero exit status and the error are what
say the output cannot be trusted, and a pipeline should check them before
using any of it.

A dump replaced by *rename* — the usual way a pipeline publishes a new one — is
not this case: pgdt goes on reading the file it opened, finishes the run it
started, and the new file is picked up by the next one.

### `--chunk-size`: you almost certainly do not need it

`parse` and `query` read the dump in 1 MiB pieces. `--chunk-size <bytes>`,
which takes a binary unit as [`--memory`](#--jobs-and---memory-the-workers-and-the-allowance)
does (`4m`), changes that, and the reason to mention it at all is to say that the default
was chosen by measurement rather than by taste: over six sizes from 64 KiB to
16 MiB, on a SATA SSD, an NVMe drive and a RAM disk, 1 MiB was the fastest on
the NVMe — the only real device of the three whose speed a chunk size can
change at all — and neither size either side of it was an improvement. On the SATA SSD every size reads the same, the device being the
whole cost. On the RAM disk, which is not storage, 4 and 8 MiB read about the same as
1 MiB and 16 MiB is slower; that is the per-chunk work rather than anything a
disk does, and it is not what the default is chosen on.

Two things are worth knowing if you change it anyway. **Small is slower**:
64 KiB costs about 50% more CPU than 1 MiB, because the per-chunk work is paid
sixteen times as often. **Large costs memory**: read buffers are reused at
whatever size you ask for, and the pool holds four of them, or one a worker
where more read, or the read-buffer budget's worth, whichever is fewer. On a
plain dump that budget is one chunk a worker, so a serial `parse` keeps one
buffer of the size you asked for; a `query` pays for its batch beside it, so
its pool keeps up to four — a 16 MiB chunk is 64 MiB of resident memory on
top of whatever the scan already holds.

What it already holds does not grow with the *size* of the dump — a 3 GiB file
costs no more than a 2 MB one, to within a megabyte — but it does grow with
the number of tables in it, by roughly 10 KB each across a few thousand of
them, and by more each across the first few hundred. A dump of a few thousand
tables is tens of megabytes resident before any chunk size is chosen.

**An `.xz` source costs more than a plain one**, and by an amount the *file*
chooses as much as you: it decodes a whole compressed block at a time and keeps
as many of them as the budget affords, so a file of 24 MiB blocks adds about
34 MiB resident for every worker the budget allows — the block that worker is
decoding, the read buffer, and the decompressor's own working memory — over a
pool that keeps a block for every slot but the one being filled: three of them
at one worker, and one more for each worker past four. So the first worker on
such a file costs about 106 MiB, the next three about 34 each, and every one
after that about 58. That is what buys
reading the same block repeatedly for free; the block size is set when the file is compressed
(`xz --block-size=`), not when it is read. A file whose blocks leave the budget
no room for one such reader is read a different way — see `--memory` below.

**A parallel `query` may point you at this flag.** Where the memory budget
seats fewer sub-streams than `--jobs` asked for, the plan says a smaller read
chunk is what would seat more. That is true about seats and says nothing about
speed: `query` reads its sub-streams one after another once each has handed
over its first batch (see "`--jobs` and `--memory`"), so a smaller chunk buys a
larger count, the per-chunk cost above, and little measured gain. Raising `--memory` instead does not help there either — see
"`--jobs` and `--memory`".

The flag exists for a device unlike any of those three. If you have one and
find a size that beats 1 MiB on it, that is worth reporting.

### `--statistics-level`: what `parse` records for later queries

`parse` records every table at one of two levels. **The metadata level** is
where the table's data lies and how many rows it holds, and nothing drawn from
those rows. **The data level**, the default, is what queries use: the shapes of
the table's array values — how many dimensions each array column's values
have, which its declared type cannot say — and **statistics**. A table at the
metadata level can still be queried: `query` reads its rows once more first,
every time, to learn those shapes, holds what it learned for that query alone
and writes nothing, printing one line to stderr as it starts —

```
2026-07-23T15:10:02.114820317Z  INFO table mapped at the metadata level: reading its rows again for this query's census table="public.orders" blocks=1
```

— and the DataFusion provider does not list it, naming the `parse` that would
record it at the data level. `--schema-mode strings` reads neither, so it
reads a metadata-level table as it reads any other. `info` says which level
each table's data was recorded at, on a `level:` line under it.

At the data level `parse` gathers statistics: for every stretch of each
table's data — a **row group**, one mebibyte of it, doubled for a table whose
data would take more than 4,096 groups until it takes no more, doubled
again for a table whose rows are wide, and halved for one too dense for a
stated maximum (both below) — the number of
rows, each column's number of NULLs, and, where pgdt compares a column's values
exactly, its least and greatest value and its distinct values (up to 64, none
longer than 256 bytes; past either, that group records no distinct values for
the column). A text column keeps its least and greatest value by bytes whatever
its collation; `query` reads them only under `C` or `POSIX`, the column's or the
one the dump records for its database, and in no encoding it records that orders
otherwise than UTF-8, where bytes are the server's order, and a DataFusion query,
which compares text by bytes, reads them under any. A DataFusion query compares every column as the value it
receives, which for some types is not PostgreSQL's order — an enum by its
label's text, a bare `numeric` or an `inet` by its text, an `interval` by
months, then days, then time — so those columns keep a second least and
greatest value in that order; and a column `query` keeps none for — `jsonb` or a
`character(n)` where the server's order is not by bytes, a type pgdt does not order —
keeps one by bytes,
which only a DataFusion query reads.
They are stored in the cache beside the rest of the index; `info --detail`
sums them per table and column, and `info --json --detail` exports every group's (below), and
`query` reads them to skip what its filter rules out (below).

**A row group is Parquet's row group, used the same way**: a stretch of a
table's rows, across every column, whose statistics let a query skip it. Four
things differ.

- **It indexes the dump rather than holding data.** The rows stay in the dump
  as `pg_dump` wrote them and pgdt never rewrites it; a group is a range of its
  bytes, and its statistics live in the cache beside the rest of the index.
- **It is bounded by bytes, not rows.** A row belongs to the group its first
  byte lies in, so a group a long row spans from end to end holds no row at
  all, which a Parquet row group never does.
- **Its size can change after the fact.** A Parquet file's row groups are fixed
  when it is written; here a `parse` stating another size, minimum or maximum
  re-reads the table and replaces its groups (below).
- **It is much finer by default.** A mebibyte of text is nearer a Parquet
  page than a Parquet writer's usual row group of about a million rows —
  though a page holds one column, and a group every column of its rows.

Gathering reads every value of every column, so it costs a `parse` time, memory
and cache space that grow with the dump; the workers `--jobs` asks for gather
as they read, and record exactly what one worker would — bar a block several
of them read at once, whose statistics they can together run out of the
allowance for where one would not, so that it declines (below). The metadata
level reads no value at all — but under `--postgres-invalid-values strict`,
which reads every one — and scans as fast as the file allows:

```sh
pgdt parse --source big.sql --statistics-level metadata                  # nothing drawn from the rows
pgdt parse --source big.sql --statistics-level metadata,public.orders=data
pgdt parse --source big.sql --statistics-level data,public.items.blob=metadata
pgdt parse --source big.sql --row-group-size 65536                       # finer groups
pgdt parse --source big.sql --row-group-min-rows 4096                    # fewer, fuller groups
pgdt parse --source big.sql --row-group-max-rows 4096                    # more, emptier groups
```

The value is a level for every table, then comma-separated overrides, each a
table (`schema.table`, or a bare `table` matching any schema) or a single
column (`schema.table.column`) and its own level. The second line records
every table at the metadata level but `public.orders`; the third records every
table at the data level, `public.items` gathering statistics on every column
but `blob`. **The most specific entry naming a column decides its level** — a
column entry, then a qualified table, then a bare one, then the first entry —
so `metadata,public.items=data,public.items.blob=metadata` says the same as the
third line, and a table any of whose columns is at the data level has its
array shapes recorded. One table or column named twice is refused. A name is
split at its dots, so a quoted identifier containing one cannot be named.
`--row-group-size` states the bytes of data each group covers, a power of
two kept exactly however long the table: a smaller group records more finely
where values lie and costs memory and cache space in proportion.

**A table of wide rows gets fewer groups.** A group costs the same memory
whether it holds one row or thousands, so once a table's data is read, its
groups double until at most half of them fall short of
`--row-group-min-rows` rows, 1,024 by default, or the table is one group. Rows
up to about 1 KiB wide keep the mebibyte; a table averaging 4 KiB a row ends
at 4 MiB a group. `--row-group-min-rows 0` doubles nothing; a larger minimum
keeps fewer, fuller groups, which a query skips less precisely.

**`--row-group-max-rows` asks for the other side of that trade**, and there is
no default: state it and no group size is chosen that would put more than that
many rows in the 90th-percentile group, so fewer than a tenth of a table's
groups hold more. It wins wherever it and `--row-group-min-rows` cannot both be met,
and it lifts the 4,096-group ceiling as well — you asked for the groups, so
nothing quietly takes them away, and a table dense enough to need many of them
costs the memory and the cache space they take. A table too dense to meet it at
a mebibyte a group is read **again**, once the rest of the file is scanned, at
the finer size its own groups predict; if its rows cluster so that even that
misses, the run keeps what that read gave rather than reading it once more, and
every run under that maximum says so on stderr:

```
2026-07-23T15:10:09.570016894Z  INFO row groups still hold more rows than the stated maximum table="events" group_size=262144 max_rows=3000
```

A stated `--row-group-size` is exact, so it is refused beside
`--row-group-min-rows` and `--row-group-max-rows`, a maximum below the
minimum in force is refused, and none of the three is accepted where every
table is at the metadata level. No statistics flag combines with
`--preamble-only`, which reads no row.

**Asking for statistics the cache lacks re-reads what lacks them.** Once the
rest of the file is scanned, `parse` re-reads each table's data an earlier run
mapped without the statistics this one asks for — at the metadata level,
recording its array shapes as well, without the least and greatest values this
build keeps for a column, at a group size other than a
`--row-group-size` stated now, or under bounds other than a
`--row-group-min-rows` or `--row-group-max-rows` stated now — one `COPY`
block at a time, banking them as it goes, so an interrupted re-read continues
where it stopped. A block this run scanned is re-read too where it is too
dense for a stated maximum (above), that being the one thing a single read
cannot deliver. A block an earlier run gathered under other bounds can be read
twice in one run for that reason: first at a mebibyte a group, as a table is
gathered cold, then at the finer size that read's groups predict. A re-read keeps every column the block already had, and a
group size and bounds left unstated keep the size a block was gathered at, so
a flagless `parse` over a cache gathered at 65536 re-reads nothing. **Nothing
recorded is ever dropped**: a `parse` at the metadata level over a cache holding
the data level leaves it there. It prints
its count to stderr:

```
2026-07-23T15:10:02.114820317Z  INFO statistics back-fill started blocks=12
2026-07-23T15:10:09.570016894Z  INFO statistics back-fill complete blocks=12
```

**`parse` says how much memory the statistics held**, in one line on stderr
as it finishes, whether it gathered them, re-read them or only loaded them from
the cache:

```
2026-07-23T15:10:09.570412108Z  INFO statistics held bytes=121335995 peak_bytes=407126070 retained_peak_bytes=121335995 loaded_peak_bytes=126535120 gathering_peak_bytes=121346806 pieces_peak_bytes=0 interned_peak_bytes=160449920
```

`bytes=` is what the statistics held when `parse` finished and `peak_bytes=`
the most they held at once, counted as the sizes pgdt asked the allocator for
— the statistics alone, not everything the process holds. The rest are the
parts of it, each giving its own peak, reached at its own moment, so they do not
add up to `peak_bytes=`:

- `retained_peak_bytes=` — statistics gathered by this run, kept until it
  exits;
- `loaded_peak_bytes=` — statistics read from the cache;
- `gathering_peak_bytes=` — a table's statistics while its data is still being
  read;
- `pieces_peak_bytes=` — what the workers `--jobs` asks for gather from their
  stretches of a table before those are joined into the table's;
- `interned_peak_bytes=` — a second copy of each distinct value, kept while a
  table is read and let go when its data ends.

A `parse` with no statistics to hold — at the metadata level over a cache
holding none — prints no such line, and `query` never prints one.

**A block whose statistics will not fit the memory you allowed is skipped, not
gathered badly, and pgdt says which.** What the statistics of one run may hold
is what the allowance leaves once the workers and the margin left free are
paid for ("`--jobs` and `--memory`" below), and the line naming it is on the
`resolved the arrangement` line as `statistics_bytes=`. A `COPY` block that
would pass it drops what it had gathered and gathers no more; the scan finishes
normally and stderr carries one line for the block. Nothing else declines
*because of* that block — but the allowance is filled cumulatively and nothing
releases what earlier blocks kept, so on a dump long enough to fill it every
block after that point declines too, and the statistics you get are a prefix of
the file rather than a sample of it:

```
2026-07-23T15:10:09.570412108Z  INFO statistics declined: this block's do not fit the statistics allowance, and a larger one is what re-reads it table=public.wide header_offset=4823 declined_under_bytes=89128960 allowance_bytes=89128960
```

**Nothing is killed for want of statistics**, and the remedy is memory: a table
of a thousand text columns will never gather under a small container however it
is tuned, so raise `--memory` (or give the container more) until
`statistics_bytes=` is larger, and parse again.

**The cache records that it declined, and the number it declined under.** A
later `parse` whose `statistics_bytes=` is the same or smaller leaves the block alone
and prints that line again rather than re-reading 300 GB to decline a second time;
one that has more re-reads it. `--row-group-min-rows` does not help here, and a
larger `--row-group-size`, making fewer groups to hold, helps only a block no
`parse` has declined under that number: how fine the groups are is your
choice and is never quietly changed to fit memory, because a cache must not
depend on the container that happened to write it.

A file rewritten in place at the same size since it was scanned is refused
here, with a message naming the dump, the block and the cache file, if a
re-read table's data no longer ends where the cache says it does: delete that
cache and parse again.

**`query` skips every group its statistics rule out.** Given a `--filter` or
`--where`, a group whose statistics prove no row in it satisfies it is never
read, and stderr
says how much was skipped:

```
note: row-group statistics rule out 11 of 12 group(s), so 45092 of the 48592 byte(s) of rows this table holds are not read
```

**Data sorted on a column the filter bounds is read no further than the
bound.** Where the statistics record that a table's data holds a column in
ascending order, and the filter requires `<` or `<=` of it — alone, or joined
to other terms by `AND` — reading stops at the first row past the bound, since
no later row can satisfy it; descending order stops `>` and `>=` the same way,
and a block holding one value stops any of the four.
A stop is found only as rows are read, so where one ended reading early stderr
says so after the rows, in bytes that add to the skipped groups':

```
note: reading stopped early in 1 block(s) sorted past the filter's bound, so a further 375 byte(s) of rows are not read
```

A stop that never came before a table's last row saved nothing, and prints
nothing.

The rows are the ones `query --statistics none` prints, which reads every row.
Two things are not the same: a value that fails to decode is reported only
where its row is read, so one in a skipped group or past a stopping row can go
unreported until `--statistics none` reads it; and the statistics are trusted as the rest of the
cache is, by the file's size, so a file rewritten in place at the same size
has stretches skipped by what they held before, and may lose rows it holds now
— delete the cache and parse again.

### `--jobs` and `--memory`: the workers and the allowance

`parse` and `query` take two more numbers: how many workers to ask for, and how
much memory the process may hold.

**`--memory <bytes>` is how much memory pgdt may hold resident — the number you
would give the container. Left unstated, pgdt reads the memory limit it is
actually running under.** It takes a binary unit after the number — `512m`,
`4g` and `1.5g` are 512 MiB, 4 GiB and 1.5 GiB, as are `512MiB` and `4GB` —
and a bare number is bytes. A number you type replaces what was discovered and is
carved up in exactly the same way, so the two are one setting reached two ways:

- **384 MiB comes off the top** for everything a buffer budget does not cover:
  threads, the allocator's own arenas, the program itself. What is left is
  the most the read buffers may spend; what the worker count settled below
  spends of it is the **read-buffer budget**, and that is the number every
  message below and every `memory_bytes=` on stderr names.
- **The worker count is then held so that a fifth of the whole allowance, plus
  a further 256 MiB and the 320 MiB set aside for what the allocator keeps of
  what pgdt frees (below), is predicted to stay unspent**, because what kills
  a container is one run's peak. That 320 MiB also comes off what one reader
  may hold of a long line. Any pass holds a row longer than a read chunk and
  no longer than two while it reads it, and a longer one only where it reads
  the value that makes it long, so under an allowance short of the 384 MiB,
  the 320 MiB and one reader's worth together, a dump holding such a row is
  refused there rather than read slowly.
- **pgdt takes inside that what the *file* asks for**, not the whole of it —
  one reader's worth for each worker it would run.
- **The statistics a cache already holds are counted before the workers**: a
  `parse` over a cache with statistics in it pays for them out of the same
  share, so a large cache means fewer workers — and where the count
  cannot fall, one you stated, a single worker or a plain dump at a URL, a
  smaller read-buffer budget.
  A `query` pays for all of them only while it maps what the cache does not
  yet reach: the rows it then reads are sized around the statistics of the
  table it reads alone.
- **What is left under that margin is what a gathering `parse`'s statistics
  may hold**, the cache's own included, and a block whose statistics will not fit
  it is skipped rather than gathered — see "`--statistics-level`: what `parse`
  records for later queries" above. It is the `statistics_bytes=` on the `resolved the arrangement` line.

So `--memory 1073741824` in a 1 GiB container asks for exactly what that
container already told pgdt, and the read-buffer budget that follows is
about 243 MiB at most: 640 MiB is left after the reserve, and the margin and
the allocator's 320 MiB leave less than that. A stated allowance is not a
promise of extra room: it is the same carve, which is what makes it a number
an operator can size a container from.

**A run refused for memory says what would read it.** A line, or the rows an
`INSERT` run's statements write, that one reader cannot hold under the
allowance stops the run — a `query` before it reads a byte, a `parse` where it
reaches them — naming where they start, the statements by their table: a dump
written with `pg_dump --inserts` needs more memory than its `COPY` form, every
reader of a run holding the rows a line writes. So does a compressed file one
reader cannot decode: the decompressor's working memory, which the file's own
header sizes and no smaller budget shrinks, comes off what one reader may hold
first, and a file whose decode does not fit is refused before any of it is
scanned.
The message ends in the least
allowance that reads it, rounded up, every other holding as it was: the
`--memory` to state where you stated one, and otherwise the memory limit, or the
memory available on the machine, that it would take.

The read-buffer budget holds a plain file's readers to a read chunk each, which
seldom lowers a count. Where it bites is compressed input — an `.xz`
file, or a gzip, lz4 or zstd file once its index is built, a parcel of whose text
is what a block is here; a gzip file's first pass is charged its own way (above, "gzip files:
the first pass builds the index"). A compressed file is
normally read a whole block at a
time, which is what makes reading the same block twice free — but that needs
room for **four** of its largest blocks at one worker: the one that worker is decoding, which
is the one it then keeps, and three more, because the pool keeps four slots, or
one per worker where you allow more. The decompressor's own working memory goes beside
them — mostly the dictionary size the file's own header declares, which is
about 9 MB all told for an ordinarily compressed file. A file whose blocks do
not leave room for all of that is read
through the streaming decoder instead, or refused where the allowance does not
hold even that (below). That is still correct and still complete; what
it costs is that reading *backwards* means decoding forward from the start of
the block again, which `query` does routinely and `parse` does twice, after the
opening schema and at the end of a scan, to collect the schema text it saves. A run that stops partway into a
block — a `query` whose table ends there — also decodes the rest of that block
before it finishes, because the block's integrity check covers all of it: a
damaged block fails the run with a non-zero exit, even where the rows read out
of it are already printed.

Whether that happens is a question about *your* allowance rather than about the
file alone: a 24 MiB-block file needs about 106 MiB of read buffers, and one
written by `xz -9 -T0` — whose threaded blocks are about 192 MiB, beside a
64 MiB dictionary — needs about 834 MiB, each on top of the reserve.
**`query` tells you when the budget is short**, once, on stderr, naming the
file's largest block beside the budget that declined it — and where that budget
came from, the stated allowance included, since the budget is never the number
you typed. A file `info` warns of for having few places to start a read at gets
that warning alone:

```
warning: this .xz source has 5700 block(s) to seek by, but its largest block is 134217728 byte(s) and a memory budget of 255013664 byte(s) leaves no room for one reader of it — so it is read through the streaming decoder and every backward read decodes forward from its block's start; raise the memory budget to 547391264 byte(s) or more to read it a block at a time — the budget in force is 255013664 (discovered: /sys/fs/cgroup/memory.max states a limit of 1073741824 byte(s))
```

If you have the memory, `--memory 1610612736` buys back reading it a block at a time:
1.5 GiB leaves about 653 MiB of read buffers once the margin is left (below),
which clears the 547391264 the message asks for. That is the whole of it: the allowance is a separate number from `--jobs`,
so raising it works at any worker count and you do not have to ask for a second
worker to make it count. If you do not have the memory, nothing is wrong —
the file reads fine, just with more decoding on backward reads, down to the
allowance that cannot hold one reader's decoding, which is refused (below).

**Where the default comes from, when you state nothing.** pgdt reads the
cgroup limit a container or a systemd unit sets, taking the smallest that
binds, including limits set above you that your own cgroup does not show, and
carves it exactly as above. So a container given 1 GiB has about 243 MiB to
read inside, one given 3 GiB about 1.84 GiB, and one given 720 MiB or less
nothing at all, without you restating on the command line what you already
told the orchestrator.

**That number is a ceiling, not the budget.** What pgdt takes inside it is what
the *file* asks for — one reader's worth for each worker it would run, which is
about 1.3 GiB for a 24 MiB-block `.xz` on a 24-core host, so that file in the
3 GiB container reads at about 1.3 GiB and not at 1.84. **A plain dump asks
for one read chunk a worker**, so its `parse` holds 1 MiB a worker at the
default `--chunk-size`; a `query` over it asks beside that for the batch each
worker holds, up to 64 MiB of the dump each, and narrows those batches where
the ceiling cannot hold them whole (below, "`--jobs` and `--memory`"). And where the
ceiling affords fewer readers than the file
would have run, **the worker count comes down with the budget** instead of being
asked for and left undelivered: the same compressed file in a 1 GiB container
has a ceiling of about 243 MiB, which affords the 208 four block-decoding
readers want and not the 266 five of them do, so it reads a block at a time
with four workers and a budget of 208 MiB — and the run says as much before it
starts (below, "Status on stderr").

**The fifth left free is a second thing the worker count answers to.** pgdt
takes the largest worker count whose predicted total — the readers' own
buffers, plus 256 MiB for everything a scan holds outside them, plus the
320 MiB set aside for what the allocator keeps of what pgdt frees, plus the
statistics the cache holds — still fits in four fifths of the allowance, and reads with that many. The
256 MiB is an estimate rather than a limit pgdt enforces, and a 128 MiB-block
`.xz` read by four or five workers holds more than that outside its buffers,
so it can leave well under a fifth free. In a 1 GiB container a
24 MiB-block `.xz` reads with four readers rather than the eleven the 640 MiB
left after the reserve would buy. **The fifth is the tighter of the two at
every allowance**, the allocator's 320 MiB beside it taking it below what the
384 MiB off the top leaves, and it is what stops a wider machine reading the
same allocation with more readers and less room. It never costs you the last reader: one worker runs at any allowance,
however small, short of the one compressed input is refused at (below), and the budget reported is never more than that many workers
would hold — though where the ceiling cannot hold even one reader of
its largest parcel, the file is read through the streaming decoder and holds far less than
the budget reported. If you would rather have the readers than the headroom,
state a larger `--memory`: the headroom is a share of whatever number is in
force, so raising the number raises both.

Two things follow, and both are deliberate. **A very small allowance gets a
very small budget rather than a floor**: at 384 MiB or less there is nothing
left after the reserve, and pgdt reads plain input a chunk at a time, which is
correct and slower, short of a row longer than a read chunk (above). `parse` and `query` say so on
stderr when it happens, naming the budget in force beside what one reader of
that file holds and what would lift it, so a slow run inside a tight container is never silent about
why it is slow. Compressed input it refuses there instead, naming the allowance
that reads it: its decompressor's working memory is what one reader cannot do
without, and nothing is left for it until the allowance clears what is set
aside for the allocator too (above), and more the larger the file's blocks. And **where no limit is set at all**, pgdt does not size itself
from the machine's RAM: it takes what the file asks for exactly as above, held
under half of what the machine reports as available — half rather than all
because that figure is an estimate two processes reading at once would each see
the whole of. There is no fifth held back there, so a cache's statistics do not
lower the workers either. On a host where even that figure cannot be read, what
the file asks for is held under the 64 MiB default instead.

If that is more than you want a flagless run to take, state `--memory`; a
number you type wins over anything discovered, in both directions.

**`--jobs <n>` is how many workers pgdt may ask for. Left unstated, the file
decides.** A plain (uncompressed) dump's `parse` starts on one worker and
reads wider only where reading wider is measurably faster, up to the CPUs this
process was given; `query` reads its rows back serially. On a dump of `COPY`
blocks one worker is all a disk leaves room for: it parses one faster than
any disk we have measured delivers its bytes. From a RAM disk or a page cache
the file is already sitting in, where the disk is not the cost, two workers
read it about half as fast again as one and four about twice as fast, and more
add nothing to it. **A dump
taken with `pg_dump --inserts` is the exception**: its `INSERT` runs cost many
times a `COPY` block's CPU per byte, so one worker falls short of a fast disk.
Off the SATA SSD and the NVMe drive we have measured, four workers read such a
dump well over one and a half times as fast as one, and from a RAM disk
eight read it about six times as fast; off a hard disk one worker already reads
at the disk's speed and four are slower. Left unstated, `parse` finds which
of these it is reading from by trying, and says what it found (below, at `scan
arrangement`). An `.xz` dump on disk takes the CPUs this process was
given — the machine's cores, or fewer where a container quota says so, since
decompression is the part of the work that more cores finish sooner: two
workers `parse` such a dump well over one and a half times as
fast as one, whether taken with `--inserts` or not — and fewer
still where the file itself has fewer blocks than that:
pgdt splits a compressed file at its block boundaries, so a file with six
blocks reads with at most six workers however wide the machine — and with
fewer on a machine narrower than that, the count being the smaller of the two.
That is what `parse` gains: a typed `query` reads a compressed dump's rows back
no faster with more workers than with one, and a plain one about a tenth
faster. A gzip, zstd or lz4 dump on disk takes its CPUs too once its index is
built. Its first pass, where that gathers statistics or checks rows, takes no more of them
than its length can keep busy: a worker for each MiB the file is stored in and one beside
them, or one in all for a file of 1 MiB or less. That counts rows compressed up to 24
times, as nearly every table's are; a short file of rows more repetitive than that is read
faster under a stated `--jobs`. A first
pass that only maps takes no more than one worker for each physical core over gzip
(above, "gzip files: the first pass builds the index"), and one over zstd or lz4 (above,
"zstd and lz4 files"). A compressed dump read over HTTP takes one worker unless you state
more. **How many of those workers actually read is then bounded by
`--memory`**: one reader of an ordinary 24 MiB-block file wants about
106 MiB once the pool's four slots are counted, so a read-buffer budget of
64 MiB delivers one worker whatever `--jobs` says, reading through the
streaming decoder. Left unstated the budget is chosen to afford the count, and
where the allocation cannot afford it the count itself is lowered to what can
be paid for. **An allowance you state lowers a count the file recommended in
exactly the same way** — `--memory 838860800` on that dump leaves 64 MiB of
read buffers and reports one worker, not twenty-four, because one is what it
will get. Whatever the file would choose, a
`--jobs` you type wins outright, in both directions: `--jobs 1` reads a
compressed dump serially, `--jobs 8` splits a plain one, and neither is lowered
by any budget — how many of those workers really read is then decided from the
budget, as it always was.

It states what is asked for rather than what you get: some input shapes admit no
parallelism at all whatever you set, and a plain file gets no more workers than
its read buffers pay for. Both are below. The `scan started` line says the
count that was resolved (below, "Status on stderr"), which is where to look if
you want to know what a flagless run chose — and where the budget or the file
then delivers fewer readers than that, a `scan arrangement` line beneath it
says so and says what would buy them back. The ceiling on a plain file, below,
is one of those, and says `bound_by="budget"`. A plain file's `parse` with no
`--jobs` says on that line how wide it may read, and on its `scan complete`
how wide it settled.

**In a small container, a compressed dump's first `parse` with no `--jobs` may keep no
statistics for a table.** Its workers are paid for before statistics are
(`resolved the arrangement` names both, as `memory_bytes=` and `statistics_bytes=`), and
where the allowance cannot pay for as many as the dump asks for, the workers it
does pay for leave statistics little. A table whose statistics do not fit is still mapped,
and stderr names it. `--jobs 4` leaves them more, at about the same speed for a zstd or lz4 dump or a
custom archive, whose decompressing one worker does; `--jobs 1` leaves them the most. A
larger `--memory`, past what those workers cost, leaves them room too.

For `query` it cuts the row reading up: the parts of the file holding the rows
you asked for are split into at most this many pieces and printed back in the
file's own order — so the rows and their order are the same at every setting,
and only the reading changes. **A failure is the same at every setting too**:
if two rows in the file cannot be read, the one that comes first is the one you
are told about, whichever reader happened to reach its row first, so re-running
to confirm a failure names the same row again. **What it buys today is
little**: to keep the file's order while holding at most one batch from each
piece, `query` reads the pieces one after another once each has handed over
its first batch, so the extra workers read only those first batches at the same
time, on a plain file or a compressed one.

> **A query's read-buffer budget covers two costs on a plain file and one on
> a compressed one.** Every piece costs what its worker holds to read. On a
> plain file it also holds its in-flight batch until that batch is handed
> over — up to 64 MiB worth, the size `query` batches to when nothing is in its
> way — so the number of pieces you get is that budget divided by *that sum*.
> **The batch is what gives way, not the piece count**: the budget is sized for
> the pieces at a batch of one read buffer each and then grows toward whole
> 64 MiB batches as far as the allowance leaves room, so where it is short,
> `query` shrinks the batches until the pieces you asked for fit, down to that
> floor of one read buffer, and says on stderr how big the batches ended up and
> how many pieces that bought. More pieces therefore cost batch size rather
> than being refused, and `--memory` is what buys the batch size back. On an `.xz` file read a block at a time
> no second cost is charged: the batch is counted as holding its rows inside the
> block its worker already decoded, so the pieces are bounded by what one reader
> holds — a block, a read buffer and the decompressor's own working memory, over
> the pool's four slots. That is about 106 MiB for the first piece on a
> file of 24 MiB blocks and 34 to 58 for each one after it, so a 64 MiB budget
> affords none of them there — the file is read through the streaming decoder
> instead — and `--memory` is what buys them back. A batch whose rows
> run across several decoded blocks keeps every one of them alive until it is
> handed over, and that is not counted, so a parallel `query` of a compressed
> file can hold more than that budget names. `parse` carries no batch cost on
> either shape — it builds none — so its `--jobs` is bound by the decode cost
> as described above. When `--jobs` asks for more pieces than the budget
> affords, `query` says so on stderr, naming the terms it was charged and the
> budget that declined them, so you know which number to raise.

For `parse` it cuts the *inside* of a `COPY` block up. Once pgdt has read a
block's `COPY … FROM stdin;` header it knows everything until the block's end
marker is rows, so it hands that stretch out to this many readers at once and
folds their answers back into the one result — the same block list, the same
row counts, the same cache, whatever you set.

**Raise it for a dump of a few large tables; leave it at `--jobs 1` for a dump
of many small ones.** pgdt cannot know where a block ends until it finds the
end marker, so it starts each block with one reader and adds one more as each
stretch it hands out turns out to hold no end. A large block is soon shared by
all of them. A block that ends in its first stretch, a few megabytes of a plain
file, is read by one reader whatever you set, and a little past its end; that
little is thrown away. So a dump of small tables gains nothing from `--jobs`
above 1 and reads up to about twice as much from the disk, or three times where
most tables are just over the read size, 1 MiB. **Where the small tables were
written as `INSERT`s it can be slower**, reading a megabyte or two again for each
table whose statements run past the end of the read they began in. The answer is identical either way; only the time
differs. There is no line warning you about this, so if a scan of a small-table
dump is slower than you expected, try `--jobs 1`.

It also bounds how many decoded `.xz` blocks are kept at once — four, or one
per worker you allowed where that is more, if the read-buffer budget leaves
room for them. So on a compressed
file `--jobs` and `--memory` are worth raising together: more workers
with no room to hold what they decode buys less than either number suggests.

> **On an `.xz` file, expect a parallel scan to hold more than the
> read-buffer budget names.** The budget charges every reader the block it
> holds and the pool's other slots besides — three of them at up to four
> workers, and one short of the worker count above that — so what a scan holds beyond the
> budget is first the part no byte budget covers at all:
> threads, decoder state kept outside the pools, and the allocator's own
> retention, which the callout below is about. **Asking for more workers than
> the budget affords adds a second part**: the pool keeps a block for each
> worker you asked for, not only for the ones that read, and that part grows
> with the budget — at `--jobs 24` a compressed scan holds about what a
> 128 MiB budget names and a few hundred megabytes more than a 512 MiB one. The number
> to raise when a compressed scan is short of memory is still
> `--memory`, since it is what decides how many readers there are;
> raising `--jobs` past what it affords adds workers pgdt will not use, and
> blocks it will keep for them.

> **Under a container memory limit, leave room for the allocator as well.**
> pgdt's allocator, mimalloc, keeps memory for each thread that allocates and
> holds on to some of what is freed for a while rather than returning it at
> once — 100 ms by default in pgdt, a tenth of mimalloc's own default, which
> `MIMALLOC_PURGE_DELAY=<milliseconds>` overrides and `pgdt --version` names
> as `(purge delay: … ms)`. What the default delay keeps is set aside under
> `--memory`, 320 MiB whatever the delay; a longer delay holds more than that,
> and a run reading long values can then outgrow a container sized at
> `--memory`; a shorter one costs a little time. An `.xz`
> file's decoder allocates through the C library instead, which
> on glibc gives each such thread an arena of its own and keeps it. pgdt runs
> a thread for each piece of work it has in flight, so raising `--jobs` raises
> both. So size a cgroup at what `--memory` names rather than at the
> read-buffer budget: the reserve and the fifth are exactly what the difference
> between the two is for, and they are taken from a stated allowance and a
> discovered limit alike. Where `--jobs` asks for more workers than the budget
> affords, the pool keeps a block for each of them (above), which is the one
> term that margin was not sized against. `MALLOC_ARENA_MAX` bounds glibc's
> arena count, and so only the decoder's share; capped at 2 under pgdt's own
> allocator it gave back a few megabytes at most, and it is no substitute
> for sizing the cgroup above the budget.
> Restricting the container's CPUs is a partial substitute at best:
> it lowers the count an `.xz` file picks when you state no `--jobs`, because
> that count is read from the CPU quota — but it does nothing to a `--jobs` you
> typed, and per-thread memory does not fall away in proportion to the thread count
> in any case.

**One shape will never get parallelism, whatever you set**: an `.xz` file with
a single block has no seam to split at — the warning above says so when you hit
it. A table's data in an archive, compressed or in a `--format=custom` one, is split at any
of its places from its second read on, and compressed data on its first too where a
`parse` gathers statistics or checks rows at `--jobs 3` or more ("Archives:
`--format=custom`, `directory` and `tar`", above).

An `INSERT` run — a dump taken with `pg_dump --inserts` — is split at whatever
count is in force, as a `COPY` block's rows are: on a plain file with no
`--jobs`, as wide as `parse` finds pays, its `COPY` blocks and its runs each
settling at their own width. It is not split from its first byte: `parse`
reads the run alone until one of its statements has shown the layout its rows
are written in, then hands the rest out a few pieces at a time, each started at
the first line past its cut that opens a statement or a row, and a piece that
started on a line that only looked like one is read again on its own. The
answer is the same at every setting. `parse` splits a run in an archive as it
splits that archive's `COPY` data, and reads one again, for statistics or a
check, with one worker. `query` cuts a run
only at the rows its cache records a later read can start at (the `checkpoints`
`info --detail` prints, below).

A gzip file's first pass is one more until it ends, where nothing is gathered or
checked: its scan is then one reader whatever you set, and only its
decompression runs on the workers (above, "gzip files: the first pass builds the
index"); a zstd or lz4 file is
decompressed by one worker, its reader or one beside it (above, "zstd and lz4 files"). Once the
index is built the file is split like any compressed one.

A plain (uncompressed) file *is* split, each worker charged the one read
chunk it holds, so its read buffers are what the workers asked for hold, as
far as the allowance in force pays for them — 1 MiB a worker at the default
`--chunk-size`, which any allowance but a very small one affords at every
count; where it does not, a `scan arrangement` line says so. A `query`'s
workers each hold a batch besides, so it reaches its ceiling sooner, and says
so too. What the workers buy depends on what the file holds and where it is
read from (above): a dump of `COPY` blocks keeps up with the disk on one, and
an `--inserts` dump read off solid-state storage gains from several.

### Status on stderr

`parse`, `info` and `query` all write a line to stderr the moment there is
something worth watching a long run for: an `.xz` file's seek-table walk, a
gzip, zstd or lz4 file's first pass, a BGZF file's member walk or a seekable
zstd file's seek-table read, and each of the two passes a `parse` (or a `query`'s mapping pass) makes over the
file — a bounded prepass that reads only far enough to find the header
metadata, then the real scan. Every line opens with an RFC3339 timestamp, so
it lines up with anything else read off the same clock — a `dmesg` entry, a
cgroup sample, an orchestrator's own log:

```
$ pgdt parse --source koji.dump.xz
2026-07-23T14:02:11.104297118Z  INFO no memory limit found: nothing is enforcing one on this process jobs_flag=(not stated) memory_flag=(not stated)
2026-07-23T14:02:11.104382771Z  INFO seek table build started path=koji.dump.xz
2026-07-23T14:05:26.881940552Z  INFO seek table build complete path=koji.dump.xz streams=31150 blocks=31150
2026-07-23T14:05:26.881975330Z  INFO resolved the arrangement jobs=24 (recommended by the source) memory_bytes=1436330752 (no limit found: what this source asks for) statistics_bytes=25086334992 (half of what the machine reports available)
2026-07-23T14:05:26.882015206Z  INFO preamble scan started bytes=784019857152 chunk_size=1048576 jobs=24 memory_bytes=1436330752
2026-07-23T14:05:26.891402337Z  INFO preamble scan complete bytes=1048576 reached_eof=false
2026-07-23T14:05:26.891455118Z  INFO scan started bytes=784019857152 resumed_from=98304 chunk_size=1048576 jobs=24 memory_bytes=1436330752
2026-07-23T14:18:15.850945113Z  INFO scan complete bytes=784019857152 reached_eof=true
```

**The two passes are named apart deliberately.** `preamble scan` is the
bounded prepass that stops at the first table's data — it is what
`--preamble-only` runs on its own, and what an ordinary `parse` or `query`
runs first whenever the header metadata is not already cached. `scan` is the
real read, the one that can run for an hour. A single uninterrupted `parse`
prints both, in that order: seeing `preamble scan complete` immediately
followed by a `scan started` naming a nonzero `resumed_from` is not a resume —
it is the ordinary shape of a cold run, the second pass picking up where the
first left off. A **genuine** resume looks different: the header metadata is
already in the cache, so the preamble pass does not run at all, and the log
opens straight on `scan started` naming the byte the interrupted run reached.

The seek-table lines only appear on a fresh `.xz` file — the walk they report
is what a cache's persisted table exists to skip (above, "`.xz` files are read
directly"). A gzip, zstd or lz4 file's `first pass` lines, a BGZF file's `BGZF
member walk` lines and a seekable zstd file's `zstd seek table read` lines are
their counterparts, shown under "gzip files: the first pass builds the index"
and "zstd and lz4 files" above: the first pass is said at its first read, inside the
`preamble scan` it serves, and complete when its read reaches the end of the
file.

**Two of those lines say what this run is going to do, and where each number
came from.** Both are printed by `parse` and by `query` alike, and they are two
rather than one because half of the answer needs the file and half does not.

The **first** comes before anything is read, so a mistyped flag is confirmed
straight away rather than after an `.xz` file's seek-table walk — which on the
dump above is the three minutes between it and the next pair. It opens with
which of two situations pgdt found itself in: `running inside a stated memory
allocation`, naming the limit in `limit_bytes` and the file that set it in
`limit_read_from`, or `no memory limit found: nothing is enforcing one on this
process`. That distinction is the whole reason the pair exists — under an
allocation somebody set, pgdt fills it; with nothing set, pgdt is a guest on a
machine nobody promised it and stays inside half of what the kernel reports
free, or the library's default where the kernel reports nothing, which can
quietly buy fewer readers than the file could have used. Beside
it are your two flags — `jobs_flag` and `memory_flag`, the second in bytes,
reading `(not stated)` where you gave none — which is
the line to check a value against when a run does something you did not expect.

The **second**, `resolved the arrangement`, comes once the file has been opened
and asked what it recommends — on `query`, once the pass that finds the table
is done (below, at `scan arrangement`). It is the only one that can report a count cut to
fit, since the cutting is that recommendation meeting the budget.

`jobs` is the worker count, and it reads differently depending on who chose
it. `(recommended by the source)` is the flagless case above: an `.xz` dump
takes the CPUs the process was given, as a plain dump's `parse` does, the
most its read may widen to, where its `query` would say `jobs=1 (recommended
by the source)`. Where the memory available could not afford that
many readers it says so — `(recommended by the source; lowered from 24 by the
allocation)` — and that lowered number is what will actually run. A
`--memory` you typed lowers it the same way, and the clause then reads
`by the stated allowance`; with no limit set it reads `by half of what the
machine reports available`, or `by the default budget` where that cannot be
read. So the number to raise is named rather than left to be guessed at. A `--jobs` you typed is printed `(stated)` and is never lowered: it
says what was asked for, and how much of it the budget delivers is decided
later.

`memory_bytes` is the byte budget actually governing reads, whether or not you
asked for one, and it names its own origin the same way:

- `(stated: --memory allows N resident byte(s))` — what your `--memory`
  leaves for read buffers, with the number you typed beside it, the two never
  being the same.
- `(discovered: <file> states a limit of N byte(s))` — what this *dump* asks
  for, inside a cgroup limit less the 384 MiB reserve, and inside four fifths of it
  less the 256 MiB and 320 MiB set aside (above); it is the smallest of the
  three and not the ceiling itself. The cgroup file is named because a
  `memory.high` throttle and a `memory.max` kill are different things and either
  can be set on a parent cgroup you did not create.
- `(no limit found: what this source asks for)` — the number above: what
  twenty-four readers of this file's 24 MiB blocks want, taken whole because
  nothing capped it.
- `(no limit found: half of what the machine reports available, N byte(s))` —
  what this dump asks for did not fit under that half, so the readers it
  affords are what will run.
- `(default: no limit found and the machine's available memory could not be
  read)` — the same, held under the 64 MiB default.
- `(default: this source states no charge of its own)` — 64 MiB, which is what
  a source whose reads ask for no budget of their own gets without a limit — a
  plain dump read over HTTP among them.

`statistics_bytes` is what a gathering `parse`'s statistics may hold, carved
from the same allowance once `memory_bytes` is spent, with where the allowance
came from beside it: `(stated)` for a `--memory` you typed, `(discovered)` for
a cgroup limit, and `half of what the machine reports available` for a host
that set none. A block whose statistics would pass it declines, and says so
(above, "`--statistics-level`: what `parse` records for later queries"); on the one
host that states no limit and whose available memory cannot be read it reads
`(none: …)` and nothing declines. `query` gathers nothing, so the number binds nothing there.

**This number bounds the whole scan, not each block in turn**, and what a
finished block gathered is held until the scan ends. So on a dump long enough
to reach it, the blocks before that point keep their statistics and **nearly every
block after it declines**, all but one small enough for what is left — a later query then prunes over the early part of
the file and reads the rest whole. A run that does this says so once per
declined block. A larger `statistics_bytes` moves that point later, and is what
re-reads the blocks that declined. **Raising `--memory` a little can lower it**:
where the addition pays for another worker, the worker is paid for first and
statistics get what is left. So look at `statistics_bytes=` after raising it, and
raise `--memory` further, or state a smaller `--jobs`, where it fell.

`scan started` below repeats the two resolved numbers without the provenance
clauses — it keeps the bare `(default)` marker where one worker runs over a source that
asks for no budget of its own, with no limit found — so a log line naming a scan says what produced everything that
follows it.

**`scan arrangement` is what says how many readers really ran.** `scan
started`'s `jobs=` is the count `resolved the arrangement` announced — except
on a `query`, which reads the file twice and carves each pass from the
allowance around what it holds. Its mapping pass, which reads on from where the
cache stops until the table is settled, comes first, and over a cache holding
statistics it pays for them and so may run fewer workers on a smaller budget:
each of its own lines is then prefixed `mapping{held_bytes=…}:`, what the
cache's statistics hold. A query the cache already settles runs no mapping
pass and prints none of them. `resolved the arrangement` comes after that
pass, naming what the rows are read under, and where the table holds
statistics it pays for those and ends `held_bytes=…`, what they hold; where
the longest line of the blocks it reads rows of is longer than a read chunk,
and the query reads a field of them, it pays up front for holding that line
while its row is decoded — an `--inserts` dump's whatever it reads, with the
`COPY` row each statement's values are written as beside it, at most twice
the line, and beside that the most a hand-written value — an `X''` string, a
number with an exponent — writes past twice its tuple, however short its line
— and says so as `line_bytes=…`. An `--inserts` dump's query also pays, for
each reader, for the `COPY` rows a line within its read chunk is written as,
at most twice the chunk however short its lines, and says so as
`reader_bytes=…`, its `line_bytes=…` never less; `parse` holds them too,
out of the room its long lines share. A line one reader
could not hold under `--memory` — the allowance less what `pgdt` keeps back,
one reader's budget and the statistics the pass starts out holding, whatever `--jobs`
says — is refused for memory, naming where it starts, and an `INSERT` run's row
its table too, the bytes it needs and, in one figure, what the statistics, the
other reads and the allocator hold: by `query` before it reads a byte where the map
records it, and by any pass as it meets it. Two
things can still cut the count. The file can: one compressed in one piece has one
reader, and a gzip, lz4 or zstd dump with no complete index is scanned by one
reader through its first pass where nothing is gathered or checked
(above, "gzip files: the first pass builds the index" and "zstd and lz4 files").
And the budget can: one too small for the readers asked for buys fewer of them;
a compressed dump whose largest block it cannot hold is read through the
streaming decoder, **serial whatever `--jobs` said**; and one too small for the
text a first pass keeps ready for several leaves that pass one reader.
Either prints one line, once per scan:

```
2026-07-23T14:05:26.891455118Z  INFO scan started bytes=784019857152 resumed_from=98304 chunk_size=1048576 jobs=24 memory_bytes=67108864
2026-07-23T14:05:26.912771904Z  INFO scan arrangement jobs=1 asked=24 bound_by="budget" would_hold_bytes=1436330752
```

The line is about the first table the scan was short of workers for, and speaks for the
rest. `jobs=` is how many workers that table was given — a later one may get fewer, and one
that ends within a megabyte or so, or lies at the file's tail, is read by one all the same.
`asked=` is what `scan started` announced, and `bound_by=` is which of the two cut it:

- `source` where no `--memory` would give it a second reader: a file that is one piece, or a
  first pass one reader scans whatever the budget;
- `budget` where more memory would. `jobs=1` can then mean a compressed file whose largest
  block the budget does not hold, as above, which one reader decodes as it goes; the warning
  `parse` prints ahead of the scan names the least that holds it.

`would_hold_bytes=` comes with `budget`: the read-buffer budget that pays for every worker you
asked for, over every table of the file, and so what to raise `--memory` past. A file cut into
fewer pieces than that needs less. **It is left out where there is no such number**: with no
`--jobs`, where a larger `--memory` raises the count along with the budget; and for blocks a run
reads again, for statistics, after its own first pass over a zstd or lz4 dump, which no
`--memory` buys more readers. Those are read in the budget that pass was given, which seats fewer
readers of the finished index than of the pass; the next run over the cache is given one of its
own, by the finished index. And a file of one `.xz` block, one reader's whatever you set, is
still parsed faster by a `--memory` that holds the block (above, "One `.xz` file in three").

The line comes once the block it is about has been read, so a long table's may follow `first
pass complete`. **No such line means the count was started as announced**, or that all a table
was short of is its own:

- workers it has no piece for: a dump of five blocks at `--jobs 24` says nothing once five
  are paid for, and a table of an archive that is one piece, or no more than the workers it
  was given, says nothing of the tables behind it;
- a table whose rows this `parse` neither gathers nor checks, where `--statistics-level` names
  tables apart: a first pass reads it with one reader, and says nothing of it whether or not it
  meets a table it does gather;
- the few tables left to read as a run's own first pass ends, which may be read by fewer
  workers than were asked for;
- a block left to one reader for its size or place: a file's tail shorter than one reader's
  share, a block the source advises reading as one piece, or one ending in the megabyte pgdt
  read its header in;
- an `INSERT` run read again, for statistics or a check, which one reader reads whatever
  `--jobs` says.

**What no line means is that the count was started — not that every worker
read at once, nor that it was the right count.** A `query` reads its pieces
one after another once each has handed over its first batch (see `--jobs`
above). On a dump of many small tables one reader reads each block and the rest
have nothing to do, so the scan is no faster than `--jobs 1`, with nothing
printed to say so. See `--jobs` above.

**A `parse` with no `--jobs` of a plain file, or one gathering statistics or checking
rows in a compressed file's first pass, prints this line at the first
block it splits, whether or not anything was cut**, because its count is not
what runs: it is the most the scan may widen to. Over a compressed file's first
pass a worker scans once there is text ready for it; over a plain file the scan starts each kind
of data on one worker and reads wider only where that is measurably faster
(above, `--jobs`). So the line says `ceiling=` where a stated count's says
`jobs=` — the readers the budget affords at that count, and one fewer over a first pass,
whose decompressing is a worker's; followed by `asked=` and `bound_by=` as above where the
budget affords fewer than asked. A table that says nothing for a reason of its own (above)
leaves the line to the next. A plain file's `scan complete` says how wide it
settled, `copy_width=` over the dump's `COPY` blocks and `insert_width=` over its
`INSERT` runs, each only where the scan split one:

```
2026-07-23T14:05:26.912771904Z  INFO scan arrangement ceiling=12
2026-07-23T14:22:59.380114627Z  INFO scan complete bytes=52613349376 reached_eof=true copy_width=1 insert_width=4
```

Each width is the one the scan had kept for that kind of data by its end,
carried from block to block, which a next block of it would start at; a step
wider or narrower tried on the way there and not kept is not reported.

A query's mapping pass may print `scan complete` at the offset it stopped
rather than the file's end, once its target table is settled (`reached_eof=false`). Running `parse` against a file
that is already fully cached is not a scan and prints neither pass, matching
"costs nothing and says so" above; one re-reading blocks for statistics they
lack prints the two `statistics back-fill` lines shown under "`--statistics-level`",
and one holding statistics at all ends on the `statistics held` line described
there.

**These times are diagnostics, never figures.** This project admits a
performance number only as a measurement taken under its own stated apparatus
(`docs/design/measurements.md`); a duration logged here is whatever your
machine and disk happened to be doing at the time, not something to quote as
a benchmark.

**`PGDT_LOG` filters it.** The variable takes `tracing`'s target
directives, comma-separated: a bare level replaces `INFO` for everything, and
`<target>=<level>` raises or lowers one target, a module path of pgdt's or a
dependency's crate name. `PGDT_LOG=warn` keeps the warnings and drops the
progress lines; `PGDT_LOG=object_store=debug` adds what the HTTP client does
while reading a dump over HTTP. A value that does not parse is ignored, with
one warning saying so. `pgdt sql` does not read it. There is no flag yet to do
either — a `-vvv` and a `--quiet` are on the list, unallocated.

## `info`: reporting what is known

```sh
pgdt info --source mydump.sql
```

```
Scan completion: 100% (48213911 bytes)

server version: 16.4
pg_dump version: 16.4
extensions: 2
user-defined types: 3

diagnostics:
    [info] TOC coverage: 213/224 span(s) attributed to a TOC entry

roles: app_user, backup
tablespaces: fast_ssd
object kinds:
    ACL: 4
    FUNCTION: 2
    INDEX: 5
    TABLE: 8
    TRIGGER: 1
    ...

public.accounts (12345 rows)
    level: data
    columns: id integer, name text, balance numeric(10,2)
public.events (98765 rows)
    level: metadata
    columns: id integer, occurred_at timestamp with time zone, payload jsonb

2 COPY block(s), 111110 row(s)
```

- **`Scan completion`** is the first line, always, and the place
  coverage is stated, an archive's tables no pass has read saying so too — see "Reading a partial answer" below.
- **The header** is the dump's own preamble: the server and `pg_dump`
  versions it was taken with, and how many extensions and user-defined types
  it declares. The type count counts *types*, not statements — `pg_dump`
  writes some of them twice, and each such type is counted once. A dump taken
  with `--create` (or `pg_dumpall`) that touches more than one database
  repeats this block once per database, each under its own `database: <name>`
  line.
- **`diagnostics`** is anything worth telling you that isn't a table, role,
  or object: how much of the map is explained by `pg_dump`'s own per-object
  comments (`TOC coverage`), a cache whose recorded mtime no longer matches
  the file's (still used — mtime alone isn't reliable enough to invalidate
  on, so it is reported unless you pass `--strict-identity=time`, which stops
  the run instead; see "`--strict-identity`" above), or,
  in cache-only mode below, a reminder that you're looking at historical data. Nothing appears here on an unremarkable run beyond the
  coverage figure.
- **`roles`/`tablespaces`** list every role and tablespace the scan found
  referenced anywhere — an object's owner, a `GRANT`/`REVOKE`, a non-default
  tablespace assignment. A line is left out if the dump references none, as
  most name no tablespace.
- **`object kinds`** is a count of every kind of object the dump defines —
  read straight from `pg_dump`'s own per-object comments, so the kind names
  (`TABLE`, `INDEX`, `FK CONSTRAINT`, `MATERIALIZED VIEW`, ...) are
  `pg_dump`'s own vocabulary, not ours.
- **`tables with descendants`** names each table a read takes other tables'
  rows into — an `INHERITS` child's or a partition's, at any depth — with how
  many such tables and the rows it and they hold, a partition's counted even
  where `--load-via-partition-root` wrote them through its root. It is absent
  from a dump with no such table.
- **`TimescaleDB`** appears once per database creating the extension or
  holding a block of its catalog: its release, as the catalog states it, the
  range its columns allow, or unknown where they fit no release together; a
  line where the dump holds the catalog without `CREATE EXTENSION`; each
  hypertable, its chunks counted whole and split into those the file holds
  uncompressed, those it holds compressed, which refuse every read reaching
  them, and, where the dump holds the database's DDL, those the catalog lists
  and the file lacks, which read as absent — an internal hypertable holding
  compressed chunks' rows counting only those — then its dimensions; and each continuous aggregate, whether it is
  real-time, and the materialization hypertable whose name reads its rows,
  the view itself reading no way. Where the catalog does not read, one line
  says so and names the hypertables its rows still name, `diagnostics`
  saying why.
- **The table listing** is one entry per `COPY` block — or, in a dump taken
  with `--inserts` or its variants, per `INSERT` run, a table's statements
  read as one block — in file order, but for
  a TimescaleDB chunk's, and the relation holding a chunk's compressed rows:
  those are folded into one line beneath their hypertable's block, counting
  their blocks and rows, unless `--detail` (or a strict `parse`) lists each.
  A block stays listed where its hypertable has no block, or where it holds
  values a `parse` went past.
  Each entry carries its
  row count, the level `parse` recorded it at (see "`--statistics-level`"
  above) and its column list. This is the view to read when you're deciding
  what to query. A block holding values PostgreSQL refuses that a `parse
  --postgres-invalid-values ignore` went past says so on a `refused by
  PostgreSQL:` line per column holding one: the column, how many, and the
  first by its `COPY` line — in a run, the line its statement's `;` is on and
  its tuple's place there — value and offset ([type
  handling](type-handling.md), "When a value does not match its type").
  A run's statement holding an escape string's `\v` lists on such a line,
  apart, what PostgreSQL 17 refuses of it, reading `\v` as a vertical tab:
  every `parse` goes past those, and none fails at one.
  A run says so on a `written as: INSERT statements` line, adding `under
  standard_conforming_strings off` where the dump wrote them so, and names the
  first statement a query cannot take as written — an expression or a cast in a
  value's place, say — and the first holding an escape string's `\v`, each on an `unread by a query:` line: the file line it
  begins on, its offset and why, a query of its table refusing with the same
  line; one holding an escape string's `\v` adds that a query under
  `--restoring-major-floor 17` reads it ([type handling](type-handling.md),
  "Where PostgreSQL majors differ"). The closing count counts runs apart from `COPY` blocks. One a
  `parse --postgres-invalid-values strict` checked says so on a `checked:
  every value, by a strict parse` line. Under `--detail`, and after a
  strict `parse`, whichever mode built the cache, an `unchecked by a strict
  parse:` line beneath each block names each thing a
  strict `parse` does not check in it: a column, or a position within one
  (`v[]`, `v.field`), with its declared type and why — an input the restoring
  server decides, by its catalog or a type the dump does not declare, a
  built-in pgdt has no reader of, a declaration pgdt did not read in full, an
  array of arrays, an enum whose labels pgdt does not hold exactly, a column
  declared nowhere, a domain's `CHECK` — and
  each `CHECK` the table carries, its own or the parent's it inherits, then
  each partition bound a block loaded into a partition must fall within, its
  own and each ancestor's, and, for a block loaded through a partitioned
  table, a line saying its rows are routed by its partitions' bounds; a
  table the dump declares nowhere, as in a `--data-only` dump, gets one line
  saying no value of it is checked, and that routing line where the block
  carries `pg_dump`'s `load via partition root` marker. A listing where some block holds any
  closes with a line counting them, which, where the lines are not printed,
  points at `pgdt info --detail`.

Add `--detail` to also see each block's byte offsets, its longest line —
`longest line:  <bytes> bytes at <offset>`, its length counting its line ending,
the first of them where several are as long, and no line for a block holding no
row; for a run, its `longest hold`, the most a read of it holds at a line's
end, a tuple's lines included, and its `checkpoints`, the tuples a later read
can start at — and, per column that has something to say, what it became: the Arrow type it resolved to, or — for a
column that came back as a string for a reason — why (see [type
handling](type-handling.md) for what "resolved"
means and why a column sometimes isn't). A column that is simply text says
nothing and prints no line. It names beneath each block what a strict `parse`
does not check in it, described above. On a compressed dump it also prints
the container's shape, described under "`.xz` files are read directly" and
"gzip files: the first pass builds the index" above.

`--detail` also turns the `user-defined types` count into a listing of the
types themselves, one line each, in the order the dump declares them:

```
user-defined types: 7
    public.mood        enum: 'sad', 'ok', 'happy', 'has space', 'it''s fine'
    public.empty_enum  enum: (no labels)
    public.text_c      domain over text COLLATE pg_catalog."C"
    public.point2d     composite: x double precision, y double precision
    public.myrange     range over integer
    public.mybase      base type
    public.shellonly   shell type
```

That is every type, not only the enums, and each line carries whatever its
kind has to say: an enum's labels, a domain's base type, any `COLLATE`
clause, a `NOT NULL` and whether it declares a `CHECK`, a composite's fields, a range's subtype and any canonical function. The two `pg_dump` never
writes but pgdt can still meet are spelled out rather than left blank —
`composite: (fields not parsed)` for a body pgdt could not read (that is the
one case that changes how a column of the type resolves), and `range (subtype
not parsed)`. An enum whose labels the dump changes in a way pgdt does not
read lists those it did with `(labels not read exactly)` after them, or says
`enum: (labels not read)`; see [type handling](type-handling.md#when-a-value-does-not-match-its-type)
for what that changes. A C-level type says `base type` or `shell type` because that is
genuinely all the dump records about it: the *server* knows how to parse its
values, and the dump does not say.

Nothing else in `info`'s text says more of a domain, a range or a C-level type
than its kind — `--map` names it beside its span, and a column of one names only
its declared type —
so this is where you find out what `public.mood` is
before going looking for what it holds.

An enum column also gets its declared labels, in the type's own order, on the
line beneath — the same list, repeated where you are already looking:

```
public.t_enum_domain (4 rows)
    level: data
    columns: id integer, v_mood public.mood
    id: Int32
    v_mood: Dictionary(Int32, Utf8)
        labels: 'sad', 'ok', 'happy', 'has space', 'it''s fine'
```

That is the whole list, however long it is, and it is the answer to "what may
I write on the right of `--filter 'v_mood=…'`". Each label is quoted the way
the dump itself writes it — an interior `'` doubled — so a label with a space
or a comma in it can still be told apart, and so you can paste one straight in:
`--filter "v_mood='has space'"`. The quotes are optional for an ordinary
label; `--filter 'v_mood=sad'` is the same term.

Labels are listed for a plain enum column and for a domain over one. An enum
*inside* an array or a composite does not get them, and does not need them — a
filter cannot compare against a single label there anyway.

#### Values a column's type cannot hold

A typed column can hold a value PostgreSQL accepts and its Arrow type cannot:
`infinity` or `-infinity` in a `date`, `timestamp`, `timestamptz` or
`interval`, `NaN` in a `numeric(p,s)`, `time` `24:00:00`, an `interval` whose
time part is longer than about 2562047 hours, or a timestamp past
`294247-01-10`. A table recorded at the data level counts them, per column,
and `--detail` says how many beneath the column's type:

```
public.t_date (7 rows)
    level: data
    columns: id integer, v_date date
    id: Int32
    v_date: Date32
        unrepresentable: 2 value(s) Arrow cannot hold
```

A `date` or timestamp past `262142-12-31` is held by its Arrow type and
cannot be displayed by a DataFusion query, which formats dates through a
calendar ending there; the line counts those apart, as `N past 262142-12-31,
which a DataFusion query cannot display`. A value inside an array, a range or a
composite makes the whole value one such value, counted once. The line appears
only where the column holds one. A query reads each such value as NULL, the
dates past that calendar too in a DataFusion query, and says how many a column
it prints holds; `pgdt query --unrepresentable text` instead prints such a
column as its text, and `--unrepresentable refuse` refuses a query printing
one before a row is read, naming it and the count
([type handling](type-handling.md), "A value its column cannot hold reads as
NULL").

`--detail` closes its listing, above the totals, with what `parse` gathered
(see "`--statistics-level`" above), one line per table and one beneath it per column:

```
statistics:
    public.ordered: statistics over 1 of 1 block(s), group size 4096 bytes; 83 rows and 4049 bytes per group over 12 group(s)
        id: over 1 of 1 block(s), ascending, bounds in 12 of 12 group(s), dictionary in 0 of 12 group(s)
        default_text: over 1 of 1 block(s), unsorted, bounds in 12 of 12 group(s), dictionary in 12 of 12 group(s)
        note: not gathered
```

- **The table line** says over how many of the table's blocks statistics were
  gathered — every block whose `COPY` names the table, which includes a
  partitioned table's partitions only in a dump taken with
  `--load-via-partition-root` — the group size they were gathered at, and how many
  rows and bytes a group actually held, on average. A group in which no row
  starts, left by a row longer than the group size, is counted as `empty` and
  left out of the averages and of every share below.
- **Each column line** says over how many blocks that column was gathered,
  then its **order**: `ascending`, `descending`, `constant` — at most one
  distinct value — or `unsorted` row by row through each block (a column whose blocks differ says how many are which),
  followed by how many groups carry a least and greatest value — or `no bounds`
  where pgdt keeps none for the column, an array or a composite for one; a
  text column's are by bytes, and its order too, whatever its collation, as
  are those of the columns only a DataFusion query reads (above) and of a
  column no `CREATE TABLE` declares, which is every column of a
  `--data-only` dump. A second
  set, in a DataFusion query's order, is not summed here. Last, how many groups carry a list of
  distinct values, or `no dictionary` where it does not compare them exactly.
  A group holding only NULLs carries no bounds. `not gathered` is a column
  `--statistics-level` left at the metadata level.

A cache whose blocks carry no statistics at all prints `statistics: none gathered`. No
group's own values are shown here; `--json --detail` carries every one of them.

### When `info` says it cannot answer

`info` exits non-zero rather than scanning. Beside an archive it does not read
("Archives: `--format=custom`, `directory` and `tar`", above) and a `--strict-identity` that does not hold,
these can go wrong, each with a message of its own:

| Message | What happened |
|---|---|
| `no cache at …` | You have not parsed this file yet. An archive needs none, unless it is compressed whole or at a URL. |
| `… is not a pgdt cache` | Something else is at that path. Check `--cache`. |
| `….head is not a pgdt file` | Something else is where an unfinished cache keeps its map ("`parse`: reading the dump", above). Move it, or name another `--cache`. |
| `… is cut short or damaged` | A pgdt cache, but not all of it is there, or not as it was saved. |
| `no cache is at …, but the map of one …`, `… is missing its map`, `… holds its own map, and the one beside it …` | An unfinished cache is two files, and these are not one cache's two ("`parse`: reading the dump", above). The ways out are those below, the message naming which file to remove. |
| `… was written by a different pgdt build` | The cache's format version is not this build's. Pre-1.0 this happens after an upgrade; nothing is migrated. |
| `… was written for a source of …` | The dump file's size no longer matches. Every offset in the cache could be wrong. |
| `… was written for a source that is not this one now: …` | Of a directory archive, the file it names has another size or name, is gone, or is new; or one of the two was a directory and the other is not. |
| `… records compression details this source contradicts` | The cache says this file is compressed and it is not, or the other way round, or the seek table or index it recorded does not fit the file. |
| `… counted the values a query cannot display against a calendar ending …` | The cache counts the dates a DataFusion query cannot display (below, "Values a column's type cannot hold") against a calendar that ends on another day than this build's, which only a library upgrade moves. Its counts are not this build's. |

**Only the first sends you straight to `pgdt parse`.** `parse` and `query`
refuse every other one too, before scanning any of the dump, rather than
writing over what they found: each is almost always a wrong path or a file that
changed, and a cache that does not describe this file is a valid index for
*some* file. So all but the two that are not pgdt's files name three ways out —
**remove it, name a different cache path, or have a scan replace it**, the last
two spelled `--cache <path>` and `--overwrite-unusable-cache` after the sentence
— and `parse` builds a fresh one once you have taken any of them, but where the
file removed was another's `.head`, which leaves a whole cache. One check comes
later: the windows a gzip, lz4 or zstd dump's cache keeps are each checked as
a read needs one, so a damaged window can stop a `parse` or `query` partway,
with `… is damaged: a window it holds failed its check partway through this
read`. Only removing the cache or naming another gets past that one:
`--overwrite-unusable-cache` acts on what the start of a run finds, and the
start finds nothing wrong.

`--overwrite-unusable-cache`, on `parse` and `query`, starts cold over such a
cache and replaces it. It is for a dump whose file is replaced under the same
name — a nightly export at a stable URL — where a refusal each time would be
noise. It never replaces a file pgdt did not write, which could be
anything, the dump itself included; and it governs only the cache found at the
start, a dump that changes while it is being read still stopping the run.

`--cache none`, which for `query` means "ignore the cache", is rejected on
`info` — with nothing to read and no scan to fall back on, there would be
nothing left to report of a plain dump, and it is refused of an archive alike. If you reached for it because the directory beside the
dump is read-only, put the cache somewhere else instead:

```sh
pgdt parse --source /readonly/dump.sql --cache ~/dump.pgdt
pgdt info  --source /readonly/dump.sql --cache ~/dump.pgdt
```

## Reading a partial answer

A cache from an interrupted `parse` (or from `--preamble-only`) covers part of
the file, and `info` reports it rather than refusing:

```
Scan completion: 63% (494022873 bytes)

...
public.accounts (12345 rows)
    level: data
    columns: id integer, name text, balance numeric(10,2)

1 COPY block(s), 12345 row(s)
```

**The part a user will not guess: the records are not themselves
provisional.** A partial index is missing *records*, not confidence. A `COPY`
block enters the map only once the scan has walked it end to end, so every
block listed — its row count, its columns, its offsets — is as final as it
would be after a complete parse. There is no half-known block; there are only
blocks past the frontier that are not there at all. An archive
lists every table from the start, and one whose data no run has read says `not
read` where its row count would be.

That is why coverage is stated once, at the top, and nothing below it carries a
caveat. Finish the `parse` and the listing grows; nothing in it changes but an
archive's tables not read, as they are, and
an array column's resolution, which a partial map reads optimistically until
every block's array shapes are in.

**Column types included**, and that holds for a `pg_dumpall` or `--create`
dump with several databases too. Each database's `CREATE TABLE` statements sit
ahead of its own data, so a scan that banked any of a database's `COPY` blocks
has necessarily read that database's DDL first — and `parse` writes it down at
that point rather than only at the end. An interrupted parse of a
five-database dump comes back fully typed for the databases it finished, and
simply has no blocks yet for the ones it did not reach.

**Several dumps in one file need a `\connect` each.** A plain `pg_dump`
without `--create` names no database, so a file holding one beside another
dump's output, as `cat a.sql b.sql` makes, is refused where pgdt meets it,
naming the offset of its version header — unless it follows the first and
holds no rows, when its schema is passed over. A query that stops early may answer
from the first dump before it gets there. Dump each database to a file of its
own, or each with `pg_dump --create`, or the cluster with `pg_dumpall`.

## Everything else in the file: `--map`

The table listing above only shows the blocks holding rows — `COPY` blocks and
`INSERT` runs, the actual row data.
Everything else in the file (every `CREATE TABLE`, index, trigger,
publication, comment block, and stretch of framing) is there too; `--map`
lists all of it, in file order, instead of just the tables:

```
$ pgdt info --source mydump.sql --map
Scan completion: 100% (48213911 bytes)

...

[0, 35) framing
[35, 622) SCHEMA public
[622, 981) TABLE public.accounts
[981, 1054) CONSTRAINT accounts accounts_pkey
[1054, 49267) COPY public.accounts (12345 rows)
[49267, 49803) INDEX accounts_name_idx
...

312 span(s)
```

Every byte of the file shows up in exactly one line — that's a property pgdt
checks on every scan, not just a description of the output. Reach for
`--map` when you want to see what's actually in a dump beyond its tables (an
unusually large comment block, a publication you didn't know about, where a
particular index sits) or to narrow down where something looks off before
reaching for `--detail`'s finer detail on one specific block. On a partial
cache, the bytes past the frontier show up as a single `unscanned` entry.

A dump run with `--inserts`/`--column-inserts` shows a table's data as an
`INSERT run` entry instead of a `COPY` block — same idea, a table's rows
merged into one line, just written differently by `pg_dump`. A dump
containing large objects (`lo_create`/`lowrite` calls, not `COPY` data) shows
their whole region as a single `large objects` entry, or in an archive one for each
entry `pg_restore --list` gives them — pgdt accounts for the
bytes but does not read large-object contents; see
[`docs/design/pg-dump-compatibility.md`](../design/pg-dump-compatibility.md)'s
"Large objects (BLOBs)" row if you need to know why.

## Scripting against the output: `--json`

`pgdt info --json` prints the cache as one compact JSON object — a single
line — on stdout instead of formatted text:

```sh
pgdt info --source mydump.sql --json | jq '.spans | length'
```

**Add `--detail` for the whole cache file.** Without it, four things that grow
with the dump's data are left out, their keys absent rather than `null`:

- `compression_index`, holding under `Xz` an `.xz` dump's every stream and block
  with their offsets and sizes, under `Gzip`, `Zstd` or `Lz4` that codec's
  checkpoints and `spend`, or `null` for a plain dump — `spend` what the
  checkpoints' history took: the `--checkpoint-budget` they were placed within,
  in hundredths of a percent, the bytes `stored`, and how many were
  `passed_over` for it, or `null` where no first pass placed them;
- each block's `statistics`, every row group's (below);
- each block's `checkpoints`, the places in an `INSERT` run a read can start at,
  empty for a `COPY` block;
- each archive entry's `places`, where in a custom archive a read can enter that
  entry's data, each its `offset` in the data as the file stores it, compressed
  where it is, and `at`, the byte of the file its chunk begins at, the
  last being the data's end; empty for an entry with no data or not read to its
  end, and in a directory or a tar.

Everything else is in both. Beside the file map is what the cache records about
itself and the dump it was written from: `format_version`, the cache's on-disk
version; `container_kind`; `identity`, holding under `LocalFile` the dump's
`stored_size` in bytes on disk and its `mtime` as `[seconds, nanoseconds]` when
the cache was saved, which a dump is checked against before its cache is used;
and `calendar_end`,
the last day, as days from 1970, of the calendar its unrepresentable counts
were taken against (below). On top of that it
carries these, which the text views state differently or leave out:

- **Coverage as components**, not as the rendered percentage —
  `scanned_through` and `total_size`, so you compute whatever ratio you want.
- **`compression`**, the container's shape — `container`, `streams`, `pallets`,
  `parcels` and `largest_pallet` — or `null` for a plain dump, a gzip
  dump's members under `streams`, its pallets under `pallets` and their parcels
  under `parcels`, as many as its pallets but where its first pass's budget left
  a checkpoint out, or a zstd frame's window spaced its checkpoints wider than
  its parcels. The same numbers the text listing's `--detail` prints on one
  line.
- **`resolution`**, one record per `COPY` block or `INSERT` run, with the
  per-column outcome `--detail` renders as prose. Each column carries its name, the declared
  PostgreSQL type, the outcome as a token (`mapped`, `varying_array_shape`,
  `metadata_not_scanned`, …), the Arrow type, and the nested plan. This is the
  only machine-readable form of "why is this column a string". Its
  `unchecked` is the block's `unchecked by a strict parse` lines: `declared`
  (whether the dump declares the table), `columns` (each with its `column`,
  `path`, `declared` type and `reason` token, and a range's own canonical
  `function`), `checks` (each `name`, `null` for one unnamed, and
  the `inherited_from` table, `null` for the table's own), `bounds` (each
  `partition`, its `parent` and the `bound` text, `null` where it is not
  read) and `routed_through` (the partitioned table a restore routes each
  row through, `null` for none). Its `unread` is a run's `unread by a query`
  lines, each a statement's `line`, `offset` and `construct` token, and the
  `floor` a query reads it under, `null` where none does, empty for a `COPY`
  block.

  There is no per-column `labels` array: the whole preamble is already in the
  object, so every user-defined type is under `metadata.databases[].types[]`
  with its kind and payload — an enum's labels included, unquoted, JSON having
  its own string encoding. Join a column's `declared` against that list and you
  get an answer for `public.mood[]` as well as for `public.mood`.

  These records are keyed by **block**, not by table — one table's data can
  occupy several `COPY` blocks, and pgdt does not yet have a rule for merging
  blocks that disagree, so grouping them is left to you.
- **`diagnostics`**, the findings the text views print, which the cache file
  itself does not keep.
- **`archive`**, for an archive alone: its `format`, `version`, `method` and
  `created`, and its `entries`, one per object `pg_restore --list` names and the few
  it leaves out, each with its ID, kind and, under `method`, how its data is compressed,
  `null` where it has none or its file is missing, and under `data`, where that data begins. Of a directory,
  an entry's `file` gives the name looked for and the one found, and each span under
  `spans` a `file` of its own: its name, and the bytes of that file the span covers, of
`toc.dat` as decompressed.
- **`timescaledb`**, one record per TimescaleDB database: what its catalog
  concludes, which the text listing states under that database.

The file map's own blocks, those a pass has read, each carry their `header`, an `address` —
the `header_offset`, `data_offset`, `terminator_offset` and `end_offset`
`--detail` prints, the `line` the header begins on, and an `entry` that is `null`
in a plain dump — and a `record` of what reading their rows found: its
`row_count`, its **`census`**, `null` for a
block recorded at the metadata level and otherwise its `shapes`, one per
column, and its `unrepresentable` counts, one `{format, engine}` pair per
column — `format` counting the values the column's Arrow type cannot hold and
`engine` those it holds past the calendar end the cache's `calendar_end`
states, as days from 1970 — and, under `--detail`, their
**`statistics`**, exactly as the cache holds them — `null` for a block `parse`
gathered nothing for. Each has its `group_size`, its `sizing` — how that size
was chosen, `"Stated"` or a `Density` object holding the `min_rows` and
`max_rows` it was chosen under — a `groups` array giving every
group's `rows` and `bytes`, and one entry per column of the block's header,
`null` for a column no `parse` that gathered the block kept at the data level: the column's `declared_type` and `collation`, its
`null_counts` per group, `bounds` (a block-wide `sortedness` and per group a
`min`, `max`, `min_exact` and `max_exact`, or `null` — an `_exact` flag is
`false` where a value too long to store was cut to a prefix below it or a
successor above it — over the values the column's Arrow type can hold; and
beside them `every`, the same over every value in that order, where
some group holds one the type cannot, and `displayable`, over the values
within the calendar end as well, where some group holds one past it, each
`null` otherwise and, where present, `null` for every group holding no such
value, whose bounds are `bounds`' own, and for one holding no value it takes), `datafusion_bounds` (the same, in a
DataFusion query's order, for a column pgdt orders as PostgreSQL does and
DataFusion otherwise, and
`null` for every other column, a `jsonb` or a collated text one's `bounds` being in
DataFusion's order), `unrepresentable` (per group, the block's
`{format, engine}` count above, for a column some group of which holds such
a value, and `null` for every other), `dictionary` (the block's
distinct `entries` once each, and per group a list of indices into them, or
`null`), `sums` (per group, the sum of its values — a `numeric(p,s)`'s
counted in units of `10^-s`, a `NaN` left out as a NULL is — for an integer
or `oid` column and a
`numeric(p,s)` of at most 38 digits, and
`null` for every other column and for one holding a value that is not its
type; a sum wraps at 128 bits, which can be past what a JSON reader parses
as a number), and `value_bytes` (per group, the bytes of its values' text,
for every column). Every per-group array is
as long as `groups`. Nothing is summed per
table the way the text listing sums it; that is yours to do, and the export grows
with the dump — every group of every column is in it.

With or without `--detail`, the `record` holds **`statistics_declined`**, `null` for a block that declined
nothing and otherwise the statistics allowance the block's statistics would not
fit (above, "`--statistics-level`: what `parse` records for later queries"). It is
how a script tells a table nobody asked statistics for from one that asked and
was refused the memory, and the number in it is the one to parse with more
than. **`ignored_refusals`** is `null` too, or the values PostgreSQL refuses
that an ignoring `parse` went past in the block, as `columns`, one per column
holding one in header order: `first` (its row's `offset` from the block's
data, its `COPY` `line`, its `column` by position in the header, its
`declared_type`, its `value`, `null` for a NULL its column's `NOT NULL`
refuses, and its `statement`, `null` but in an `--inserts` table's rows, whose
`line` is the row's place among them and whose `statement` holds where the
`field` starts from the block's data, its tuple's `place` in the statement and
`end_lines`, the lines from the block's data to the statement's `;`) and
`count`. **`checked_in_full`** is `true` for a
block a strict `parse` checked every value of. **`longest_line`** is the
block's longest line, its `len` and its `offset` from the block's data, where
`--detail` states it from the start of the file, or of its entry's data in an archive, or `null` for a block
holding no row. **`row_excess`** is an `--inserts` run's tuple whose row
passes twice the tuple by the most, its `offset` from the block's data and
those `bytes`, or `null` for a `COPY` block and a run whose rows are within
it, as every `pg_dump` writes. Each of these is in the block's `record`.

**This is a raw dump of pgdt's internal representation, not a designed API.**
There's no schema, no compatibility promise across versions, no version field
for this shape (`format_version` versions the cache file, not the JSON), and no
attempt to make the shape convenient — field names, nesting, and what's
included can all change as the underlying code does. Reach for it when you need
something the text views don't show (or don't show in a shape you can parse),
and expect to adjust your `jq`/script when you upgrade pgdt. `--json` can't be
combined with `--map`, since the object already carries every span it lists.

## Inspecting a cache with the dump gone: no `--source`

`pgdt info` can answer entirely from a saved `.pgdt` file, with no dump
file in reach at all — deleted, moved elsewhere, or never local to this
machine. Drop `--source` and pass `--cache <path>` on its own:

```sh
pgdt info --cache mydump.sql.pgdt
```

This works for the default listing, `--map` and `--json` alike — whichever one
you'd run against the live file, partial caches included. It's for exactly the
sysadmin-facing use case this whole page is about: keep a folder of `.pgdt`
files from dumps you no longer keep around — until a pgdt release changes the
cache format, which no other release reads — and still be able to answer "what
tables did this have," "which roles did it need," "did the schema change since
last time," without the multi-hundred-gigabyte file itself.

The one thing this form cannot do is check the cache against anything. With
`--source`, pgdt compares the file's size against the cache's and tells you if
the file changed; with no `--source` there is nothing to compare, so every
cache-only answer carries a `diagnostics:` line saying it is unverified,
historical data from whenever the cache was last saved.
