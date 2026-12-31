//! One error told to each of several that come to what it stopped.

use std::io::Error as IoError;
use std::sync::Arc;

use crate::error::{Error, Shared};

/// **An error met once and raised to each that comes to where it was met**,
/// saying what it said, and of the variant it was where a decode is stopped by
/// that one: a decode several readers share stops once, and what is done of it
/// reads its kind (`docs/design/decisions.md`, "D333").
///
/// **Its cause is shared, never retold**, so a codec's own error is read through
/// [`Error::codec_cause`] of each. A variant no decode is stopped by is raised as
/// an [`Error::Io`] saying the same.
#[derive(Debug, Clone)]
pub struct Repeated(Arc<Error>);

impl Repeated {
    pub fn of(error: Error) -> Self {
        Self(Arc::new(error))
    }

    /// The error, once more.
    pub fn again(&self) -> Error {
        let shared = || Shared(Arc::clone(&self.0));
        match &*self.0 {
            Error::Codec { codec, .. } => Error::Codec { codec, cause: Box::new(shared()) },
            Error::Io(cause) => Error::Io(IoError::new(cause.kind(), shared())),
            Error::File { doing, path, cause } => {
                Error::file(doing, path, IoError::new(cause.kind(), shared()))
            }
            Error::Join(_) => Error::Join(Box::new(shared())),
            Error::ArchiveRefused(why) => Error::ArchiveRefused(why.clone()),
            Error::Remote { url, message } => {
                Error::Remote { url: url.clone(), message: message.clone() }
            }
            Error::SourceChangedWhileRead { differences } => {
                Error::SourceChangedWhileRead { differences: differences.clone() }
            }
            Error::LineOutgrowsMemory {
                offset,
                needs,
                holds,
                beside,
                allowance,
                holding,
                from,
                least,
            } => Error::LineOutgrowsMemory {
                offset: offset.clone(),
                needs: *needs,
                holds: *holds,
                beside: *beside,
                allowance: *allowance,
                holding: holding.clone(),
                from: *from,
                least: *least,
            },
            _ => Error::Io(IoError::other(shared())),
        }
    }
}

#[cfg(test)]
mod tests;
