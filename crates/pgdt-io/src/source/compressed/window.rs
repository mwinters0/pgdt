//! Where a unit decode reads its checkpoint's window from, whatever the
//! codec: the trait a cache, a first pass or a test implements, so a codec's
//! index carries its windows beside it without holding them.

/// Where a unit decode reads its checkpoint's window from: the plaintext
/// before the checkpoint that a decode resuming there leans on — a gzip
/// member's last 32 KiB, a linked lz4 frame's last 64 KiB — which the forward
/// pass that placed the checkpoint handed out as it did.
///
/// **Implemented by whoever keeps the windows** — a cache, which holds them in
/// a section of its own read positionally; a first pass, which writes those it
/// places to a file of its own and reads them as the section is; or a test's
/// memory.
pub trait WindowProvider: Send + Sync {
    /// Fill `out` with the window of checkpoint `checkpoint` — the one unit
    /// `checkpoint` begins at, or an incomplete index's last, which begins
    /// none yet: exactly the length its index states, which `out` is long.
    /// Never asked for an empty one.
    fn read_window(&self, checkpoint: usize, out: &mut [u8]) -> std::io::Result<()>;
}

/// Each checkpoint's window, held in memory: a test's provider, standing in
/// for the cache's window section.
#[cfg(any(test, feature = "test-support"))]
pub(crate) struct HeldWindows(pub(crate) Vec<Vec<u8>>);

#[cfg(any(test, feature = "test-support"))]
impl WindowProvider for HeldWindows {
    fn read_window(&self, checkpoint: usize, out: &mut [u8]) -> std::io::Result<()> {
        out.copy_from_slice(&self.0[checkpoint]);
        Ok(())
    }
}
