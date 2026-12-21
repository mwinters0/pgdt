# P53 inbox — facts filed for its grilling

Evidence found in earlier phases that P53 (archives read wherever a dump is) will need.
**This is a queue, not a document**: when P53 is grilled, walk every entry, fold
it into the spec or discard it as stale, and delete this file. See
`docs/process.md`, "Inboxes: facts filed by destination".

Each entry says what the fact is, why *this* phase cares, and where it came
from — go re-check the origin rather than trusting an entry that has aged.

---

## A read dropped past an entry's rows is an error, not the interrupt

**Fact.** A pass reads an entry out past its rows to compare its checks
(`crates/pgdt-dump/src/block_source.rs`, `read_out`), and a parse reads the large objects' end
(`crates/pgdt-mapping/src/backfill/places.rs`, `finish`, `read_on`, `tar_ends_whole`), an
`INSERT` run's end being read so too (`unread.rs`, `inserts_whole`). None asks whether the error it
meets is the interrupt's, as a pass's other reads do (`cancelled_read`, `forward.rs`), so
a source that drops a read for one has it answered as a failure, what was read not saved.

**Why P53 cares.** Only a fetched source drops a read, and this phase reads an archive through
one; until then nothing reaches it.

**Origin.** A repoint, 2026-12-13. *Contingent on* both files.

---

## A fetched pallet is read a request a parcel, and nothing prices the requests

**Fact.** A fetched read landing inside a pallet of several parcels fetches each parcel before it, one request each,
from where its decoder stands (`FetchedCompressedSource::by_standing`, "D323"), and a read behind on the fetched
piecewise arm begins its pallet again. Every sitting of the parcel path was local: no figure prices a request, nor what
a binding share's wider pallets cost a fetched read.

**Why P53 cares.** It reads an archive over HTTP, through the same arms, and a share leaving places out turns one
fetch into several; whether a fetched read should take a pallet's extent in one request when it lands inside one is
its call.

**Origin.** The pallet read a parcel at a time, wrapped 2026-12-21. *Contingent on* `fetched.rs`.
