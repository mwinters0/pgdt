# P51.3.1 — A piece whose own rows are read frees its reader: notes

Over a source cut at its pallets a `COPY` block's piece stops counting against the width once only its last line is left,
one such piece out past the width at most: "D340" ([`decisions.md`](../design/decisions.md)), `run_region` and
`scan_partition` (`crates/pgdt-mapping/src/interior.rs`), `Ledger::past_the_count` (`crates/pgdt-io/src/ledger.rs`).

## What was read

`runs/51.3.1-freed-reader/`: `README.txt` holds each prediction and what became of it, `level.log` 51.3's fold against
this tree, `decodes*.log` a probe counting the parcels decoding at once, `probe.py` putting that probe in and out.

- **Two readers over `.xz` at the metadata level take 9.3 to 9.5 s of one's 17.0 to 17.4**, 1.8 times as fast, where the
  fold's took 16.7. No count of any codec reads slower than the fold past both ranges.
- **No leg keeps more threads busy than the count stated**, the margin stated before the run being 0.15 of one: at two
  and four jobs at most 1.96 and 3.80 over `.xz`, 1.98 and 4.00 over lz4, at the data level.
- **Resident is about 34 MiB over the fold's at two jobs, and not level with it as 51.3 asked.** It is the last seated
  reader's parcel and decoder, which the fold left idle. The probe never finds more decodes in hand than jobs, and the
  parcels kept or decoding at most are 5, 7 and 15 at two, four and eight jobs, what the charge states for that many
  readers (`WorkerMemory::at`), where the fold held 4, 6 and 14.
- **Over lz4 at the data level some parcels are decoded twice from four jobs up**: at four, 129 parcels take 138 or 139
  decodes under the fold and 149 to 153 under this rule, the wall under the fold's all the same (`KD258`). `.xz` and
  zstd decode each once, but for one parcel of zstd's at four.

## What the next slices inherit

- **51.4**: `cuts` admits the piece past the width at any width, so a block entered one piece wide has two out once the
  first has read its own rows. The spec refuses two where a block is *entered* at one, which this does not do: no second
  is cut before the first piece's rows are read.
- **51.6**: a run's piece reads by chunks from its start ("D325"), so its reads cross its limit, and must end there, as
  `Reads::ends_at_limit` has a block's do, for the rule to free its reader. The leader counts the pieces whose rows are
  read and the ledger is told of the one past the width; `read_run` does neither.
- **51.8**: `PartitionRead::Whole` is what says a source is cut at its pallets, so an open stream's advice decides whether
  its pieces free their readers.
- **51.10** bills what the piece past the width holds, once a pass: `KD262` its line, `KD263` a decode of its own. No
  reading here has met the second.
