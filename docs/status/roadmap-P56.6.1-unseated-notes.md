# P56.6.1 — A mismatched owner by contract or by the suite alone: notes

What the next slices inherit. The spec is [`../design/roadmap-P56-one-owner.md`](../design/roadmap-P56-one-owner.md),
"Settled"; "D327" ([`../design/decisions.md`](../design/decisions.md)) is rewritten to it.

## What is there to build on

- **A fresh owner for any source is `OwnedSource::unseated`**, behind `pgdt-io`'s `test-support` (and its own
  `cfg(test)`): no build without that feature can pair a source with an owner it was not built over but by breaking a
  stated contract. Its callers are the fixtures' `Oracle` impls and the interior tests' `ShortPool`.
- **Two doors stay open on a contract their rustdoc states and nothing checks**: `Ownerless`, whose implementor
  promises it reads through no source of ours built over an owner, and `wrap`/`wrapped`, whose caller promises the
  wrapper reads through the source it is handed. Every `Ownerless` impl in the tree keeps it: the compressed, fetched
  and remote sources, the first pass, and the suite's in-memory sources (`BareSource`, `ParkCounting`, `InMemory`,
  `Counting`, `LiveReads`, `Announced`).
- **Whether an embedder may implement a source at all** is the public-surface sweep's
  ([`../design/roadmap.md`](../design/roadmap.md), "Future — wanted, unscheduled"); `Ownerless` is its one door.

## What 56.4 meets

- **A compressed source turning `BuiltOver`** drops its `Ownerless` impl, which then no longer promises anything of it;
  `ShortPool` needs nothing, its pairing already naming why its runs seat no pool of its file.
