//! The remote source, over `object_store`'s HTTP backend; what an
//! [`Origin`] needs to name one; and opening a remote origin — recognising
//! its compression, the seek-table walk an uncached `.xz` pays, announced
//! before it starts, and the first pass an uncached gzip, lz4 or zstd file is
//! read by.
//! Everything here is behind the `http` feature.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use std::time::{Duration, UNIX_EPOCH};

use bytes::Bytes;
use object_store::ObjectStore as _;
use tokio_util::sync::CancellationToken;

use pgdt_core::{Error, Result};

use super::compressed::{
    CompressionIndex, Feed, FetchedCompressedSource, Format, GzipFirstPass, Lz4FirstPass,
    Skippable, WindowStore, ZstdFirstPass, fetch_zstd_table, walk_seek_table,
};
use super::identity::{Identity, RemoteIdentity, is_weak_tag};
use super::origin::{
    KnownCompression, Location, ORIGIN_LEADING_BYTES, Origin, OriginProbe, Recognized, Verdict,
    over_known_index,
};
use super::{ByteRangeSource, Extent, OwnedSource};

/// How long a remote request may go without delivering a byte before it is
/// abandoned.
///
/// **It replaces `object_store`'s *total* request timeout**, which limits link
/// speed rather than liveness: that one counts the response body, so a large
/// ranged GET over a slow-but-working link fails while still progressing. A read timeout resets as each piece of the body arrives, so a slow
/// transfer completes and only a dead connection fails; before the response's
/// headers it runs from the request's start, so a server taking longer than
/// this to answer fails too.
///
/// **Unmeasured, and chosen rather than tuned**: a link that has delivered
/// nothing for this long is not a slow link. The phase that tunes the network
/// is where a reading would replace it.
pub const REMOTE_READ_TIMEOUT: Duration = Duration::from_secs(30);

/// A URL and the client that reads it — an [`Origin`]'s remote half.
///
/// **The client is built once, here.** The probe and every later read go
/// through this one store, so they share a connection pool and cannot
/// disagree about timeouts or retries.
pub(super) struct RemoteObject {
    /// Whole, its query with it, which is what a request needs and nothing
    /// else may have: a cache records [`recorded_origin`]'s answer, and a
    /// message names [`shown_origin`]'s.
    pub(super) url: url::Url,
    store: object_store::http::HttpStore,
    /// What the probe's response said the object was: kept whole rather than
    /// projected, because the precondition every later request carries is
    /// built from the validators **as the server stated them**
    /// (`docs/design/decisions.md`, "D21"), and a date
    /// round-tripped through a [`SystemTime`] is a second spelling of one of
    /// them. Set by [`RemoteObject::probe`] only once it succeeds, which
    /// [`Origin::probe`] retries until one does, so a failed probe leaves
    /// nothing for a retried one's requests to pin against.
    meta: std::sync::OnceLock<object_store::ObjectMeta>,
}

/// The URL as a message names it, and nothing of the store, whose own `Debug`
/// prints the URL whole.
impl std::fmt::Debug for RemoteObject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteObject")
            .field("url", &shown_origin(&self.url))
            .finish_non_exhaustive()
    }
}

impl RemoteObject {
    /// Build the client for `url`, whose scheme [`Origin::remote`] has already
    /// accepted.
    pub(super) fn open(url: url::Url, read_timeout: Duration) -> Result<Self> {
        // Five client settings, three of them the crate's own: the retry
        // configuration, `http1_only` and the connect timeout are left alone,
        // `allow_http` follows the scheme the user typed — which is their
        // statement that plaintext is acceptable — and the request's timeouts
        // are ours.
        let options = object_store::ClientOptions::new()
            .with_timeout_disabled()
            .with_read_timeout(read_timeout)
            .with_allow_http(url.scheme() == "http");
        let store = object_store::http::HttpBuilder::new()
            .with_url(url.as_str())
            .with_client_options(options)
            .build()
            .map_err(|e| remote_failure(&url, &e))?;
        Ok(Self { url, store, meta: std::sync::OnceLock::new() })
    }

    /// The identity precondition a ranged GET carries, so that an object
    /// rewritten mid-scan comes back as a refusal instead of as bytes from
    /// two versions of the file mixed together
    /// (`docs/design/decisions.md`, "D21").
    ///
    /// **The server does the comparing**, which is why the cadence is every
    /// request here where it is every cache save locally: the check rides on
    /// a request the read was already making (D21).
    ///
    /// The entity tag is preferred, and `If-Unmodified-Since` is the fallback
    /// for a server that sends none **or only a weak one**: `If-Match`
    /// compares strongly (RFC 9110, §13.1.1), so a weak tag is refused by a
    /// server that follows the RFC however little has changed, and matched by
    /// one that does not — a pin whose answer is the server's reading rather
    /// than the object's. A `Last-Modified` this build reads as
    /// absence is not sent — `object_store` substitutes the epoch for a
    /// response that carries none (`docs/design/runtime-invariants.md`,
    /// "RT16"), and asking a server to confirm that nothing has changed since
    /// 1970 refuses every read. With neither usable the read goes unpinned,
    /// which a run binding the in-flight identity refuses before it reads
    /// ([`RemoteObject::unpinned`]).
    fn precondition(&self) -> object_store::GetOptions {
        self.meta.get().map(pinned_to).unwrap_or_default()
    }

    /// Why [`RemoteObject::precondition`] pins nothing, or `None` where it
    /// pins a read — read off the precondition itself, so the rule stays
    /// stated once. A source over this object freezes its size and
    /// modification time at the probe, so where nothing is pinned nothing in
    /// the run can see a rewrite ([`Identity::in_flight_unchecked`]).
    fn unpinned(&self) -> Option<String> {
        let pinned = self.precondition();
        if pinned.if_match.is_some() || pinned.if_unmodified_since.is_some() {
            return None;
        }
        let tag = self.meta.get().and_then(|meta| meta.e_tag.as_deref());
        Some(match tag {
            Some(_) => "the server states only a weak entity tag and no `Last-Modified`, so no \
                        read can be pinned to the version this run opened on"
                .to_string(),
            None => "the server states neither an entity tag nor a `Last-Modified`, so no read \
                     can be pinned to the version this run opened on"
                .to_string(),
        })
    }

    /// The object a request addresses: the store's own base URL with nothing
    /// appended, since the store was built from the whole URL. That is the
    /// form that **preserves a query string**, which is what lets a presigned
    /// URL work with no credential handling of our own.
    fn object(&self) -> object_store::path::Path {
        object_store::path::Path::default()
    }

    /// One ranged GET of the leading bytes, answering all three of the probe's
    /// questions: a 206 carries the object's **total** size in `Content-Range`
    /// and the response carries the validators beside it
    /// (`docs/design/runtime-invariants.md`, "RT13"). So the probe is one
    /// round trip, not a `HEAD` and a `GET` — and one more for each leading
    /// skippable frame's head, a few at most, pinned to the version the first
    /// saw (`Skippable`).
    pub(super) async fn probe(&self) -> Result<OriginProbe> {
        let options = object_store::GetOptions {
            range: Some(object_store::GetRange::Bounded(0..ORIGIN_LEADING_BYTES as u64)),
            ..Default::default()
        };
        let got = self
            .store
            .get_opts(&self.object(), options)
            .await
            .map_err(|e| remote_failure(&self.url, &e))?;
        let meta = got.meta.clone();
        let stored_size = meta.size;
        let modified = weak_identity(
            meta.last_modified.timestamp(),
            meta.last_modified.timestamp_subsec_nanos(),
        );
        // Kept only once the whole probe has succeeded, so a probe failing
        // anywhere, behind a leading skippable frame included, leaves no
        // validators: a retried probe pins its own reads to its own response.
        let leading = got.bytes().await.map_err(|e| remote_failure(&self.url, &e))?;
        let (behind_at, behind) = self.behind_skippable(&meta, &leading, stored_size).await?;
        let _ = self.meta.set(meta);
        Ok(OriginProbe { stored_size, modified, leading: leading.to_vec(), behind, behind_at })
    }

    /// The head of the first frame behind the skippable frames `leading`
    /// opens with, and where it begins, one ranged GET a frame's head, each
    /// pinned to `meta`, the version the probe's first request saw.
    async fn behind_skippable(
        &self,
        meta: &object_store::ObjectMeta,
        leading: &[u8],
        stored_size: u64,
    ) -> Result<(u64, Vec<u8>)> {
        let Some(mut walk) = Skippable::after(leading) else {
            return Ok((0, Vec::new()));
        };
        while let Some(at) = walk.next(stored_size) {
            let mut options = pinned_to(meta);
            let end = stored_size.min(at + Skippable::HEAD as u64);
            options.range = Some(object_store::GetRange::Bounded(at..end));
            let got = self
                .store
                .get_opts(&self.object(), options)
                .await
                .map_err(|e| remote_failure(&self.url, &e))?;
            let head = got.bytes().await.map_err(|e| remote_failure(&self.url, &e))?;
            if !walk.past(&head) {
                return Ok((at, head.to_vec()));
            }
        }
        Ok((0, Vec::new()))
    }
}

/// The precondition [`RemoteObject::precondition`] states, built from one
/// response's `meta`: what a probe pins its own reads behind leading skippable
/// frames to before it keeps that `meta` for every later read.
fn pinned_to(meta: &object_store::ObjectMeta) -> object_store::GetOptions {
    let mut options = object_store::GetOptions::default();
    match meta.e_tag.as_deref().filter(|tag| !is_weak_tag(tag)) {
        Some(tag) => options.if_match = Some(tag.to_string()),
        None => {
            let stated = weak_identity(
                meta.last_modified.timestamp(),
                meta.last_modified.timestamp_subsec_nanos(),
            );
            if stated.is_some() {
                options.if_unmodified_since = Some(meta.last_modified);
            }
        }
    }
    options
}

/// What a server's `Last-Modified` is worth as a weak identity: the time it
/// sent, or `None` where it sent none.
///
/// **The Unix epoch reads as absence.** `object_store` substitutes the epoch
/// where a response carries no `Last-Modified`, so "the server said nothing"
/// and "the server said 1970-01-01" arrive identically
/// (`docs/design/runtime-invariants.md`, "RT16"); no dump was modified in
/// 1970, so reading it as silence is the honest half of that pair. A time
/// *before* the epoch reads as silence too, for the same reason and with no
/// second spelling to distinguish.
fn weak_identity(seconds: i64, nanos: u32) -> Option<SystemTime> {
    if seconds == 0 && nanos == 0 {
        return None;
    }
    u64::try_from(seconds).ok().map(|s| UNIX_EPOCH + Duration::new(s, nanos))
}

/// A URL's last path segment, or `None` where it has none — a bare host, or a
/// path ending in `/`. Left exactly as the URL spells it, percent-escapes
/// included: the point of the derived cache name is that a user can predict it
/// by reading the URL (`docs/design/decisions.md`, "D87"), and a
/// decoded segment can hold a path separator where the written one cannot.
pub(super) fn remote_name_of(url: &url::Url) -> Option<&str> {
    url.path_segments()?.next_back().filter(|segment| !segment.is_empty())
}

/// **Where an object is, as a cache records and compares it**: its URL without
/// the query, the fragment and any username and password
/// (`docs/design/decisions.md`, "D87"). A presigned URL's query is its
/// credential, and another at each signing.
pub(super) fn recorded_origin(url: &url::Url) -> String {
    let mut kept = url.clone();
    kept.set_query(None);
    kept.set_fragment(None);
    // Both setters refuse a URL that can have no host, which holds neither. One
    // left holding either would be the redaction failing, so it fails safe.
    let _ = kept.set_username("");
    let _ = kept.set_password(None);
    if !kept.username().is_empty() || kept.password().is_some() {
        return format!("{}://{}", url.scheme(), url.host_str().unwrap_or("(no host)"));
    }
    kept.to_string()
}

/// A URL as every message names it: [`recorded_origin`], ending `?…` where a
/// query was left out, so a reader sees that this is not the whole of it.
pub(super) fn shown_origin(url: &url::Url) -> String {
    let mut shown = recorded_origin(url);
    if url.query().is_some_and(|query| !query.is_empty()) {
        shown.push_str(QUERY_LEFT_OUT);
    }
    shown
}

/// What stands in a message for a URL's query.
const QUERY_LEFT_OUT: &str = "?…";

/// `object_store`'s wording, named against the URL it is about rather than
/// surfaced raw.
///
/// **Its request errors state the URL whole**, its HTTP store never marking a
/// request sensitive, so the query is taken out wherever the wording spells it
/// as the URL does, a server's own error page echoing the request's target
/// included. One that says a parameter in another form is passed on.
///
/// upstream: UF9
fn remote_failure(url: &url::Url, error: &object_store::Error) -> Error {
    let mut message = error.to_string();
    if let Some(query) = url.query().filter(|query| !query.is_empty()) {
        message = message.replace(&format!("?{query}"), QUERY_LEFT_OUT);
    }
    Error::Remote { url: shown_origin(url), message }
}

/// A dump an HTTP server answers ranged GETs for.
///
/// **Almost every advisory trait member is left at its default, and that is
/// the decision rather than an omission**
/// (`docs/design/decisions.md`, "D2"): one worker, no
/// partitioning advice, no memory recommendation, and an
/// exact size, which is also the stored size ([`Identity::stored_size`]). Each is the conservative answer,
/// and the phase that tunes the network is where a reading would replace one.
///
/// **Size and weak identity come from the origin's probe**, so neither costs a
/// round trip and the identity a run opens on is the one the cache claim was
/// settled against.
#[derive(Debug)]
pub struct RemoteSource {
    object: Arc<RemoteObject>,
    size: u64,
    modified: Option<SystemTime>,
    /// What the server called this version of the object at the probe — the
    /// half of a remote cache's identity a file has no equivalent of
    /// ([`Identity::remote_identity`]).
    etag: Option<String>,
    /// The caller's ask that reading stop, where one has been announced
    /// ([`ByteRangeSource::hint_cancellation`]). Behind a lock because a hint
    /// arrives through `&self`, as every other hint does.
    cancel: Mutex<Option<CancellationToken>>,
    /// Whether every ranged GET pins the object to the version the probe saw
    /// ([`Identity::hint_in_flight_identity`]). **It starts bound**:
    /// the hint arrives once a run has opened its watch, and a read taken
    /// before then must already be pinned.
    precondition: AtomicBool,
}

impl RemoteSource {
    fn new(object: Arc<RemoteObject>, probe: &OriginProbe) -> Self {
        let etag = object.meta.get().and_then(|meta| meta.e_tag.clone());
        Self {
            object,
            size: probe.stored_size(),
            modified: probe.modified(),
            etag,
            cancel: Mutex::new(None),
            precondition: AtomicBool::new(true),
        }
    }

    /// What a failed request means, named against the URL it is about.
    ///
    /// **A refused precondition is the one failure that is not about the
    /// network**: the server has just said the object is no longer the one
    /// this run opened on, which is exactly what a local `fstat` finds and is
    /// reported in the same words, remedies included
    /// (`docs/design/decisions.md`, "D21"). Everything
    /// else is [`Error::Remote`].
    fn failed(&self, error: &object_store::Error) -> Error {
        match error {
            object_store::Error::Precondition { .. } => Error::SourceChangedWhileRead {
                differences: "the server refused a read of the version this run opened on"
                    .to_string(),
            },
            other => remote_failure(&self.object.url, other),
        }
    }

    /// One ranged GET, and exactly `len` bytes back.
    ///
    /// **The request pins the object to the version the probe saw**, unless a
    /// caller has said the in-flight identity does not bind, so a rewrite
    /// mid-scan is a refusal on the first read after it rather than bytes from
    /// two files ([`RemoteObject::precondition`]).
    async fn get(&self, offset: u64, len: usize) -> Result<Bytes> {
        let mut options = if self.precondition.load(Ordering::Relaxed) {
            self.object.precondition()
        } else {
            object_store::GetOptions::default()
        };
        options.range = Some(object_store::GetRange::Bounded(offset..offset + len as u64));
        let got = self
            .object
            .store
            .get_opts(&self.object.object(), options)
            .await
            .map_err(|e| self.failed(&e))?;
        #[cfg(feature = "introspect")]
        let writing = pgdt_core::internal::writing();
        let bytes = got.bytes().await.map_err(|e| self.failed(&e))?;
        // The body as the transport collected it, on the thread polling it.
        #[cfg(feature = "introspect")]
        writing.wrote(&bytes, pgdt_core::internal::Wrote::Fetch);
        // A server answering a *prefix* of the range it was asked for is a
        // legal response and a different fault: `object_store` compares the
        // `Content-Range` it got against the one it asked for and refuses
        // before the body is read. What can reach here short is the end of the
        // object, or a body shorter than the range its headers state, which
        // nothing checks; either is heard as the kind a local
        // `read_exact_at` would answer. What can reach here long is a range
        // asked again and answered wider, the bytes past its end delivered
        // (`docs/design/runtime-invariants.md`, "RT15"), and is refused alike.
        if bytes.len() != len {
            return Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                format!(
                    "{} answered {} byte(s) of the {len} asked for at offset {offset}",
                    shown_origin(&self.object.url),
                    bytes.len()
                ),
            )));
        }
        Ok(bytes)
    }
}

/// It reads into no pool of ours.
impl crate::Ownerless for RemoteSource {}

impl ByteRangeSource for RemoteSource {
    /// **The request is raced against the cancellation rather than polled
    /// beside it.** A network read's wait is bounded by the retry schedule and
    /// not by one `pread`, so a reader that only polled would answer a Ctrl-C
    /// minutes late; losing the race drops the request where it stands
    /// (`docs/design/decisions.md`, "D26").
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(async move {
            if len == 0 {
                return Ok(Bytes::new());
            }
            let cancel = self.cancel.lock().unwrap().clone();
            match cancel {
                Some(cancel) => match cancel.run_until_cancelled(self.get(offset, len)).await {
                    Some(read) => read,
                    None => Err(Error::ScanCancelled { scanned_through: offset }),
                },
                None => self.get(offset, len).await,
            }
        })
    }

    /// The origin's probe answered this, so it costs no round trip and cannot
    /// disagree with the size the cache claim was settled against.
    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async move { Ok(Extent::Exact(self.size)) })
    }

    fn hint_cancellation(&self, cancel: CancellationToken) {
        *self.cancel.lock().unwrap() = Some(cancel);
    }
}

/// The probe's answers, but for the pin every request carries.
impl Identity for RemoteSource {
    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        Box::pin(async move { Ok(self.modified) })
    }

    /// The object's length, as [`ByteRangeSource::extent`] answers it.
    fn stored_size(&self) -> Pin<Box<dyn Future<Output = Result<u64>> + Send + '_>> {
        Box::pin(async move { Ok(self.size) })
    }

    /// The URL without its query, and the entity tag, which is what a remote
    /// cache records beyond the size and modification time every source
    /// answers.
    fn remote_identity(&self) -> Option<RemoteIdentity> {
        Some(RemoteIdentity::new(recorded_origin(&self.object.url), self.etag.clone()))
    }

    /// **The only thing that stops pinning the object**, which is what
    /// `--strict-identity=none` reaches
    /// (`docs/design/decisions.md`, "D21").
    fn hint_in_flight_identity(&self, binds: bool) {
        self.precondition.store(binds, Ordering::Relaxed);
    }

    /// Whatever the precondition cannot pin, since this source's size and
    /// modification time are the probe's and the watch would compare the
    /// probe with itself.
    fn in_flight_unchecked(&self) -> Option<String> {
        self.object.unpinned()
    }
}

/// Open `origin`, which must name a remote object, as a [`ByteRangeSource`].
///
/// [`open_local`](super::origin::open_local)'s sibling, acting on the same
/// [`Verdict`] over the probe's magic bytes and `known`.
///
/// **A remote compressed file is decoded as a local one is**, parcel by parcel,
/// but through [`FetchedCompressedSource`] over the plain source rather than
/// through [`CompressedFileSource`](crate::CompressedFileSource), which pulls
/// from a file (`docs/design/decisions.md`, "D14" and "D18") — a gzip, lz4
/// or zstd file whose index is not complete through its first pass instead,
/// a BGZF one included: a walk of its members would download the object once before the
/// scan downloads it again, for parallelism a fetched source does not
/// recommend, and the pass builds the walk's index as it reads (D116). Where
/// the cache holds a complete index there is no build at all; where it does
/// not, an `.xz` file's walk is announced before it is paid for
/// ([`announce_remote_walk`]), a cost beyond the scan's own, where a first
/// pass's is the scan's (D64).
///
/// Deficiency register: `deficiency: KD51` — a run that
/// `pgdt_dump::cache::SourceWatch::require_checkable` will refuse for a server
/// nothing can pin ([`Identity::in_flight_unchecked`]) pays that walk, or
/// the fetch of a zstd file's seek table, first, the refusal coming only where a read of the source this returns
/// begins, or where the DataFusion provider registers it. Refusing here would need the
/// strictness passed to every open for the sake of a `.xz` uncached, or a zstd file
/// its index incomplete, from a server stating no usable validator. **(c) unowned**; promoted
/// by a user who meets it on a dump of many streams.
pub(crate) async fn open_remote(
    origin: &Origin,
    known: KnownCompression,
    store: &WindowStore,
) -> Result<Recognized> {
    let Location::Remote(object) = &origin.location else {
        return Err(Error::SourceNotReadable {
            origin: origin.to_string(),
            why: "it is not a URL, so there is nothing to fetch".to_string(),
        });
    };
    let probe = origin.probe().await?;
    let fetched = || OwnedSource::ownerless(Arc::new(RemoteSource::new(Arc::clone(object), probe)));
    match Verdict::of(probe, known) {
        // A gzip, lz4 or zstd index a first pass stopped short of the end
        // saved, resumed from its last checkpoint.
        Verdict::Known(CompressionIndex::Gzip(index)) if !index.is_complete() => {
            over_known_index(GzipFirstPass::resumed(
                origin.to_string().into(),
                Feed::Fetched(fetched()),
                probe.stored_size(),
                index,
                store,
            ))
        }
        Verdict::Known(CompressionIndex::Lz4(index)) if !index.is_complete() => {
            over_known_index(Lz4FirstPass::resumed(
                origin.to_string().into(),
                Feed::Fetched(fetched()),
                probe.stored_size(),
                index,
                store,
            ))
        }
        // A zstd pass is held to the object's seek table where one lists
        // checksums, read before the pass (`docs/design/decisions.md`, "D292").
        Verdict::Known(CompressionIndex::Zstd(index)) if !index.is_complete() => {
            let source = fetched();
            let table =
                fetch_zstd_table(&origin.to_string(), &*source, probe.stored_size()).await?;
            over_known_index(ZstdFirstPass::resumed(
                origin.to_string().into(),
                Feed::Fetched(source),
                probe.stored_size(),
                index,
                probe.frame_head(),
                table.as_ref(),
                store,
            ))
        }
        // The saving, and the reason the cold walk below is worth announcing
        // rather than refusing: an index from a previous build over this
        // object costs no round trip at all (`docs/design/decisions.md`, "D18").
        Verdict::Known(index) => over_known_index(FetchedCompressedSource::with_index(
            &fetched(),
            probe.stored_size(),
            index,
        )),
        Verdict::Unknown(Format::Xz) => {
            let source = fetched();
            announce_remote_walk(origin);
            let (table, fetches) =
                walk_seek_table(&*source, probe.stored_size(), probe.leading()).await?;
            tracing::info!(
                source = %origin,
                streams = table.stream_count(),
                blocks = table.block_count(),
                fetches,
                "seek table build complete",
            );
            Ok(Recognized::built(FetchedCompressedSource::with_index(
                &source,
                probe.stored_size(),
                CompressionIndex::Xz(table),
            )?))
        }
        // Any gzip file's index, a BGZF file's included, is its first full
        // pass's by-product, read off one download of the object, serially
        // but under a stated `--jobs`, announced as it starts and completes.
        Verdict::Unknown(Format::Gzip) => Ok(Recognized::built(GzipFirstPass::fresh(
            origin.to_string().into(),
            Feed::Fetched(fetched()),
            probe.stored_size(),
            store,
        )?)),
        // An lz4 file's index is its first full pass's by-product too, read
        // serially off one download of the object.
        Verdict::Unknown(Format::Lz4) => Ok(Recognized::built(Lz4FirstPass::fresh(
            origin.to_string().into(),
            Feed::Fetched(fetched()),
            Some(probe.stored_size()),
            store,
        ))),
        // And a zstd file's, spaced and charged by the first frame's header
        // the probe read, and held to its seek table where one lists
        // checksums: the footer read, and the table where it does, before
        // the pass, so each frame is checked as the pass ends it
        // (`docs/design/decisions.md`, "D292").
        Verdict::Unknown(Format::Zstd) => {
            let source = fetched();
            let table =
                fetch_zstd_table(&origin.to_string(), &*source, probe.stored_size()).await?;
            Ok(Recognized::built(ZstdFirstPass::fresh(
                origin.to_string().into(),
                Feed::Fetched(source),
                Some(probe.stored_size()),
                probe.frame_head(),
                table.as_ref(),
                store,
            )?))
        }
        Verdict::Mismatch => Ok(Recognized::Mismatch),
        Verdict::Plain => Ok(Recognized::Source(fetched())),
    }
}

/// Say, **before** it is paid for, what walking a fetched `.xz` file's stream
/// footers is about to cost, and what the two ways out of it are
/// (`docs/design/decisions.md`, "D18").
///
/// **Not refused, announced.** A threshold above which a cold walk was
/// rejected would be a tuned number this phase has said it produces none of,
/// and it would deny a user a command that works; the precedent is exact —
/// `docs/design/decisions.md`, "D19" warns about a one-block `.xz` and refuses
/// nothing, because only the user can judge one decode-from-zero. The same
/// sentence holds with round trips in place of a decode.
///
/// **On the status channel rather than as a `Diagnostic`.** The division is
/// the one `pgdt_model::diagnostic`'s module doc draws: `tracing` carries cost and
/// progress as a run meets them, a `Diagnostic` a structured finding about the
/// file, drained from a result. This line is the first kind — a
/// `pgdt_model::Diagnostic` rides a `DumpIndex` or a `CacheStatus`, both built from
/// a source that already exists, which is *after* the walk, and the whole
/// value of this line is that it arrives before. It is also where the local
/// source's own "seek table build started" goes
/// (`docs/design/decisions.md`, "D64"), so both providers announce a walk
/// alike.
///
/// **The number itself is not owed to that channel.** The stream count is a
/// property of the file, and [`pgdt_dump::cache::CompressionShape`] is the
/// projection that carries it to a caller as data — `pgdt info --detail` and
/// `--json` both print it — beside the source's own
/// [`OpenedDump::compression_index`](crate::OpenedDump::compression_index).
/// What this line adds is neither of those, but its timing.
fn announce_remote_walk(origin: &Origin) {
    tracing::warn!(
        source = %origin,
        "seek table build started: a fetched `.xz` file's stream footers are walked one \
         request at a time, which is several round trips per stream — thousands, on a dump \
         compressed in many small streams. It is paid once: keep the cache this run \
         writes, or parse a local copy and read that.",
    );
}
