//! What every other `pgdt-*` crate reads and nothing else owns: the error
//! type, the `introspect` hooks, the SQL identifier rule with a type name's
//! canonical form, the `COPY` text format, a block's header, a position in a
//! dump, a column's class for an `INSERT`'s bare number and bit-string
//! constant, and a byte amount as a user writes and reads one
//! (`docs/design/decisions.md`, "D68").
//! The error type names no dependency's error; a dependency's is a cause it
//! carries opaquely (D74).

#![cfg_attr(not(feature = "introspect"), forbid(unsafe_code))]

mod amount;
mod bare_number;
mod bit_string;
mod copy;
mod error;
mod header;
mod identifier;
pub mod instrument;
mod position;
mod repeated;

pub use amount::parse_bytes;
pub use copy::{
    COPY_BLOCK_TERMINATOR, LINE_BOUND, escape_field, is_terminator, parse_copy_header,
    split_fields, unescape_field,
};
pub use error::{
    AllowanceFrom, ArchiveRefusal, Error, Holding, LineOf, NotWhole, OtherWriter, RowEndingRefusal,
    Unpaired, Unusable,
};
pub use header::BlockHeader;
pub use position::{ChunkPlace, EntryName, Position};

pub type Result<T> = std::result::Result<T, Error>;

/// What a crate above reaches that is not this crate's API: public only
/// because a crate boundary forced it, and named here so a caller reaching
/// past the API names the word.
pub mod internal {
    pub use crate::bare_number::{BareNumber, NUMERIC_DSCALE_MAX, NUMERIC_INTEGER_DIGITS_MAX};
    pub use crate::bit_string::BitString;
    pub use crate::copy::{
        MAX_COPY_DATA_DISPLAY, PRINTOUT_ESCAPED_BYTES, RawField, RawRow, RowSplit, Unescape,
        Unescaped, delimiters, hex_val, printout, printout_head, unescaped, validated_prefix,
    };
    pub use crate::error::{OVERWRITE_WAYS_OUT, catalog_fault, chunk_list};
    pub use crate::identifier::{Cursor, canonical_type_name, parse_type_name};
    pub use crate::instrument::behind::{behind_begun, behind_crossed};
    pub use crate::instrument::decode::DecodeCounter;
    #[cfg(feature = "introspect")]
    pub use crate::instrument::evaluation::{evaluated_row, timed_span};
    #[cfg(feature = "introspect")]
    pub use crate::instrument::factor::factor_planned;
    #[cfg(feature = "introspect")]
    pub use crate::instrument::lines::line_moment;
    #[cfg(feature = "introspect")]
    pub use crate::instrument::placement::{
        PLACEMENT_TARGET, Reader, Scanning, Writing, Wrote, released, scanning, writing,
    };
    #[cfg(feature = "introspect")]
    pub use crate::instrument::slots::{SlotWait, slot_charged, slot_uncharged, slot_wait_began};
    #[cfg(feature = "introspect")]
    pub use crate::instrument::statistics::statistics_loaded;
    pub use crate::instrument::statistics::{
        StatisticsScope, growth_charged, statistics_account_updated,
    };
    pub use crate::repeated::Repeated;
    pub use crate::{row_evaluated, timed};
}
