//! **What the cache persists, and nothing else**: the serde shapes a
//! [`crate::DumpIndex`] is saved and loaded as — the spans and their blocks,
//! the preamble's declarations, a block's census and statistics, and the
//! TimescaleDB catalog rows it records — all but a block's header,
//! `pgdt_core::BlockHeader`, which the scanner builds below this crate and a
//! block holds as it is. **An edit here, or to that header, is the edit that
//! asks whether [`crate::CACHE_FORMAT_VERSION`] bumps**, though not the only
//! one: a new way of choosing what an unchanged field holds asks it too,
//! wherever that rule lives, as the constant's doc says.
//!
//! What reads, builds or concludes from these shapes sits beside this tree,
//! an impl on a persisted type included, but for a test of its own variant,
//! the words naming it (`insert::Construct::describe`) or a conversion into
//! it: the walks over the catalog, the
//! contracts over a block's rows, the diagnostics and TimescaleDB's recipe.
//! A persisted type's field is private to the crate where its meaning is read
//! only through a method beside it.
//!
//! A module tree, not a crate: no layering rule needs the shapes apart from
//! what reads them (`docs/design/decisions.md`, "D68"), and
//! `persisted_index_is_pinned_to_the_format_version` catches a bump a fixture
//! shows. So a shape's doc links to its reader beside the tree, against the
//! module edges.

pub(crate) mod block;
pub(crate) mod catalog;
pub(crate) mod insert;
pub(crate) mod span;
pub(crate) mod statistics;
pub(crate) mod timescaledb;
