# P8.3 — Each column's class for a bare number: notes

Slice 8.3 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), split: what
landed is the class and the transcoder assigning by it; the run as a block
and the rest of the row are `8.3.1`–`8.3.4` (STATUS's checklist, and the
2026-11-22 history entry for why). No format change.

## What the next slices inherit

- **`pgdt_core::internal::BareNumber`** is a column's class, seven of them,
  and **`pgdt_codec::internal::bare_number(declared, types)`** names a
  declared type's: through domains to their base, an array, an enum, a
  composite, a range and every other built-in refused, a base type, a shell,
  an unknown name and `money` unread, `oid` and the object identifier
  types alike (8.3.5). The
  list is `pg_cast.dat`'s assignment and implicit casts from `int4`, `int8`
  and `numeric`, alike from 13 through 18, and the I/O cast to `text`,
  `varchar`, `bpchar` and `name`.
- **`transcode` takes `columns: Fn(position) -> Option<BareNumber>`**, `None`
  leaving the field out, and a `refused` buffer: a bare number the server
  refuses to assign pushes its position, the row then holding its spelling,
  which is no value; 8.4 raises it as "A refused field in a run" says. An
  unread class refuses the row as `Construct::Assignment`, our shortfall.
- **A constant `numeric_in` does not store is refused in every class**
  (`insert/number.rs`, I63), an `int8` excepted, which `make_const` makes
  with no `numeric_in`; the exponent's bound is v16's, I63's union.
- **An integer column's rounding writes the whole digit string**, up to
  I63's 131072 digits, and leaves the range to its type's input, as a
  `COPY` field's is.
- **`pgdt-dump` dev-depends on `pgdt-codec`**, which dev-depends on it: the
  fixture differential classes each column by the dump's own DDL, read by
  the scanner and the builder over the whole file (`insert/tests/fixtures.rs`,
  `declared`), and a plain run by the declared order, which 8.3.1's settled
  columns replace.

## Negative results

- **Only a float's `-0` changes in the generated sets**: `pg_dump` writes a
  number bare only in an integer, `oid`, float or `numeric` column, where the
  spelling and the constant's value agree but for that zero. The
  differential counts them restored as `0`.
- **An `oid` column needs its own class**: the constant's digits are
  decimal where an `oid` field's leading zero is octal from v16 (`KD84`),
  pgdt's `oid` field leaves a sign unread where `oidin` wraps it, and no cast
  takes a `numeric` constant, so the class writes the OID the cast gives.
