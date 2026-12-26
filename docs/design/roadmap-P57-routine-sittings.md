# P57 — Readings compared across sittings, so a few figures can be sat routinely

**Specified**, grilled with the maintainer 2026-12-23. Its checklist is written into `STATUS.md` when it is taken up,
after P53.

## What it does, and why

A figure is held to a change today only by sitting both builds, interleaved rep by rep, in one sitting
([`measurements.md`](measurements.md), "The apparatus", "A comparison gating a change between two builds"). With the
declared paths most figures share, a phase's wrap sits nearly the whole register twice, which holds the machine for most
of a day, so figures are left red between wraps. P57 compares a sitting's readings with an earlier sitting's on the
same machine, so a few figures can be sat routinely, and the two-build sitting is kept for the figures that comparison
flags. It reverses the apparatus's "*Rejected:* the change's sitting held to an earlier sitting's range": that reading
holds a cell to complete separation, where this one holds a figure to its regime's drift.

It runs after P53: the archive arc's phases sit their gates by the arc's own rule, two builds against the commit before
P56, which needs no reading kept between sittings ([`roadmap.md`](roadmap.md), "The archive arc").

## Settled

- **No reading is compared across machines.** A machine is the app-specific hash of `/etc/machine-id` (the id itself
  is not published, its manual asking for that), its CPU model, its core count and its total RAM. Kernel, glibc and OS
  versions are recorded beside each reading and are not part of the identity: an upgrade's effect is what a
  comparison on one machine reads. *Rejected:* the hash alone, which a CPU or memory swap keeps; the hostname.
- **A figure's reference is its published table** in `measurements.md`, whose marker names the machine beside the
  commit. A sitting the comparison passes publishes, and is the next reference; a table from another machine is none,
  the first sitting there making one. *Rejected:* a sitting's `raw.json` under `runs/`, which is this machine's alone
  and goes when `runs/` is cleaned.
- **A small unexplained gain is accepted; a loss past the threshold is sat again.** The threshold is per regime (cold
  device-bound, cold NVMe, warm, parallel), read off `session-drift` re-taken under today's apparatus
  ([`measurements.md`](measurements.md), "What a session's own drift costs, measured rather than asserted"), about 1%
  where the drift allows it. A figure is tested by the median change of its cells, and a cell past its regime's floor
  is flagged alone. *Rejected:* one flat 1% per cell, which the drift between two sweeps of one binary passes in about
  half the warm cells.
- **Sat again is a two-build `--baseline` sitting of the flagged figure**, against the commit its reference was taken
  at: a cell separating slower is held by the gate's rule ("A gate holds every cell to the change"); none separating,
  the new reading is the reference. *Rejected:* the one-build sitting again, whose drift can repeat.
- **An anchor stands beside the rolling reference**, held to 5%, so losses each under the threshold cannot add up
  unseen. A figure's anchor is the tree's reading in the last two-build sitting that did not separate it slower, and
  only such a sitting moves it. An anchor's cell medians are committed beside its table, which a later sitting replaces.
  A wrap then sits two builds only for the figures an anchor flags. *Rejected:* the creep left to a wrap's whole
  two-build gate, which is the cost P57 removes; a reference that never rolls, every sitting held to one reading until a
  two-build sitting replaces it.
- **Every sitting but an `--alone` one publishes figure by figure**, each figure sat with those whose readings it
  shares, so none is short of its set. The whole-document session stamp retires: each table's marker names its commit
  and machine, which `--stale` reads figure by figure. A two-build sitting publishes the tree's arm, a figure's in no
  borrow edge ahead of this phase ([`measurements.md`](measurements.md), "The apparatus", "A comparison gating a change
  between two builds"), and moves the anchor where it confirms. *Rejected:* the stamp and partial-sitting markers
  kept, the machine added, a stamp no longer naming one commit once sittings are small.
- **A routine sitting is launched by `/gosub` at its natural stop**, its round cap or no work left to take, and runs
  until it ends or the maintainer has it stopped, which they mostly will: so no time box, and the figures go in the
  order of what is most urgently owed, most stale or most likely moved by the work just landed. A stopped sitting keeps
  what it finished ([`measurements.md`](measurements.md), "The apparatus", "A sitting keeps each figure as it
  finishes"). *Rejected:* each landing sitting the figures it made stale, today's halt a slice at a time; a nightly
  timer, which collides with an unattended loop; a time box of hours, still too long to be routine.
- **Urgency is the count of commits since a figure's reference that moved a path it declares**, highest first, a tie
  to the cheaper figure by its last sitting's duration: one count is both how stale a figure is and how likely the work
  just landed moved it, and a long figure kept being touched keeps climbing. *Rejected:* that count over a figure's
  duration, which starves the long figures the source layer's phases move most; the oldest reference first.
- **A flagged figure is sat with two builds at once**, the sitting's next figure, its baseline built once a sitting; it
  is not published until settled, its reference standing and the flag recorded. *Rejected:* first in the next routine
  sitting, or a session's call, either leaving work to land on a possible loss for days.
- **Whoever ends a sitting folds it**: the agent stopping it at the maintainer's word stops it, folds what it finished
  and commits; one that ran to its end is folded by the next `/gosub` or `/go` at its first step, before any work. A
  figure still flagged is recorded as owed. *Rejected:* the next session's first step alone.
- **A `/sitting` skill holds an agent's part of a sitting**: launching, stopping and folding it, invoked by `/gosub`
  at its natural stop and at its first step, and by the maintainer when the timing suits.
- **The rules are the apparatus's, the mechanics `measure.py`'s, the procedure the skill's.** `measure.py` orders a
  routine sitting, screens each figure against its reference and anchors, sits a flag again with two builds and keeps
  each figure as it finishes. `/sitting` launches one from a clean tree, detached, with its `HANDOFF.md`, watched to its
  first timed reading; `/sitting stop` stops it by process group, folds and commits; `/sitting fold` folds one that
  ended. A wrap's sitting is `/sitting` with the anchors' test, two builds sat only for what an anchor flags. The skill
  cites "The apparatus" and restates none of it; `CLAUDE.md`'s "Long-running processes" points at it for any sitting.
  *Rejected:* the order and the screen as prose an agent applies by hand, which nothing checks.
- **A gain whose answers, readers and windows hold is accepted** and is the reference, the anchor unmoved: it did the
  same work, and one that was the environment's reads as a loss when it reverses, settled by two builds. *Rejected:* a
  gain past its regime's floor sat with two builds, spending a sitting on good news; any gain unchecked.
- **The comparison is proved before it is trusted**: a third sitting of the binary `session-drift` is re-taken on,
  screened against the second, flags at most about one figure in 20, its thresholds tested off the pair they were read
  from (`.claude/skills/evidence/SKILL.md`); past that the rule returns to the maintainer. *Rejected:* the fit alone.
- **It is a phase**: it changes standing apparatus rules and spans more than a session. *Rejected:* out-of-band rows;
  folding it into P50, whose mechanisms are the archive's.

## Open

Read again with the maintainer when the phase is taken up, before its checklist is written.

- **Whether the screen resolves what "Settled" asks of it.** The `da05a72` pair of sweeps `session-drift` is read off
  (`runs/measure-20260928T203548`, `…T222848`), put to this spec's own test, the median change of a figure's cells on
  the shipped binary, has 7 of 25 figures slower by more than 1% and 4 moved by more than 3%, `scan-throughput-warm`
  by 8.6% and `predicate-terms` by 6.8%, both following the `control` file's warm floor. It is one pair under
  September's apparatus, and what a figure read against its co-measured floor shows is unread.
- **Whether the evidence comes first**: slices 2 and 4 ahead of slice 1, which gives up the session stamp before the
  comparison is proved, and over which figures they are sat.
- **What the archive arc leaves of it**: a two-build sitting already publishes a figure in no borrow edge
  (`Config.unpublishable_reason`), the seven in a borrow edge waiting on this phase; what a phase sits once the arc's
  exception ends ([`roadmap.md`](roadmap.md), "The archive arc"); and what P58 needs of a routine sitting ("P58").
- **How many pairs settle a flag.** Three do not near 5%: two gzip cells of an arc sitting moved inside it at five and
  six runs a build (`runs/p50.14-causes-20261225/`).
- **What of a machine its identity leaves out.** The identity settled above names no storage device, though a cold
  figure's rows are the device's: a disk replaced under the same CPU and RAM keeps the identity and moves every cold
  reading.
- **A regime names a role and is titled as a device.** "Cold, SATA SSD" is whatever `PGDT_MEASURE_CACHE_DIR` sits on,
  an NVMe on the second machine, so its table there would say what it did not read.
- **Two constants are one machine's topology**: the thread counts `gzip-first-pass` sweeps (`shapes.GZPASS_PHYSICAL`,
  `GZPASS_LOGICAL`) and the L3 groups `--pin-cpus` spans (`machine_state.PIN_GROUP_COUNT`). The second machine has 8
  cores in two groups, so neither holds there.

## Where it lives

- **A machine's identity is the apparatus's**, in `measurement/machine_state.py` (`concepts.md`, "The apparatus").
- **Urgency is staleness's**, `measurement/staleness/urgency.py`, counting the commits `--stale` already reads.
- **References, anchors and the screen are a sitting's record's**, a new `measurement/screen.py` beside
  `separation.py` and `drift.py`, reading a table's and its anchors' medians from `measurements.md`'s markers and the
  thresholds from `session-drift`; `emit.py` writes the markers and `check.py` reconciles them.
- **The routine sitting is the session's**, a new `measurement/routine.py`, dispatched by `measure.py --routine`.
- **`/sitting` is `.claude/skills/sitting/SKILL.md`**, which the concept map does not hold.

## What is checked

- Each new module's own `test_*.py` over synthetic readings and history: the screen's flags and gains in each regime,
  urgency off a made-up commit history, the machine's hash, an anchor's medians written and read back.
- `--check` refuses a published table whose marker names no machine, or no anchor where one applies.
- ***Must pass***: the A/A below flags at most about one figure in 20.

## Slices

Evidence first; each slice rewrites its own part of "The apparatus" as it lands.

1. **A reading's machine**: recorded with every reading and in every table's marker, required by `--check`; the
   session stamp given up for each figure's marker.
2. **`session-drift` re-taken**: two sittings of one binary back to back under today's apparatus, each regime's
   threshold read off them.
3. **The screen**: a sitting read against each figure's reference and anchors, an anchor's medians committed in its
   marker; seeded from P53's sitting, the arc's whole gate ([`roadmap.md`](roadmap.md), "The archive arc"), its tree's arm
   each figure's anchor. That sitting predates slice 1 and names no machine: the seeding states the machine it was
   taken on, and seeds nothing where the machine has changed since. A figure whose cell it separated slower seeds no
   anchor, and a figure it did not take none.
4. **The A/A**: a third sitting of that binary screened against the second.
5. **The routine sitting**: `--routine` in urgency order, each figure screened as it finishes, a flag sat with two
   builds at once, published figure by figure.
6. **`/sitting`**: the skill, `/gosub` and `CLAUDE.md`'s "Long-running processes" pointing at it.
