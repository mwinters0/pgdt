//! What the library can tell an instrumented binary about its own work: which
//! allocations are statistics, how often a read began decoding a block, how
//! many decodes a compressed first pass began behind its frontier,
//! where a dynamic filter's row evaluation spends its time, the factor a
//! query's plan settled, when a held line's draw is admitted and returned,
//! how a pooled read waited for its slot, and where each chunk a reader
//! scans was written and scanned.
//!
//! **Off by default and compiled out of every build that does not ask.** The
//! `introspect` feature turns it on, and only a binary's own `introspect`
//! feature does — `pgdt`'s, which turns on `datafusion-cli-pgdump`'s for
//! `sql` (`docs/design/decisions.md`, "D13"): without it, `StatisticsScope` is
//! an empty guard, [`timed!`](crate::timed) is what it wraps beside its part
//! evaluated and dropped, [`row_evaluated!`](crate::row_evaluated) what it
//! wraps and nothing more, and every function recording or reading a figure
//! either absent or doing nothing.
//! The library still installs no allocator; the binary's counting allocator
//! calls `allocated` and `freed`, and this module decides what counts.
//!
//! Each child is one concern whole: what an instrumented binary reads, which
//! this module re-exports, and the hooks a crate above calls to record it,
//! which `internal` re-exports — `decode`'s count, which a test reads rather
//! than a binary, among them — but `allocated` and `freed`, which this module
//! re-exports for the binary's allocator.

pub(crate) mod behind;
pub(crate) mod decode;
pub(crate) mod evaluation;
pub(crate) mod factor;
pub(crate) mod lines;
pub(crate) mod placement;
pub(crate) mod slots;
pub(crate) mod statistics;

#[cfg(feature = "introspect")]
pub use behind::{BehindReading, behind_reading};
pub use evaluation::EvaluationPart;
#[cfg(feature = "introspect")]
pub use evaluation::{EvaluationReading, evaluation_reading};
#[cfg(feature = "introspect")]
pub use factor::factor_reading;
#[cfg(feature = "introspect")]
pub use lines::{LineEvent, LineMoment, observe_lines};
#[cfg(feature = "introspect")]
pub use slots::{SlotPool, SlotReading, slot_reading};
#[cfg(feature = "introspect")]
pub use statistics::{StatisticsReading, allocated, freed, statistics_reading};
