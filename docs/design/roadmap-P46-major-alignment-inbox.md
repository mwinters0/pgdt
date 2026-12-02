# P46 inbox — facts filed for its grilling

Evidence P46 (one reading of what majors read differently) will need. **This
is a queue, not a document**: when P46 is grilled, walk every entry, fold it
into the spec or discard it as stale, and delete this file. See
`docs/process.md`, "Inboxes: facts filed by destination".

---

## The rule P8's floor states, which every instance below is to be read against

**Fact.** Over a set of majors — every supported one, or those from a declared
floor — a spelling is refused where every major in the set refuses it, read
where those that read it give it one meaning, and our shortfall where they
disagree. The first two clauses are today's handling of a narrowing and of a
widening ([`roadmap.md`](roadmap.md), "A literal is guaranteed in `*_out`'s
form and never read past `*_in`'s"); the third is decided case by case today.
P8's slice `8.8.1` builds the floor as an option on every surface D103's value
modes have, fixed where a dump is opened, and applies it to an escape string's
`\v` alone (I97) ([`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "Which
statements are read"). The restoring server's settings (`DateStyle`, its zones,
`IntervalStyle`) are read at their most permissive already, the same rule over
another set.

**Why P46 cares.** It is the shape every instance aligns around, and P46
decides whether that holds for each one below.

**Origin.** The maintainer's review of 8.2's `\v` entry, 2026-11-22. Contingent
on `8.8.1` landing the floor as specified.

---

## A change of meaning is read three ways today

**Fact.** Where two supported majors read one spelling to different values:

- **An `oid` with a leading zero** is read in decimal, as v13–v15 read it,
  where v16 on read octal (I66, `KD84`), on a dump of any major.
- **An escape string's `\v`** is refused as our shortfall (P8's spec, I97).
- **An `xid`, `xid8` or `cid` field that is not a number in range** is refused
  by v16 on and read by v13–v15 as `strtoul`'s value, `abc` as `0` (I79); pgdt
  keeps these types as their text, so it reads `abc`, a value no major gives.
  The cause is wider than a major, a type held as its text reading its
  spelling where every major reads a value (`KD184`).

Two more change a value at one side and refuse it at the other, and are read
by no decoder today, so no wrong answer follows: an `interval` part past
`int32`, which v13 and v14 wrap (`4294968 millennium` as 704 years) and v15 on
refuse (I84), and a date or time labelling a number with a unit word,
`y2001m02d04`, which v13–v15 read and v16 on refuse (I83). Each decoder reads
its `*_out` grammar alone, so neither spelling is read.

**Why P46 cares.** Under the rule, with no floor, `KD84`'s `010` becomes our
shortfall instead of `10`, reversing its recorded reading; the `xid` field
reads `0`; and the unparsed spellings become reads a decoder owes where its
grammar widens.

**Origin.** Inventory of the manual's "Where PostgreSQL majors differ" and
I66, I79, I83, I84, I97, 2026-11-22.

---

## `--postgres-invalid-values strict` refuses only where every supported major refuses

**Fact.** Each narrowing is checked against every major: an `xid` that is not
a number (I79), a `numeric` exponent after a blank (I82), a date's unit word
(I83), an `interval` unit with no number, or a part past `int32` (I84), a
two-point `line` (I74), each refused only where no supported major reads it
(`grammar::input::text_grammar`, `value::datetime::grammar::datetime_reads`
and `interval_reads`). Under a floor, each is refused where every major from it
refuses it: at 16, all of them but the `interval` unit with no number, which
v16 still reads.

**Why P46 cares.** Aligning the strict check on the floor changes what a parse
refuses, and the manual's table row for each.

**Origin.** As above, 2026-11-22.

---

## A floor cannot say a dump is restored on an older major

**Fact.** A floor selects the majors from it, so a reader restoring on v15,
for whom `010` is `10`, cannot say so. A range of majors (`13..15`, `17..`)
says both, a floor being its open-ended case. P8 builds a floor, its only use
being `\v`'s v17 reading.

**Why P46 cares.** `KD84`'s v13–v15 reading is reachable under a range and not
under a floor; whether the option widens to one is P46's first question. Its
spelling, `--restoring-major-floor MAJOR` on D186's four surfaces, names what is
built and moves with any widening: the maintainer's review of `8.8.1`'s, which
left a range's syntax to P46.

**Origin.** The same review, 2026-11-22; the spelling, 2026-11-24.

---

## A run's kept census and statistics assume every set that reads it reads it alike

**Fact.** Under a floor, a `\v` run's census and statistics are kept as v17
reads it ([`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "Which statements
are read"), which no read can contradict because every floor that reads a run
reads all of it alike: a floor reads a spelling only where every major from it
agrees, and those from a higher floor are a subset. That holds for floors, and
for each further instance only while no later major reverts a meaning. **A
range breaks it**: `13..16` reads `\v` as `v`, so it reads the same run with
another meaning, and the record kept as v17 reads it is one that range's read
could contradict.

**Why P46 cares.** Widening the option to a range, the entry above's question,
also decides what the map keeps for a run that more than one admitting set
reads differently: one reading, refused under the others; one record per
reading; or none, re-read for each. Aligning any instance a later major
reverts raises the same question under a floor.

**Origin.** The maintainer's review of `8.8`'s entry, 2026-11-24. Contingent
on `8.8` landing the census as specified.

## One place states a construct's floor, and the scanner writes its row

**Fact.** `MajorFloor::reading` (`crates/pgdt-query/src/options.rs`) is the one
place a construct's floor is stated: a table's refusal (`MajorFloor::reads`),
the replay, `pgdt info`'s line and its JSON `floor` all ask it. A construct
aligned under a floor needs its arm there, and the scanner must already write
that construct's row as the floor reads it, as it writes a `\v` tuple's as v17
reads it (D182, D186). The floor is not in a resume token's fingerprint: a token
taken under one floor and resumed under another reads the same rows or is
refused at the plan.

**Why P46 cares.** Each instance it aligns is one more arm and one more row the
scanner writes as the floor reads it; a range in place of a floor changes what
`reading` answers and whether the fingerprint must carry it.

**Origin.** `8.8.1`'s notes, carried at P8's wrap, 2026-12-01. Contingent on
`MajorFloor` staying the floor's one statement.
