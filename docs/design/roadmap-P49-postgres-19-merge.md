# P49 — what the merge to `main` allocates

Register entries P49 wrote on `he`, each under a `TBD<n>` until the merge gives it a number
([`roadmap-P49-postgres-19.md`](roadmap-P49-postgres-19.md), "How this phase runs"). For each: move its text to the
register it names, allocate the next number there, move that register's watermark, and replace the `TBD<n>` wherever
`rg -w 'TBD<n>'` finds it. Delete this file at the merge.

It holds none now. The next free is `TBD2`.
