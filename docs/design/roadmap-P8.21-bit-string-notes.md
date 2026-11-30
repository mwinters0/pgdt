# P8.21 — A bit-string constant assigned as the server assigns it: notes

Slice 21 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), whose rule is
that spec's "Which statements are read", and whose source reading is I103. No
format change: the class is founded from the DDL at each run's first tuple,
never persisted.

## What the next slices inherit

- **A run column carries two classes**: `DeclaredColumn::bits`, a
  `pgdt_core::internal::BitString` — `Digits`, `Refused`, `Unread` — beside
  its `BareNumber`, named by `pgdt_codec::internal::bit_string` and attached
  in `pgdt-mapping`'s `open_run`. A no-DDL column is `Digits`, as it is
  `Text` for a bare number.
- **One resolver names what a declared type is to any assignment**:
  `bare_number.rs`'s `assignee`, through domains, an array, an enum, a
  composite and a range refused, a base type, a shell and an undeclared
  qualified name unread, a built-in by its name. Both classes map it, so a
  third constant kind would too.
- **The transcoder's `assign_bits`** writes `bit_out`'s digits where its
  class takes the constant and `bit_in` reads it, and its spelling with its
  field refused otherwise, so it travels as a refused bare number does:
  raised as its statement closes, recorded under `ignore`, apart in a `\v`
  statement. A sink keeping no row writes no digits but still validates
  them.
- **`OFFSET_CUT_BYTES`' premise is tested over written rows**:
  `crates/pgdt-query/tests/run_reads.rs`,
  `no_written_value_grows_an_offset_past_its_tuple`, every form a row grows
  by into a `bytea`, two arrays, an enum, a composite and a range holding a
  `bytea`, and a multirange, each offset buffer's growth held to its token.
  It fails with every column classed `Digits`, as before this slice.

## Negative results

- **An `X''` string with a digit `bit_in` refuses is a refused field, not
  `Construct::Literal`**: the server's lexer reads any content between the
  quotes (`xhinside`), and `make_const`'s `bit_in` refuses it, failing the
  statement, as a bad `B''` digit does. So is a hex spelling past
  `VARBITMAXLEN / 4` digits (I73).
- **A bit-string constant in a column whose type's casts are unread** — a
  base type, a shell, an extension's such as `citext` — refuses its row as
  our shortfall (`Construct::Assignment`), where it was written as digits
  before; the P8 spec, "Which statements are read", holds the call.
- **No written offset-bounded value outgrows its token** once a bit string
  is refused there: a bare number is refused in each of those types, and
  every string spelling's doubled bytes are undone by `COPY`'s unescape
  before the value's own input reads it.
- **`bytea`'s escape input refuses a raw tab** where `byteain` reads one:
  D55's unparsed spellings, met by the premise test and counted as a refusal
  there; not this slice's to change.
