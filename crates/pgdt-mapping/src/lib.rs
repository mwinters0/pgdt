//! The mapping pass (`docs/design/decisions.md`, "D68"): a map extended from
//! its frontier with its observers attached, a block's interior split among
//! workers, the whole-file map and the back-fill, and what a pass gathers —
//! statistics, and a strict parse's check — and what holding it costs. Names
//! Arrow's `DataType` and builds no array (D74).

#![forbid(unsafe_code)]

mod backfill;
mod context;
mod forward;
mod interior;
mod open;
pub mod statistics;
mod whole_file;

pub use statistics::gather::strict::{
    StrictUnchecked, UncheckedBound, UncheckedCheck, UncheckedColumn, strict_unchecked,
};
pub use whole_file::{MapRun, StoppedIn, map_file};

/// What a crate above reaches that is not this crate's API: public only
/// because a crate boundary forced it, and named here so a caller reaching
/// past the API names the word.
pub mod internal {
    pub use crate::backfill::{UnreadRun, backfill_one, read_unread, reread_rows};
    pub use crate::context::{Carved, PassContext, ReadContext};
    pub use crate::forward::{MapStop, Target, map_forward, splice};
    pub use crate::interior::width::Width;
    #[cfg(feature = "test-support")]
    pub use crate::interior::width::{StatedClock, laps_timed_by};
    pub use crate::open::{
        OpenBlock, OpenRun, OpenRunPiece, Pass, Policy, Reread, groups_start_on, open, open_run,
    };
    #[cfg(feature = "test-support")]
    pub use crate::statistics::gather::one_group_bounds;
    pub use crate::statistics::stored::{
        believed_under, declared_column, dictionary_holds_field_text, keeps_sums,
        stored_bounds_kinds, stored_resolution,
    };
}
