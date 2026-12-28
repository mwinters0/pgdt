//! What one reader holds of a decoded file between two of its reads.

use std::any::Any;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// **The decoded parcel one reader is in, held from one of its reads to the
/// next** ([`BlockingRead::holding`](crate::BlockingRead::holding)): the reader's
/// own, which it lets go of wherever it drops what it read. What a parcel is, and
/// which one a read is in, are its source's to say.
///
/// **One parcel, let go before another is claimed**, so its reader holds what it
/// is billed and a drain it makes frees that parcel's slot. **And claimed once**,
/// which is what tells the cache its reader has come for it
/// (`docs/design/decisions.md`, "D342", "D343").
#[derive(Default)]
pub struct ParcelHold(Mutex<Option<Parcel>>);

/// A source's parcel, of the type it alone knows.
type Parcel = Arc<dyn Any + Send + Sync>;

impl ParcelHold {
    /// Let go of the parcel held, if one is.
    pub fn let_go(&self) {
        *self.lock() = None;
    }

    /// Whether a parcel is held.
    #[cfg(any(test, feature = "test-support"))]
    pub fn holds(&self) -> bool {
        self.lock().is_some()
    }

    /// The parcel held where `is` says it is the one wanted; another is let go
    /// of.
    pub(super) fn take_up<T: Any + Send + Sync>(
        &self,
        is: impl FnOnce(&T) -> bool,
    ) -> Option<Arc<T>> {
        let mut held = self.lock();
        let parcel = held.take()?.downcast::<T>().ok().filter(|parcel| is(parcel))?;
        *held = Some(Arc::clone(&parcel) as Parcel);
        Some(parcel)
    }

    /// Hold `parcel` from now on.
    pub(super) fn keep<T: Any + Send + Sync>(&self, parcel: T) {
        *self.lock() = Some(Arc::new(parcel));
    }

    fn lock(&self) -> MutexGuard<'_, Option<Parcel>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
