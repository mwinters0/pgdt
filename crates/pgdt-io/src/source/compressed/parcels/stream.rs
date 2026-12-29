//! What a decoded parcel is numbered by: its stream's index, or, of a stream
//! whose first pass has built none yet, the parcels that pass has filed.

use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard};

use super::super::Codec;

/// **Which stream a parcel is of, and what its number counts**: the parcels of
/// the index its source decodes by, or those its first pass has filed so far
/// (`docs/design/decisions.md`, "D332").
///
/// **Holding either is what makes its address a name**: none is freed, and its
/// address given to another, while a parcel is kept under it. *Rejected:* the
/// stream's name, under which two indexes of one stream, their parcels cut
/// apart, answer each other's numbers.
#[derive(Clone)]
pub(in crate::source::compressed) enum Stream {
    Indexed(Arc<dyn Codec>),
    Open(Arc<OpenParcels>),
}

impl From<&Arc<dyn Codec>> for Stream {
    fn from(index: &Arc<dyn Codec>) -> Self {
        Self::Indexed(Arc::clone(index))
    }
}

impl From<&Arc<OpenParcels>> for Stream {
    fn from(open: &Arc<OpenParcels>) -> Self {
        Self::Open(Arc::clone(open))
    }
}

impl Stream {
    /// Whether the two are one held twice, rather than two that may say the
    /// same.
    pub(super) fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Indexed(one), Self::Indexed(other)) => same_index(one, other),
            (Self::Open(one), Self::Open(other)) => Arc::ptr_eq(one, other),
            _ => false,
        }
    }

    /// Which of its pallet's parcels `parcel` is, and how many that pallet has.
    /// **An open stream's is each a pallet's only one**, a leader's piece of it
    /// beginning in every parcel filed ([`Placing`](crate::Placing)).
    pub(super) fn place(&self, parcel: usize) -> (usize, usize) {
        match self {
            Self::Indexed(index) => {
                let (pallet, nth) = index.parcels().place(parcel);
                (nth, index.parcels().in_pallet(pallet))
            }
            Self::Open(_) => (0, 1),
        }
    }

    /// The parcel byte `at` lies in, and whether past its first byte; of a byte
    /// no filed parcel holds, the next one after it.
    pub(super) fn holding(&self, at: u64) -> (usize, bool) {
        match self {
            Self::Indexed(index) => {
                let parcels = index.parcels();
                let parcel = parcels.within(at..at.saturating_add(1)).start;
                (parcel, parcels.plaintext(parcel).is_some_and(|within| within.start < at))
            }
            Self::Open(open) => {
                let filed = open.filed();
                let parcel = filed.partition_point(|filed| filed.plaintext.end <= at);
                (parcel, filed.get(parcel).is_some_and(|filed| filed.plaintext.start < at))
            }
        }
    }
}

/// Whether `one` and `other` are one stream's index held twice: what a standing
/// decoder of one stream is told from another's by, as a decoded parcel is
/// (`docs/design/decisions.md`, "D332").
pub(super) fn same_index(one: &Arc<dyn Codec>, other: &Arc<dyn Codec>) -> bool {
    std::ptr::addr_eq(Arc::as_ptr(one), Arc::as_ptr(other))
}

/// **The parcels a first pass has filed of its stream**, ascending, numbered in
/// the order they were filed: what its readers find one by and a leader's pieces
/// end where they do, there being no index of the stream yet.
///
/// **Between two there may be a gap**, bytes the pass answered a read with
/// itself, and a parcel need not begin where a pallet or a parcel of the index
/// will: a read left the frontier inside one, or it was longer than its slot.
#[derive(Default)]
pub(in crate::source::compressed) struct OpenParcels {
    filed: Mutex<Vec<Filed>>,
}

/// One parcel filed.
#[derive(Clone)]
struct Filed {
    plaintext: Range<u64>,
    /// Whether it begins where a pallet does.
    opens: bool,
}

impl OpenParcels {
    /// File the parcel holding `plaintext`, past every one before it, the first
    /// of its pallet where it `opens` one, and answer its number.
    pub(super) fn file(&self, plaintext: Range<u64>, opens: bool) -> usize {
        let mut filed = self.filed();
        debug_assert!(filed.last().is_none_or(|last| last.plaintext.end <= plaintext.start));
        filed.push(Filed { plaintext, opens });
        filed.len() - 1
    }

    /// The parcel holding byte `at`, by its number and its extent.
    pub(in crate::source::compressed) fn at(&self, at: u64) -> Option<(usize, Range<u64>)> {
        let filed = self.filed();
        let parcel = filed.partition_point(|filed| filed.plaintext.end <= at);
        let found = filed.get(parcel).filter(|filed| filed.plaintext.start <= at)?;
        Some((parcel, found.plaintext.clone()))
    }

    /// Parcel `parcel`'s extent.
    pub(super) fn plaintext(&self, parcel: usize) -> Option<Range<u64>> {
        self.filed().get(parcel).map(|filed| filed.plaintext.clone())
    }

    /// Where the last one ends, `0` while there is none.
    pub(in crate::source::compressed) fn end(&self) -> u64 {
        self.filed().last().map_or(0, |filed| filed.plaintext.end)
    }

    /// Where those beginning strictly inside `range` begin, ascending, and which
    /// of them open a pallet.
    pub(in crate::source::compressed) fn starts_inside(
        &self,
        range: &Range<u64>,
    ) -> Vec<(u64, bool)> {
        let filed = self.filed();
        let starts = filed.iter().map(|filed| (filed.plaintext.start, filed.opens));
        starts.filter(|(start, _)| *start > range.start && *start < range.end).collect()
    }

    /// Where the piece beginning at `start` ends: where the parcel holding it
    /// does, or, of a byte none holds, where the next one filed begins. `None`
    /// past every one.
    pub(in crate::source::compressed) fn piece_end(&self, start: u64) -> Option<u64> {
        let filed = self.filed();
        let next = filed.get(filed.partition_point(|filed| filed.plaintext.end <= start))?;
        Some(if next.plaintext.start <= start { next.plaintext.end } else { next.plaintext.start })
    }

    fn filed(&self) -> MutexGuard<'_, Vec<Filed>> {
        self.filed.lock().unwrap_or_else(|e| e.into_inner())
    }
}
