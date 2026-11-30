# P8.22 — `information_schema`'s domains read as their base types: notes

Slice 22 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), whose rule is
that spec's "Which statements are read", and whose source reading is I104.
Cache-format bump: a column of one of the five now types as its base, so a
cache an earlier build wrote holds that column's statistics as text.

## What the next slices inherit

- **The five stand behind the dump's own list, not in it**: `declared.rs`'s
  `INFORMATION_SCHEMA`, which `find_type` falls back to where the dump
  declares no type of the name. Every walk reaching a type through
  `find_type` sees them — the Arrow mapping, the comparison register, a
  strict parse's unchecked positions, the grammar, both constant classes —
  and nothing listing the dump's types does: `pgdt info` names no
  `information_schema` domain among a database's types, the dump having
  declared none.
- **A walk's bound counts them** (`definitions`): `Visits::over` and the
  three domain-chain loops are bounded by the dump's list and the five, so
  a chain of the dump's domains ending at one of them still reaches its
  base.
- **Their `CHECK`s are named as unchecked**: a strict parse lists
  `cardinal_number` and `yes_or_no` columns under `Unchecked::DomainCheck`,
  where it listed them as of an undeclared type.

## Negative results

- **No fixture holds such a column**, so neither pinned digest moved
  (`persisted_index_is_pinned_to_the_format_version`,
  `golden_order_is_pinned_to_the_format_version`), only the version beside
  each. `crates/pgdt-query/tests/run_reads.rs`,
  `an_information_schema_domain_reads_as_its_base_type`, holds a table made
  from `information_schema.columns` as 17.11's `--inserts` writes it
  (observed for I104), a hand-written `B''` string among its values, against
  the `COPY` block of the same rows.
