# P42 inbox — facts filed for its grilling

Evidence found in earlier phases that P42 (`--format=directory` and
`--format=tar`) will need. **This is a queue, not a document**: when P42 is
grilled, walk every entry, fold it into the spec or discard it as stale, and
delete this file. See `docs/process.md`, "Inboxes: facts filed by
destination".

Each entry says what the fact is, why *this* phase cares, and where it came
from — go re-check the origin rather than trusting an entry that has aged.

---

## Every source sizes itself as the run's only source

**Fact.** `DecodeBudget` apportions the whole stated budget to its own pools
(`source/compressed/blocks.rs`), and a gzip first pass spawns up to `jobs − 1`
tasks (`source/compressed/first_pass.rs`). Each source answers for its own defaults
(`roadmap.md`, "A default runs as fast as the allocation permits"), as though
it were the only one.

**Why P42 cares.** A directory archive opened as N whole-file sources would
make N claims on `--jobs` and `--memory`. The source layer presenting many
files, which this phase owns, decides who apportions the run's allocation
among them. The aggregate behaviour is inferred from the per-source sites, not
observed.

**Origin.** An architecture review at `ec20c8fd`, 2026-11-20. *Contingent on*
`crates/pgdt-io/src/source/compressed/blocks.rs`.

## A tar member resolves only by walking headers through the decompressed stream

**Fact.** tar carries no index: a member's name resolves only by walking
512-byte headers through the uncompressed stream, so over a compressed tar
every lookup is a decode up to the member, on a koji-sized file a whole one. A
member's data is contiguous once found, so a read inside it is a positioned
read at the member's offset and nothing else changes; what costs is finding
it, so a reader persists a member index, as `pgdt-xz-seek` has its seek table
persisted (`decisions.md`, "D18").

**Why P42 cares.** A tar archive is P42's to read, and `pg_dump
--format=tar` refuses compression, but a user's `dump.tar.xz` is a tar read
through `.xz`. Whether P42 reads one, and if so where its member index lives —
the cache, beside the seek table — is this phase's to decide knowing the walk
is a decode, not a read.

**Origin.** `xz-seek`'s sketched `P5`, harvested 2026-12-02.
