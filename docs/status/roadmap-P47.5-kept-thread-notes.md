# P47.5 — the kept thread lifted: notes

What the reader rows, `47.7` to `47.10`, inherit from the kept thread's move
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"The fix" and "Where it lives").

## What landed

**The kept thread is `pgdt-io`'s `kept.rs`**, a module of its own under "Memory
and parallelism" ([`../design/concepts.md`](../design/concepts.md)), and the
gzip first pass holds one as before: the same `Kept`, the same channel, parked
task and shutdown (RT28), its tests moved beside it unchanged. A holder now
names its thread, `Kept::new(whose)`, for a panicking job's error alone; the
first pass's name keeps that error's wording as it was, and the panic test pins
the wording.

## What the reader rows inherit

- **`Kept` is `pub(crate)`.** Nothing above `pgdt-io` names it yet, so no
  export was added; the first row using it from `pgdt-mapping`, `pgdt-dump` or
  `pgdt-query` exports it through `pgdt_io::internal`, the crate's word for
  what a crate above reaches past its API.
- **A job is an owned `'static` closure answered through `run`**, so a job
  borrows nothing of its reader: state a reader carries from job to job moves
  into each job and back out with its answer, or is shared. That is the shape
  each reader row designs its jobs to.
- **One thread a holder, ended by `retire` or by dropping the holder**, a later
  job starting another; a runtime shutting down ends it too, under either
  flavour, so a reader dropped mid-scan under `sql` holds no shutdown up.

## For the gate

**`47.3`'s baseline leg is the commit this slice's commit sits on**, `47.5`
being P47's first fix row ("The gate": "the commit before P47's first fix
row"). Nothing in this slice was timed or read through the placement
instrument: the frontier's thread is the one it was, and the gate's sitting
prices the rows together.
