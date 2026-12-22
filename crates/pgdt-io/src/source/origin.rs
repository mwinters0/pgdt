//! Where a dump is, the one probe everything before a source reads from,
//! and recognition: the verdict an origin's first bytes and a caller's claim
//! give on its compression layer, written once for both kinds of place, and
//! which source a local origin's verdict calls for.

use std::path::{Path, PathBuf};
#[cfg(feature = "http")]
use std::sync::Arc;
#[cfg(feature = "http")]
use std::time::Duration;
use std::time::SystemTime;

use pgdt_core::{Error, Result};

#[cfg(feature = "http")]
use super::ByteRangeSource;
use super::compressed::{
    CompressedFileSource, CompressionIndex, Feed, Format, FrameHead, GzipFirstPass, Lz4FirstPass,
    RECOGNITION_BYTES, Skippable, WindowStore, ZstdFirstPass, index_refused, is_bgzf,
};
use super::directory::DirectorySource;
#[cfg(feature = "http")]
use super::holdings::Holdings;
use super::holdings::{BuiltOver, OwnedSource};
use super::local::{LocalFileSource, OPEN_DUMP, READ_DUMP, dump_failure};
#[cfg(feature = "http")]
use super::remote::{REMOTE_READ_TIMEOUT, RemoteObject, open_remote, remote_name_of, shown_origin};

/// How many leading bytes an [`Origin`] probe brings back: as many as
/// recognition reads — the longest magic [`Format::recognize`] compares, or a
/// BGZF member's header. A source whose whole content is shorter brings back
/// fewer, which is not an error — it simply matches no magic, or no BGZF
/// header.
pub(super) const ORIGIN_LEADING_BYTES: usize = RECOGNITION_BYTES;

/// Where a dump is, as a caller's `--source` argument resolved it, together
/// with the one cheap probe of it that everything before the source reads
/// from.
///
/// **It exists because two things are settled before a source is built, and
/// both were reading a `&Path`.** A cache recorded against another stored
/// size is refused before the dump is read past its magic
/// (`docs/design/decisions.md`, "D20"), and recognition has to know what the
/// file's first bytes are in order to choose which source to build
/// (`docs/design/decisions.md`, "D14"). Doing either through the filesystem
/// directly makes both of them statements about local files, which is the
/// assumption a source reached over the network does not meet.
///
/// So the origin answers exactly what is needed that early — **stored size,
/// weak identity, and the leading magic bytes**, and where those open with a
/// skippable frame the bytes behind it — and nothing else. It never opens a
/// source, never builds a compressed file's index, and reads only heads: the
/// file's, then a few leading skippable frames' at most, each one more read
/// (`Skippable`), up to a whole zstd header, which spaces and charges a pass.
///
/// **The probe runs at most once.** Locally that saves nothing worth naming;
/// the reason it is cached is that a source whose probe is a round trip must
/// answer them all from one. [`Origin::probe`] is therefore the only way to
/// an answer, and a caller reads whichever of them it needs.
///
/// A probe that fails is **not** cached: the failure belongs to whoever is in
/// a position to say something about it, which is the open that follows
/// (see `pgdt_dump::cache::CacheMode::open`).
#[derive(Debug)]
pub struct Origin {
    pub(super) location: Location,
    probed: tokio::sync::OnceCell<OriginProbe>,
}

/// The kinds of place a dump can be, and private: what a caller reads is
/// [`OriginProbe`], which is the same answers whichever kind produced them.
#[derive(Debug)]
pub(super) enum Location {
    LocalFile(PathBuf),
    /// An object a server answers ranged GETs for. It carries the client as
    /// well as the URL, so the probe's round trip and every later read share
    /// one connection pool and one configuration.
    #[cfg(feature = "http")]
    Remote(Arc<RemoteObject>),
}

/// What one probe of an [`Origin`] answered.
///
/// The weak identity is the modification time, which is the local source's —
/// the half of identity a mismatch in only warns about
/// (`docs/design/decisions.md`, "D21"). The stored size is the half that
/// refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginProbe {
    pub(super) stored_size: u64,
    pub(super) modified: Option<SystemTime>,
    pub(super) leading: Vec<u8>,
    /// The head of the first frame behind the skippable frames `leading`
    /// opens with, empty where it opens with none or none lies behind them
    /// within the probe's few reads.
    pub(super) behind: Vec<u8>,
    /// Where that frame begins, zero where `behind` is empty.
    pub(super) behind_at: u64,
}

impl OriginProbe {
    /// Bytes as stored, the number `cache::claim` compares against what a
    /// cache recorded — [`ByteRangeSource::stored_size`] without a source.
    pub fn stored_size(&self) -> u64 {
        self.stored_size
    }

    /// The weak identity, `None` where the origin exposes none.
    pub fn modified(&self) -> Option<SystemTime> {
        self.modified
    }

    /// The source's first bytes, as many as recognition reads — fewer for a
    /// source shorter than that.
    pub fn leading(&self) -> &[u8] {
        &self.leading
    }

    /// The head of the first frame behind the skippable frames the source
    /// opens with — where an lz4 or zstd file's magic is — empty where it
    /// opens with none, or none lies behind them within a few reads.
    pub fn behind_skippable(&self) -> &[u8] {
        &self.behind
    }

    /// The probed bytes a zstd file's first frame header is read from: what
    /// a fresh zstd pass is spaced and charged by.
    pub(super) fn frame_head(&self) -> FrameHead<'_> {
        FrameHead { leading: &self.leading, behind: &self.behind, behind_at: self.behind_at }
    }
}

impl Origin {
    /// The dump at `path` on this filesystem.
    pub fn local(path: impl Into<PathBuf>) -> Self {
        Self { location: Location::LocalFile(path.into()), probed: tokio::sync::OnceCell::new() }
    }

    /// The dump an HTTP server holds at `url`, read over ranged GETs.
    ///
    /// **This is where "HTTP only" is enforced rather than merely stated**: the scheme must be
    /// `http` or `https`, and a URL carrying a username or password is refused
    /// by name rather than silently stripped, so nobody believes a credential
    /// was sent. A presigned URL needs none — the signature rides in the
    /// query string, which every request keeps and no cache or message holds
    /// (`docs/design/decisions.md`, "D87").
    ///
    /// The client is built here and reading nothing: the first round trip is
    /// [`Origin::probe`]'s.
    ///
    /// Deficiency register: `deficiency: KD247` — a server asking for basic
    /// authentication cannot be read from at all, the refusal above being the
    /// only answer a username and password get. Accepting them means sending
    /// the `Authorization` header ourselves: `object_store` 0.14.2 hands
    /// `reqwest` a request built past the step that turns a URL's userinfo
    /// into one, so nothing would be sent. They go to the server and nowhere
    /// else: the origin a cache records and compares, and every message, are of
    /// the URL without them already, as without its query, so one object read
    /// under two accounts is one origin. **(c) unowned**; promoted by a dump
    /// behind such a server.
    #[cfg(feature = "http")]
    pub fn remote(url: &url::Url) -> Result<Self> {
        Self::remote_with_read_timeout(url, REMOTE_READ_TIMEOUT)
    }

    /// [`Origin::remote`] with the liveness deadline stated rather than taken
    /// from [`REMOTE_READ_TIMEOUT`].
    ///
    /// **A knob the library offers and the CLI does not**: what a person at a
    /// terminal must state is governed, and an embedder on a link this project
    /// has never seen is not that person. The stalled-origin
    /// assertion is its first user rather than its reason.
    #[cfg(feature = "http")]
    pub fn remote_with_read_timeout(url: &url::Url, read_timeout: Duration) -> Result<Self> {
        let refuse = |why: &str| Error::SourceNotReadable {
            origin: shown_origin(url),
            why: why.to_string(),
        };
        if !matches!(url.scheme(), "http" | "https") {
            return Err(refuse("only `http:` and `https:` URLs are fetched over the network"));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(refuse(
                "it carries a username or password, and this build sends no credentials — use a \
                 presigned URL, whose signature rides in the query string",
            ));
        }
        if remote_name_of(url).is_none() {
            return Err(refuse(
                "it names no object — a bare host, or a path ending in `/`, is a place rather \
                 than a dump, and there is nothing there to read or to name a cache after",
            ));
        }
        let object = RemoteObject::open(url.clone(), read_timeout)?;
        Ok(Self {
            location: Location::Remote(Arc::new(object)),
            probed: tokio::sync::OnceCell::new(),
        })
    }

    /// What a `--source` argument names: **a URL first and a path second**.
    ///
    /// `http` and `https` select the network; `file:` is a local path, because
    /// a user who has seen `--source https://…` work may reasonably conclude
    /// that a local file now needs `file://`, and being right about how the
    /// tool works should not be a way to get an error. An empty or
    /// `localhost` host is this filesystem; any other host is refused by name,
    /// this build speaking no network file protocol. Every other scheme is
    /// refused by name, which is what a mistyped one deserves.
    ///
    /// **Anything that is not a URL is a path**, shown as typed: a query in an
    /// argument that does not parse as a URL is no URL's, and nothing takes it
    /// out.
    #[cfg(feature = "http")]
    pub fn resolve(argument: &str) -> Result<Self> {
        let Ok(url) = url::Url::parse(argument) else {
            return Ok(Self::local(argument));
        };
        // As it was typed, for a path read as a URL to be recognised by, but
        // where it holds what no message may.
        let typed = if url.query().or(url.fragment()).or(url.password()).is_none()
            && url.username().is_empty()
        {
            argument.to_string()
        } else {
            shown_origin(&url)
        };
        let refuse = |why: String| Error::SourceNotReadable { origin: typed.clone(), why };
        match url.scheme() {
            "http" | "https" => Self::remote(&url),
            // `to_file_path` refuses a host naming another machine, and on
            // Unix nothing else, the parser making every `file:` path
            // absolute; the second message is for a platform where it can.
            "file" => url.to_file_path().map(Self::local).map_err(|()| {
                refuse(match url.host_str() {
                    Some(host) if host != "localhost" => format!(
                        "a `file:` URL names a path on this machine, so its host must be empty \
                         or `localhost`, not `{host}`"
                    ),
                    _ => "a `file:` URL names an absolute path, so its path must begin with `/`"
                        .to_string(),
                })
            }),
            scheme => Err(refuse(format!(
                "the `{scheme}:` scheme is not one this build reads — `http:`, `https:` and \
                 `file:` are, and a path whose first segment holds a colon is \
                 written `./{typed}`"
            ))),
        }
    }

    /// The path this origin names on this filesystem, or `None` for one that
    /// is not a file — what a caller deriving a name *beside* the dump needs,
    /// there being no such place for an object fetched over the network.
    pub fn local_path(&self) -> Option<&Path> {
        match &self.location {
            Location::LocalFile(path) => Some(path),
            #[cfg(feature = "http")]
            Location::Remote(_) => None,
        }
    }

    /// What the object this origin names is called, for a caller deriving a
    /// file name from it: a URL's **last path segment**, exactly as written
    /// there — the working-directory cache name a remote dump gets, there
    /// being no place beside it for one to sit
    /// (`docs/design/decisions.md`, "D87").
    ///
    /// `None` for a local file, whose caller has [`Origin::local_path`] and
    /// the colocated rule. A remote origin always has one: a URL that names
    /// no object is refused when the origin is built.
    pub fn remote_name(&self) -> Option<&str> {
        match &self.location {
            Location::LocalFile(_) => None,
            #[cfg(feature = "http")]
            Location::Remote(object) => remote_name_of(&object.url),
        }
    }

    /// Probe this origin, or hand back the answer a previous call got.
    pub async fn probe(&self) -> Result<&OriginProbe> {
        self.probed
            .get_or_try_init(|| async {
                match &self.location {
                    Location::LocalFile(path) => probe_local_file(path).await,
                    #[cfg(feature = "http")]
                    Location::Remote(object) => object.probe().await,
                }
            })
            .await
    }
}

impl std::fmt::Display for Origin {
    /// How a message to the user names this source: a path as it is, and a URL
    /// without its query, `?…` standing for one.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.location {
            Location::LocalFile(path) => write!(f, "{}", path.display()),
            #[cfg(feature = "http")]
            Location::Remote(object) => f.write_str(&shown_origin(&object.url)),
        }
    }
}

/// One `stat` and one short read — and one more for each leading skippable
/// frame's head, a few at most — on a blocking thread as a local source's
/// reads are; opening a compressed source, its index build included, is not.
async fn probe_local_file(path: &Path) -> Result<OriginProbe> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || -> Result<OriginProbe> {
        use std::os::unix::fs::FileExt;
        let read = || dump_failure(READ_DUMP, &path);
        let file = std::fs::File::open(&path).map_err(dump_failure(OPEN_DUMP, &path))?;
        let metadata = file.metadata().map_err(read())?;
        let read_at = |offset: u64, buf: &mut [u8]| {
            let mut filled = 0;
            while filled < buf.len() {
                match file.read_at(&mut buf[filled..], offset + filled as u64) {
                    Ok(0) => break,
                    Ok(n) => filled += n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(read()(e)),
                }
            }
            Ok(filled)
        };
        let mut buf = [0u8; ORIGIN_LEADING_BYTES];
        let filled = read_at(0, &mut buf)?;
        let leading = buf[..filled].to_vec();
        let (behind_at, behind) = Skippable::read_behind(&leading, metadata.len(), read_at)?;
        Ok(OriginProbe {
            behind_at,
            stored_size: metadata.len(),
            modified: Some(metadata.modified().map_err(read())?),
            leading,
            behind,
        })
    })
    .await
    .map_err(Error::join)?
}

/// What a caller already knows about a file's compression layer before
/// [`open`] has looked at it — normally read out of a cache written from
/// that same file (`pgdt_dump::cache::claim`), and the reason a compressed
/// source need not rebuild its index — for `.xz`, re-walk its stream footers
/// (`docs/design/decisions.md`, "D18").
///
/// **A bare [`CompressionIndex`], not a cache.** What loads it is the
/// caller's business, which keeps this crate naming nothing in `pgdt_dump::cache`.
///
/// Three states, not an `Option`: "the cache says this file is plain" is a
/// claim recognition can *contradict* (`docs/design/decisions.md`, "D18").
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum KnownCompression {
    /// Nothing is known — recognition reads the file's own bytes and, for a
    /// compressed one, builds its index. The only state that can never
    /// produce a [`Recognized::Mismatch`].
    #[default]
    Unknown,
    /// Known to have no compression layer at all.
    Plain,
    /// Known to be compressed, with the index a previous build over this file
    /// produced — the format recognition checks being the index's own.
    Compressed(CompressionIndex),
}

/// What [`open`] made of a dump, given what its caller claimed to know.
pub enum Recognized {
    /// The source, ready to read, paired with the owner of what the dump's
    /// readers hold, which its plain and archive sources are built over
    /// (`docs/design/decisions.md`, "D327").
    Source(OwnedSource),
    /// The [`KnownCompression`] handed in does not describe this file: its
    /// compression layer disagrees with the file's own first bytes, or its
    /// index was refused by the codec's validation. Nothing beyond the probe's
    /// first bytes was read but a fetched zstd file's seek table, read before its pass
    /// (`docs/design/decisions.md`, "D292") — a transport built — so
    /// the caller still has both choices
    /// — pay the build with [`KnownCompression::Unknown`], or report the
    /// cache it came from as unusable
    /// (`docs/design/decisions.md`, "D18").
    ///
    /// The claim it contradicts and the cache's span index were written by
    /// one `save` from one file, so this condemns that index too: a caller
    /// that goes on to scan must not also resume from it.
    Mismatch,
}

impl Recognized {
    /// `source`, paired with the owner it was built over: a compressed
    /// file's, or its first pass's, which the indexed source it hands over to
    /// is built over too.
    pub(super) fn built<S: BuiltOver>(source: S) -> Self {
        Self::Source(OwnedSource::from(source))
    }

    /// `source`, an owner made beside it that nothing is built over: a plain
    /// remote object's, which reads into no pool of ours.
    #[cfg(feature = "http")]
    pub(super) fn alone(source: Arc<dyn ByteRangeSource>) -> Self {
        Self::Source(OwnedSource::paired(source, Holdings::new()))
    }
}

/// Open whatever `origin` names, choosing the source kind by where the dump
/// is and its compression layer by what its first bytes are.
///
/// **The entry point above `open_local` and `open_remote`**, and the only
/// one: the two below it each answer for one kind of place and refuse the
/// other, so dispatching here is what keeps a caller from having to know which
/// it has. Every argument and every answer is the same whichever it dispatches
/// to, a file's acting on one verdict over the probe's first bytes and a local
/// directory's on none.
///
/// **`store` is where a gzip, lz4 or zstd file's first pass keeps the windows
/// it places** ([`WindowStore`]), asked at the first window holding any bytes:
/// the caller's to choose, since this crate names no cache — `pgdt_dump`'s
/// open hands over the enabled cache's own file, and a file with no name in
/// its directory, or else in the OS temp directory, where that takes none
/// (`docs/design/decisions.md`, "D115"). Nothing else reads it.
pub async fn open(
    origin: &Origin,
    known: KnownCompression,
    store: &WindowStore,
) -> Result<Recognized> {
    match &origin.location {
        Location::LocalFile(_) => open_local(origin, known, store).await,
        #[cfg(feature = "http")]
        Location::Remote(_) => open_remote(origin, known, store).await,
    }
}

/// Open `origin` as a [`ByteRangeSource`], choosing among
/// [`LocalFileSource`], [`CompressedFileSource`] and a gzip, lz4 or zstd
/// file's first pass by **content**, not by
/// name (`docs/design/decisions.md`, "D14"): the first bytes are checked
/// against each format's magic, whatever the file is called. A file that
/// really is `.xz`-compressed is recognised however it is named or
/// extensionless; a file merely *named* `.xz` whose bytes don't match opens as
/// plain.
///
/// **The magic comes from [`Origin::probe`], not from a read of its own.**
/// Recognition is told what the source holds, which is what keeps it from
/// being a statement about files; by the time a caller gets here the probe
/// has normally already run, for the cache claim.
///
/// **A directory is a directory archive** ([`DirectorySource`]), opened without
/// a probe: what it is is its table of contents', and its identity each file's.
///
/// `known` is what a caller read out of a cache for this same file, and it is
/// checked rather than believed: recognition still compares the magic, and a
/// claim the file contradicts is [`Recognized::Mismatch`] rather than a silent
/// fallback. [`KnownCompression::Unknown`] is the no-knowledge case and always
/// yields a source.
///
/// **An uncached compressed file is opened on the calling task**, its index
/// build included — an `.xz` file's footer walk, a BGZF file's member walk, a
/// seekable zstd file's table read: only a first open reaches it, before
/// anything else is scheduled, and it says it started and completed (`seek
/// table build started`, `BGZF member walk started`, `zstd seek table read
/// started`, and each `… complete`;
/// `crates/pgdt/tests/status_output.rs`, `crates/pgdt/tests/gzip_source.rs`),
/// so the wait does not read as a hang. An embedder opening one inside a busy
/// runtime would want it on a blocking thread; the DataFusion provider builds
/// one only where it has no cache, before refusing the file for that.
pub(crate) async fn open_local(
    origin: &Origin,
    known: KnownCompression,
    store: &WindowStore,
) -> Result<Recognized> {
    // The kind is settled before the probe, so an origin this cannot open is
    // refused without a round trip being spent on it. The match has a second
    // arm only where the remote source is compiled in; without it there is one
    // kind of place and the refusal is unreachable.
    #[allow(clippy::infallible_destructuring_match)]
    let path = match &origin.location {
        Location::LocalFile(path) => path,
        #[cfg(feature = "http")]
        Location::Remote(_) => {
            return Err(Error::SourceNotReadable {
                origin: origin.to_string(),
                why: "it is not a file on this filesystem".to_string(),
            });
        }
    };
    if path.is_dir() {
        return Ok(match known {
            KnownCompression::Compressed(_) => Recognized::Mismatch,
            KnownCompression::Unknown | KnownCompression::Plain => {
                Recognized::Source(DirectorySource::open(path)?.into())
            }
        });
    }
    let probe = origin.probe().await?;
    match Verdict::of(probe, known) {
        // A gzip, lz4 or zstd index a first pass stopped short of the end
        // saved: the pass resumes from its last checkpoint rather than from
        // the file's start.
        Verdict::Known(CompressionIndex::Gzip(index)) if !index.is_complete() => {
            over_known_index(GzipFirstPass::resumed(
                origin.to_string(),
                Feed::file(path)?,
                probe.stored_size(),
                index,
                store,
            ))
        }
        Verdict::Known(CompressionIndex::Lz4(index)) if !index.is_complete() => {
            over_known_index(Lz4FirstPass::resumed(
                origin.to_string(),
                Feed::file(path)?,
                probe.stored_size(),
                index,
                store,
            ))
        }
        Verdict::Known(CompressionIndex::Zstd(index)) if !index.is_complete() => {
            over_known_index(ZstdFirstPass::resumed(
                origin.to_string(),
                Feed::file(path)?,
                probe.stored_size(),
                index,
                probe.frame_head(),
                None,
                store,
            ))
        }
        // The saving: an index from a previous build over this file, validated
        // against the file's length and its own internal consistency without
        // reading a byte, and never rebuilt.
        Verdict::Known(index) => over_known_index(CompressedFileSource::with_index(path, index)),
        // A BGZF file's index is walked off its members' headers, here
        // rather than on the fetched arm, where it would be downloaded twice;
        // any other gzip file's — one whose chain the walk found broken
        // included — is its first full pass's by-product.
        Verdict::Unknown(Format::Gzip) => {
            if is_bgzf(probe.leading())
                && let Some(source) = CompressedFileSource::bgzf(path, &origin.to_string())?
            {
                return Ok(Recognized::built(source));
            }
            Ok(Recognized::built(GzipFirstPass::fresh(
                origin.to_string(),
                Feed::file(path)?,
                probe.stored_size(),
                store,
            )?))
        }
        Verdict::Unknown(Format::Xz) => Ok(Recognized::built(CompressedFileSource::xz(path)?)),
        // An lz4 file's index is its first full pass's by-product, read
        // serially.
        Verdict::Unknown(Format::Lz4) => Ok(Recognized::built(Lz4FirstPass::fresh(
            origin.to_string(),
            Feed::file(path)?,
            probe.stored_size(),
            store,
        ))),
        // A seekable-format zstd file's index is read off its seek table, as
        // BGZF's is walked; any other's — one whose table does not hold
        // included — is its first full pass's by-product, spaced and charged
        // by its first frame's header, which the probe read: a frame naming a
        // dictionary refused here.
        Verdict::Unknown(Format::Zstd) => {
            if let Some(source) = CompressedFileSource::seekable_zstd(path, &origin.to_string())? {
                return Ok(Recognized::built(source));
            }
            Ok(Recognized::built(ZstdFirstPass::fresh(
                origin.to_string(),
                Feed::file(path)?,
                probe.stored_size(),
                probe.frame_head(),
                None,
                store,
            )?))
        }
        Verdict::Mismatch => Ok(Recognized::Mismatch),
        Verdict::Plain => Ok(Recognized::Source(LocalFileSource::open(path)?.into())),
    }
}

/// What a source's first bytes and its caller's claim make of its compression
/// layer: the verdict both openers act on, each building its own kind of
/// source from it (`docs/design/decisions.md`, "D14", "D18").
pub(super) enum Verdict {
    /// Compressed, with the index a previous build produced: validated
    /// against the source, never rebuilt.
    Known(CompressionIndex),
    /// Compressed in this format with nothing known: the index build is paid.
    Unknown(Format),
    /// No compression layer, claimed or found.
    Plain,
    /// "The cache describes a different file", as the bytes alone show it: a
    /// compression index for a source whose bytes are plain or another
    /// format's, and a plain cache for one whose bytes are compressed. An index
    /// of the right format the codec refuses is [`Verdict::Known`] here, and
    /// [`Recognized::Mismatch`] once validated.
    Mismatch,
}

impl Verdict {
    /// Recognition by **content**, not by name: the probe's leading bytes,
    /// or those behind its leading skippable frames, compared with each
    /// format's magic, and `known` checked against it rather than believed.
    pub(super) fn of(probe: &OriginProbe, known: KnownCompression) -> Self {
        match (Format::recognize(probe.leading(), probe.behind_skippable()), known) {
            (Some(format), KnownCompression::Compressed(index)) if index.format() == format => {
                Self::Known(index)
            }
            (Some(format), KnownCompression::Unknown) => Self::Unknown(format),
            (Some(_), KnownCompression::Plain | KnownCompression::Compressed(_))
            | (None, KnownCompression::Compressed(_)) => Self::Mismatch,
            (None, KnownCompression::Unknown | KnownCompression::Plain) => Self::Plain,
        }
    }
}

/// A source built over an index its caller handed in: an index the codec's
/// validation refuses does not describe this source, which is
/// [`Recognized::Mismatch`] rather than an error.
pub(super) fn over_known_index<S: BuiltOver>(built: Result<S>) -> Result<Recognized> {
    match built {
        Ok(source) => Ok(Recognized::built(source)),
        Err(error) if index_refused(&error) => Ok(Recognized::Mismatch),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests;
