//! **A source and the owner it was built over, one value**
//! (`docs/design/decisions.md`, "D327"): what every caller passing the two
//! together takes, so none states an owner its source was not built over, and
//! the guards a reader registers and parks with through it.

use std::ops::Deref;
use std::sync::Arc;

use super::{Holdings, OpenedDump};
use crate::source::identity::Identity;
use crate::source::{ByteRangeSource, ReadingRun};

/// **A source paired with the owner of what its dump's readers hold**, the
/// owner its pools are, or will be, built over: what [`open`](crate::open)
/// answers, and what every reader registering a run, parking, or stating a
/// read size or a wait takes, so the pools it states them to are the ones its
/// reads go into.
///
/// **Made only where the pairing is known**: a source built over an owner is
/// paired with its own ([`OwnedSource::from`], [`OwnedSource::built`]); a
/// wrapper keeps its inner source's ([`OwnedSource::wrap`]); and a source
/// built over none is paired with a fresh one ([`OwnedSource::ownerless`]).
/// The last two rest on a contract their caller keeps, which no type checks,
/// a mismatch costing the pools' sizing and never what a read answers; and
/// only the suite pairs a source with an owner it was not built over on
/// purpose, by a constructor behind `test-support`
/// (`OwnedSource::unseated`). A clone is the same pair. *Rejected:* the pair
/// at `open_source` alone, a pass's read context still stating an owner of
/// its own; a `test-support` check flagging a pool read whose owner heard no
/// run, a read before any run being legitimate.
///
/// It dereferences to the source, so it reads as one.
#[derive(Clone)]
pub struct OwnedSource {
    source: Arc<dyn ByteRangeSource>,
    holdings: Holdings,
    /// What the source holds for its own readers alone, which the guards
    /// tell beside the owner (`sealed::Sealed::readers`): taken where the
    /// source is built over its owner, and kept by a wrapper reading through
    /// it.
    readers: Option<Arc<dyn sealed::Readers>>,
}

/// **A source built over an owner, which it answers**: the plain file, a
/// directory archive, an entry's file, an entry, a tar's member, a
/// compressed file pulled or fetched, and a first pass over one. Sealed, so
/// only a source of this crate states the owner it was built over.
pub trait BuiltOver: ByteRangeSource + sealed::Sealed + 'static {
    /// The owner it was built over.
    fn owner(&self) -> &Holdings;

    /// The dump it is a source of ([`OwnedSource::dump`]).
    fn dump(&self) -> &OpenedDump {
        self.owner().dump()
    }
}

/// **A source built over no owner**, which reads into no pool of ours: the
/// remote object, and a caller's source holding its bytes itself
/// ([`OwnedSource::ownerless`]). It says what identifies what it reads, a
/// source built over an owner having been given one that does.
///
/// **Implementing it promises that the source reads through none of this
/// crate's sources built over an owner** — not by wrapping one, nor by
/// holding one to read — so the fresh owner it is paired with leaves no pool
/// of a file unseated. Nothing checks the promise: a source breaking it reads
/// what it always did, into a pool its runs never size.
pub trait Ownerless: ByteRangeSource + Identity + 'static {}

pub(crate) mod sealed {
    use std::sync::Arc;

    use crate::source::ReadingRun;

    /// What keeps [`BuiltOver`](super::BuiltOver) this crate's.
    pub trait Sealed {
        /// **What this source holds for the readers reading it alone**, apart
        /// from its owner's pools, which the guard registering or parking
        /// one of them tells as it tells the owner
        /// ([`ReadingRun::register`], [`ParkedReader`](super::ParkedReader)):
        /// an archive's compressed entry's first pass. `None`, the default, for
        /// every other source.
        fn readers(&self) -> Option<Arc<dyn Readers>> {
            None
        }
    }

    /// **What a source holds for its own readers**, told one begins, ends or
    /// parks by the guard that tells its owner
    /// (`docs/design/decisions.md`, "D327").
    pub trait Readers: Send + Sync {
        /// One reader of `run` begins reading the source (`true`), or ends.
        fn hear(&self, run: ReadingRun, reading: bool);
        /// One of its readers parks, giving back a first pass it was billed for
        /// itself where it gives its `pass`.
        fn park(&self, pass: bool);
    }
}

impl OwnedSource {
    /// `source`, paired with the owner it was built over.
    pub fn built<S: BuiltOver>(source: Arc<S>) -> Self {
        let (holdings, readers) = (source.owner().clone(), source.readers());
        Self { source, holdings, readers }
    }

    /// **`source`, built over no owner, paired with a fresh one**, which
    /// nothing is built over: the readers registering with it seat no pool
    /// of a file. It is a dump of its own, identified by the source.
    pub fn ownerless<S: Ownerless>(source: Arc<S>) -> Self {
        let identity = Arc::clone(&source) as Arc<dyn Identity>;
        Self::paired(source, Holdings::of(OpenedDump::of(identity)))
    }

    /// **This source, whose runs size none of its pools**, paired with a fresh
    /// owner of the same dump: its reads go into the pools they
    /// always did, and the runs registered through the pair seat none of
    /// them. The suite's alone, for an oracle reading a file apart from its
    /// dump's readers and a test seating a pool apart from the pass it runs;
    /// any other caller pairs a source with the owner it was built over. What
    /// its loops state reaches the fresh owner, and an archive's compressed
    /// entry paired so keeps its decode until it drops, no guard reaching it:
    /// what it holds changes, never what it reads.
    #[cfg(any(test, feature = "test-support"))]
    pub fn unseated(&self) -> Self {
        Self::paired(Arc::clone(&self.source), Holdings::of(self.dump().clone()))
    }

    /// **This source, its dump identified by `identity`**, the owner's pools
    /// and everything else known of the dump kept: the suite's, for a dump
    /// changing under a run or fetched from where a test says.
    #[cfg(any(test, feature = "test-support"))]
    pub fn identified(&self, identity: Arc<dyn Identity>) -> Self {
        let owned = Arc::clone(&self.holdings.owned);
        let dump = self.dump().identified(identity);
        Self { holdings: Holdings { owned, dump }, ..self.clone() }
    }

    /// `source`, paired with `holdings`: this crate's, where it built the one
    /// over the other, or the fresh owner `ownerless` and `unseated` state.
    pub(crate) fn paired(source: Arc<dyn ByteRangeSource>, holdings: Holdings) -> Self {
        Self { source, holdings, readers: None }
    }

    /// **A wrapper over this source, keeping its owner**, and what the source
    /// holds for its own readers: `wrap` given the source answers the
    /// wrapper, whose reads are this source's.
    ///
    /// **The caller promises the wrapper reads through the source it is
    /// handed**, or through that source by another handle, so the owner kept
    /// is the one its reads go into. Nothing checks it: a wrapper reading
    /// elsewhere reads what it always did, into a pool its runs never size.
    pub fn wrap(
        &self,
        wrap: impl FnOnce(Arc<dyn ByteRangeSource>) -> Arc<dyn ByteRangeSource>,
    ) -> Self {
        Self { source: wrap(Arc::clone(&self.source)), ..self.clone() }
    }

    /// [`OwnedSource::wrap`], the wrapper `wrap` answers kept as its own
    /// type beside the pair, for a caller reading what it recorded: the same
    /// promise, of what the wrapper reads through.
    pub fn wrapped<W: ByteRangeSource + 'static>(
        &self,
        wrap: impl FnOnce(Arc<dyn ByteRangeSource>) -> W,
    ) -> (Arc<W>, Self) {
        let wrapper = Arc::new(wrap(Arc::clone(&self.source)));
        let source = Arc::clone(&wrapper) as Arc<dyn ByteRangeSource>;
        (wrapper, Self { source, ..self.clone() })
    }

    /// The source.
    pub fn source(&self) -> &Arc<dyn ByteRangeSource> {
        &self.source
    }

    /// The owner it is paired with, which every run reading it registers with
    /// (`docs/design/decisions.md`, "D327").
    pub fn holdings(&self) -> &Holdings {
        &self.holdings
    }

    /// **The dump it is a source of**: what identifies it and what it is,
    /// whichever source of it this is (`docs/design/decisions.md`, "D330").
    pub fn dump(&self) -> &OpenedDump {
        self.holdings.dump()
    }

    /// What the source holds for its own readers, which the guards tell.
    #[cfg(test)]
    pub(crate) fn source_readers(&self) -> Option<Arc<dyn sealed::Readers>> {
        self.readers.clone()
    }
}

impl<S: BuiltOver> From<S> for OwnedSource {
    fn from(source: S) -> Self {
        Self::built(Arc::new(source))
    }
}

impl Deref for OwnedSource {
    type Target = dyn ByteRangeSource;

    fn deref(&self) -> &Self::Target {
        self.source.as_ref()
    }
}

impl AsRef<dyn ByteRangeSource> for OwnedSource {
    fn as_ref(&self) -> &(dyn ByteRangeSource + 'static) {
        self.source.as_ref()
    }
}

impl std::fmt::Debug for OwnedSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OwnedSource").field("holdings", &self.holdings).finish_non_exhaustive()
    }
}

/// **Registering a run's reader**, with the owner and the source it reads.
impl ReadingRun {
    /// **Register one reader of this run with the owner of what the readers
    /// of its dump hold, as it reads `source`**, before that reader's first
    /// read of it and until what this answers is dropped: the owner's pools
    /// and a compressed source's budget seat it, and what `source` holds for
    /// its own readers hears it, an archive's compressed entry its decode,
    /// given back as its last reader ends (`docs/design/decisions.md`,
    /// "D327"). The source itself hears nothing.
    pub fn register<'a>(&self, source: &'a OwnedSource) -> RegisteredRun<'a> {
        source.holdings().hear(*self, true);
        source.readers.iter().for_each(|readers| readers.hear(*self, true));
        RegisteredRun { source, run: *self }
    }
}

/// **One reader of a [`ReadingRun`] registered with its dump's owner and the
/// source it reads** for as long as this lives: made by
/// [`ReadingRun::register`], its drop announcing the end — so a reader leaving
/// by an error or a cancellation is registered no longer, as a
/// [`ParkedReader`] resumes. A run ends at the owner, and at a source, with
/// the last of these.
#[must_use = "a run is registered only while this lives"]
pub struct RegisteredRun<'a> {
    source: &'a OwnedSource,
    run: ReadingRun,
}

impl Drop for RegisteredRun<'_> {
    fn drop(&mut self) {
        self.source.readers.iter().for_each(|readers| readers.hear(self.run, false));
        self.source.holdings().hear(self.run, false);
    }
}

impl std::fmt::Debug for RegisteredRun<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegisteredRun").field("run", &self.run).finish_non_exhaustive()
    }
}

/// **One reader of a dump parked** for as long as this lives: made by
/// [`ParkedReader::park`], which tells the dump's owner of the park, and what
/// the source the reader reads holds for its own readers, and dropped as the
/// reader resumes, which tells the owner that — so a reader leaving its pass by an
/// error or a cancellation resumes too, and nothing keeps a park nobody
/// holds.
///
/// **Parking is the reader's to keep**: it holds no read of the source while
/// this lives, the promise that lets the owner and the source give back what
/// they kept for it (`docs/design/decisions.md`, "D162").
#[must_use = "a reader is parked only while this lives"]
pub struct ParkedReader<'a> {
    source: &'a OwnedSource,
}

impl<'a> ParkedReader<'a> {
    /// Park one reader of `source`, with the owner it was built over, until
    /// this is dropped, a first pass that every reader of the run reads by kept.
    pub fn park(source: &'a OwnedSource) -> Self {
        Self::giving(source, false)
    }

    /// [`Self::park`], the reader giving back its `pass` too, where its run was
    /// billed one a reader: what the ledger lending that memory says
    /// (`docs/design/decisions.md`, "D333").
    pub(crate) fn giving(source: &'a OwnedSource, pass: bool) -> Self {
        source.holdings().park(true);
        source.readers.iter().for_each(|readers| readers.park(pass));
        Self { source }
    }
}

impl Drop for ParkedReader<'_> {
    fn drop(&mut self) {
        self.source.holdings().park(false);
    }
}

impl std::fmt::Debug for ParkedReader<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ParkedReader").finish_non_exhaustive()
    }
}

/// **The readers of a run with nothing to read yet**, of a stream still being
/// indexed whose pass has no parcel ready for them: off their seats while this
/// counts them, so the pools are sized without them, and holding nothing, so no
/// parcel retained for a sibling is dropped (`docs/design/decisions.md`,
/// "D162"). Dropped, it counts none.
#[must_use = "readers are off their seats only while this lives"]
pub struct UnseatedReaders<'a> {
    source: &'a OwnedSource,
    count: usize,
}

impl<'a> UnseatedReaders<'a> {
    /// None of `source`'s.
    pub fn none(source: &'a OwnedSource) -> Self {
        Self { source, count: 0 }
    }

    /// How many there are.
    pub fn count(&self) -> usize {
        self.count
    }

    /// There are `count` of them now.
    pub fn set(&mut self, count: usize) {
        let from = std::mem::replace(&mut self.count, count);
        if from != count {
            self.source.holdings().unseat(from, count);
        }
    }
}

impl Drop for UnseatedReaders<'_> {
    fn drop(&mut self) {
        self.set(0);
    }
}

impl std::fmt::Debug for UnseatedReaders<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UnseatedReaders").field("count", &self.count).finish_non_exhaustive()
    }
}
