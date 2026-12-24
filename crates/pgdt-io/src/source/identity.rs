//! What identifies a dump: its size as stored and its modification time, where
//! an object was fetched from and its entity tag, and whether anything during
//! a run can tell it changed ([`Identity`], `docs/design/decisions.md`, "D21",
//! "D87"). Answered by what the dump's bytes are stored in, the local file or
//! the remote object, and asked of the opened dump
//! ([`OpenedDump::identity`](crate::OpenedDump::identity)).

use std::future::Future;
use std::pin::Pin;
use std::time::SystemTime;

use pgdt_core::Result;

/// **What identifies the dump a source reads**, whatever is compressed or
/// framed inside it: a cache records it, and a run's watch compares it as it
/// reads (`docs/design/decisions.md`, "D21").
///
/// A directory archive's is its `toc.dat`'s, each of its files being
/// identified by itself
/// ([`DirectoryFiles::identified`](crate::DirectoryFiles::identified), "D310").
pub trait Identity: Send + Sync {
    /// Last-modified time, if there is one — `object_store`'s
    /// `head` carries this too. `None` rather than an error where there
    /// genuinely is no notion of one; the structure cache treats an absent
    /// mtime as nothing to compare against rather than as a mismatch, except
    /// under `pgdt_dump::cache::StrictIdentity::time`, where a dump that can
    /// offer no such signal is refused. See
    /// `docs/design/decisions.md`, "D21".
    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>>;
    /// Bytes as stored on the device — what a `stat` reports, live where the
    /// file is local — as opposed to
    /// [`ByteRangeSource::extent`](crate::ByteRangeSource::extent)'s
    /// addressable (possibly decompressed) length, and never the compressed
    /// length an index states. This is the structure cache's staleness check.
    /// See `docs/design/decisions.md`, "D21".
    fn stored_size(&self) -> Pin<Box<dyn Future<Output = Result<u64>> + Send + '_>>;
    /// Where the dump was fetched from and which version of the object is
    /// being read — the half of a cache's identity a dump reached over a
    /// network has and a file does not
    /// (`docs/design/decisions.md`, "D87").
    ///
    /// **`None` is a statement, not a gap**: a local cache records no origin,
    /// because its default path sits *beside* the dump, so the pairing is the
    /// filesystem's rather than a name we derived, and
    /// `pgdt_dump::cache::StrictIdentity::location` binds nothing there
    /// (`docs/design/decisions.md`, "D87").
    fn remote_identity(&self) -> Option<RemoteIdentity> {
        None
    }
    /// Whether a dump that changes under an in-flight read must fail this
    /// run — announced by `pgdt_dump::cache::SourceWatch` as it opens, for a
    /// transport that enforces it at a finer cadence than the watch's own.
    ///
    /// **Advisory, and it defaults to doing nothing**: a local file is
    /// re-checked by the watch itself, which holds the same answer. A
    /// transport whose server can do the comparing pins the object on every
    /// request instead, and this is the only thing that turns that off
    /// (`docs/design/decisions.md`, "D21").
    ///
    /// **It is announced late, so the default must be the binding one.** A
    /// read taken before the watch opens — an origin probe, a cache claim —
    /// has never heard it.
    fn hint_in_flight_identity(&self, _binds: bool) {}
    /// Why nothing during a run can tell this dump changed under it, or
    /// `None` where something can — asked by
    /// `pgdt_dump::cache::SourceWatch::require_checkable`, which refuses a run
    /// binding the in-flight identity over a dump answering `Some` before it
    /// reads anything
    /// (`docs/design/decisions.md`, "D21").
    ///
    /// **The default is `None`: the watch's own re-read is the check**, which
    /// holds wherever [`Identity::stored_size`] and [`Identity::modified`]
    /// answer live. One whose two answers are frozen at open, and that cannot
    /// have its reads compared some other way, is the one that must say
    /// otherwise — the sentence it returns is the refusal's reason, naming
    /// what is missing rather than the source.
    fn in_flight_unchecked(&self) -> Option<String> {
        None
    }
}

/// Where a dump was fetched from and which version of it is being read:
/// [`Identity::remote_identity`]'s answer, and the two fields a
/// remote cache records that a local one has no equivalent of
/// (`docs/design/decisions.md`, "D87").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteIdentity {
    origin: String,
    etag: Option<String>,
}

impl RemoteIdentity {
    /// Build one from where the object is and what the server called this
    /// version of it.
    pub fn new(origin: impl Into<String>, etag: Option<String>) -> Self {
        Self { origin: origin.into(), etag }
    }

    /// Where the object was fetched from: its URL without the query, the
    /// fragment and any username and password, so a presigned URL's signature
    /// is in no cache and the object signed again is the same origin. Two
    /// objects a query alone tells apart are then one origin
    /// (`docs/design/decisions.md`, "D87").
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// The server's entity tag for this version of the object, `None` where
    /// it sent none. Opaque but for a weak tag's `W/`: it is compared, never
    /// otherwise parsed.
    pub fn etag(&self) -> Option<&str> {
        self.etag.as_deref()
    }
}

/// Whether an entity tag is weak: `W/`, case-sensitively, before the quoted
/// tag (RFC 9110, §8.8.3). `object_store` hands the header over verbatim.
pub fn is_weak_tag(tag: &str) -> bool {
    tag.starts_with("W/")
}
