# P41.11 — Missing places, and archives cut short: notes

What the next slices inherit. What is placed and what is not is parted by `pgdt-dump`'s
`archive/frontier.rs`, moved by `pgdt-mapping`'s `backfill/places.rs`, its reasons
[`../design/decisions.md`](../design/decisions.md), "D307". The oracle is the archive stating
its places: `pgdt_fixtures::unplaced_archive` unsets them as a pipe does, every fixture's then
parsed into the same map and queried for the same rows, and six archives cut at each of their
entries, stated and not (`tests/archive.rs` of `pgdt-mapping` and `pgdt-query`).

## What a map says now

- **`EntryData::Unplaced` is what no pass has found yet, and `Cut` what the file ends before
  the end of**, so a walked archive's map states every place or where the file stops.
  `Archive::unplaced` is false of a whole one a parse has read, whatever its file says.
- **A block not placed spans no bytes at the file's end, past the one unread stretch.**
- **A `PassContext`'s archive is stale once a pass has placed an entry**: each read of a map's
  blocks takes the index's own anew, and a `Table` the one the pass left.

## What a failure keeps

- **Data that does not read saves every block read before it**, a cut, a damaged or an
  undecodable entry alike. Any other failure, a field PostgreSQL refuses among them, keeps
  what the throttle last saved, as a pass over a plain dump does.
- **A walk stopped inside an entry starts it again**: the entry is the unit of saving.

## What moved for a plain dump

- **No count pair was taken.** What changed runs once a listed block, and no plain dump's map
  holds one.
