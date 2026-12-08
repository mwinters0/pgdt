use super::{CONTEXT_BYTES, Header};
use crate::error::Error;

/// A window is declared exactly where a descriptor can state it, and
/// rounded up to the next one it can where not.
#[test]
fn a_window_is_declared_at_the_least_descriptor_holding_it() {
    let exact = Header::declaring(2 << 20).unwrap();
    assert_eq!((exact.window, exact.window_log, exact.bytes[5]), (2 << 20, 21, 11 << 3));
    let between = Header::declaring((2 << 20) + 1).unwrap();
    assert_eq!(
        (between.window, between.window_log, between.bytes[5]),
        ((2 << 20) + (2 << 17), 22, 11 << 3 | 1)
    );
    assert_eq!(Header::declaring(1).unwrap().window, 1024);
    assert_eq!(Header::declaring(0), Err(Error::Window { size: 0 }));
    assert_eq!(Header::declaring((1 << 31) + 1), Err(Error::Window { size: (1 << 31) + 1 }));
}

/// **The context a decode's charge names is no larger than it says**: a
/// live libzstd decompression context, before any frame sizes its buffers.
#[test]
fn the_context_holds_no_more_than_its_charge() {
    let context = zstd_safe::DCtx::create();
    assert!(context.sizeof() as u64 <= CONTEXT_BYTES, "{} bytes", context.sizeof());
}
