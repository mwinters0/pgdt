# P8.3.5 — An object identifier type takes a bare number as `oid` does: notes

Slice 8.3.5 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), earned by the
maintainer's review of 8.3's `BareNumber::Unread` ("Which statements are
read"). No format change.

## What the next slices inherit

- **`bare_number` classes the eleven `reg*` types of 13 to 18 as
  `BareNumber::Oid`**, their casts and input being `oid`'s (I98), so a bare
  number in such a column writes the OID it spells, an `int4` wrapped and a
  `numeric` constant refused as a field, exactly as in an `oid` column.
  `money` alone of the built-ins stays `Unread`.
- **`regdatabase` is v19's** and no longer in the list: declared in a dump of
  a supported major it is a name no built-in has, so `Unread` like any other.

## Negative results

- **The field holds the OID's digits, never a name**: a `reg*` column reads
  as its text, and a restore's `COPY` would print the name its catalog holds
  for the OID, or `-` for zero, which no dump says (I98's scope). `pg_dump`
  quotes a `reg*` value, writing no bare number in one, so no fixture holds a
  case and the class is held by `bare_number`'s tests alone.
