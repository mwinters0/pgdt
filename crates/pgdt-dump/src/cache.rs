//! On-disk structure cache: a serialized [`DumpIndex`](pgdt_model::DumpIndex), colocated with the
//! dump file by default or at an explicit path
//! (`docs/design/decisions.md`, "The compressed source and the cache").
//!
//! **A cache that cannot be used is refused, not scanned over**
//! (`docs/design/decisions.md`, "D20"): one that is another file's, another
//! build's, or damaged is almost always a user's accident — the wrong path, or
//! a file that changed — so an open ([`CacheMode::open`]) answers
//! [`Error::CacheUnusable`](pgdt_core::Error::CacheUnusable) before the dump
//! is read past its magic, a directory's table of contents or a fetched zstd
//! dump's seek table, where its origin answers a probe, and before it is scanned where not, naming which of those it is ([`Unusable`]). [`CacheMode::with_overwrite_unusable`] opts into
//! starting cold and replacing it instead, for a source whose file is replaced
//! under a stable name; a file pgdt did not write, at either of a cache's two
//! paths, is refused whatever is asked. Only a missing cache starts cold unasked. Writing is not
//! best-effort either: [`CacheWriter::save`] propagates I/O failures rather than
//! silently degrading every future run of the same command back to a full
//! scan.
//!
//! **A cache is two files until a run finishes its map, and one after, until
//! a later run saves over it**: the file at its path, which holds each
//! checkpoint's window, written once, and beside it the journal, which each
//! save appends what it learned of the map to, until a run's last save writes
//! the map inside ([`CacheWriter::finish`];
//! `docs/design/decisions.md`, "D114", "D318").
//!
//! **One run writes a cache at a time**, by the kernel's lock on its file
//! ([`CacheWriter`]; `docs/design/decisions.md`, "D317"): another is refused,
//! or goes on and saves nothing.
//!
//! **The dump file's identity is checked, not assumed**
//! (`docs/design/decisions.md`, "D21"). Every cache records the source's
//! *stored* size and modification signal as observed at save time — bytes on
//! the device, not the addressable (possibly decompressed) length — and, for a
//! source that was fetched from somewhere, **where it came from** and the
//! server's entity tag
//! (`docs/design/decisions.md`, "D87"); a load
//! re-observes the live source and compares. A stored-size mismatch means
//! every byte offset in the cache could be wrong, so the cache is unusable.
//! Neither weak signal invalidates it by default: they are surfaced on
//! [`LoadedCache`] as a [`WeakIdentity`] and an [`OriginMatch`], and a load
//! through [`CacheMode`] turns each into a warning on the loaded index,
//! recomputed on every load and never persisted. A caller that asked for
//! [`StrictIdentity::time`] or [`StrictIdentity::location`] is refused
//! instead.
//!
//! **Two different questions hide under one word.** *Between* runs a moved,
//! copied or touched dump is a different weak identity holding the same
//! bytes, which is what the advisory default is right for. *During* a run a
//! source whose identity changes is bytes moving underneath a read that has
//! already returned some of them, which no answer survives — so that is an
//! error under every selection but `none`, which only warns, and
//! [`SourceWatch`] is the mechanism.
//!
//! **A caller opens a source through its cache** ([`CacheMode::open`]),
//! every step of that protocol in one call; a caller with no source reads the
//! cache alone ([`OfflineCache`]).
//!
//! The comparisons, and which signals bind, are `identity`'s; the file's
//! format and what a read of it finds, [`file`]'s; a cache read against its
//! source and written beside it, `store`'s; how a caller asks for the
//! cache handled, `mode`'s; the open, `open`'s; and who may write the cache,
//! `writer`'s.

pub(crate) mod file;
pub(crate) mod identity;
mod mode;
mod open;
pub(crate) mod store;
mod writer;

pub use self::file::{CacheEnvelope, CacheStatus, CompressionShape, LoadedCache};
pub use self::identity::{OriginMatch, SourceWatch, StrictIdentity, WeakIdentity};
pub use self::mode::{CacheMode, OfflineCache};
pub use self::open::{Held, Opened};
pub use self::store::colocated_path;
pub use self::writer::CacheWriter;
pub use pgdt_core::internal::OVERWRITE_WAYS_OUT;
pub use pgdt_core::{Unpaired, Unusable};
