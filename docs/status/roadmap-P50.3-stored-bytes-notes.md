# P50.3 — A stream's stored bytes: notes

A decode's positioned read is its own module beside the read contract (`source/positioned.rs`), a serial first pass runs
over any stream answering it, and the pass keeps where that stream ends; the decision is
[`decisions.md`](../design/decisions.md), "D331". Nothing outside the tests feeds a pass anything but a file yet, and a
file's reads are what they were.

## What the slices after inherit

- **For 50.5 and 50.7, a pass is fed by `Feed::Pulled`**: a stream, and the owner of the dump it is of. The indexed
  source it hands over to (`CompressedFileSource::with_index_in`) reads the same stream over the same owner. Neither
  names a file.
- **For 50.5, both still file their index as the dump's own file's**: `FirstPass::over` and
  `CompressedFileSource::over_in` call `file_index` with no name. An entry's needs its name handed to each.
- **For 50.7, an entry's stream answers `Positioned::size` with `None`** and falls short of a read's buffer only where
  its zero chunk length is met. It need not keep that end: the pass does, and hands it over with the index. A chunk's
  end is no reason for a short read.
- **For 50.7, a pass over it is asked for with `end: None`**, `Lz4FirstPass::fresh` and `ZstdFirstPass::fresh` taking
  it; `resumed` takes a length, as every gzip constructor does.
- **For 50.7, a refill asks for 1 MiB wherever the stream's end is unmet**, so its last one asks past it: at most one
  such read a pass, and none after a decode has met the end.
- **For 50.6, the serial pass is the one that can meet an end**: gzip's adapter gets it by answering `SerialCodec`. The
  parallel pass reads any stream too, but one whose length it is told.
- **The errors still say "file"**: a stream shorter than its told length is "the lz4 file ended before the length it was
  opened at", which an entry's reader would want named otherwise.

## What else moved

- **A read that fails leaves a pass's decode holding no input.** It kept a buffer the failed read had not filled, which
  a retried read could decode where the pass had read nothing before it. gzip's pass is corrected with the serial one.
- **`CompressedFileSource::path` is gone**, no path being a stream's. Its one caller was the oracle's, which reads the
  pair it is given instead (`pgdt_fixtures::Oracle`).
