//! A frame's last plaintext, up to its window: what a checkpoint inside it
//! hands a resume as history.
//!
//! A ring, so a block's plaintext is copied in once however large the
//! window — 128 MiB for `long` — and filled only as far as the frame's
//! plaintext reaches. Its capacity grows by doubling and is kept across
//! frames, so it passes a window that is no power of two, uncharged
//! (`docs/design/decisions.md`, "D287").

/// The last `cap` bytes pushed, oldest first.
#[derive(Debug, Default)]
pub(crate) struct Ring {
    buf: Vec<u8>,
    cap: usize,
    /// Where the oldest byte is once the ring is full.
    head: usize,
}

impl Ring {
    /// Empty, keeping at most `cap` bytes.
    pub(crate) fn reset(&mut self, cap: usize) {
        self.buf.clear();
        self.cap = cap;
        self.head = 0;
    }

    /// How many bytes it holds.
    pub(crate) fn len(&self) -> usize {
        self.buf.len()
    }

    /// Keeps the last `cap` bytes of what it held followed by `data`.
    pub(crate) fn push(&mut self, mut data: &[u8]) {
        if data.len() >= self.cap {
            self.buf.clear();
            self.buf.extend_from_slice(&data[data.len() - self.cap..]);
            self.head = 0;
            return;
        }
        if self.buf.len() < self.cap {
            let fill = (self.cap - self.buf.len()).min(data.len());
            self.buf.extend_from_slice(&data[..fill]);
            data = &data[fill..];
        }
        while !data.is_empty() {
            let n = (self.cap - self.head).min(data.len());
            self.buf[self.head..self.head + n].copy_from_slice(&data[..n]);
            self.head = (self.head + n) % self.cap;
            data = &data[n..];
        }
    }

    /// Appends what it holds to `out`, oldest first.
    pub(crate) fn copy_to(&self, out: &mut Vec<u8>) {
        if self.buf.len() < self.cap {
            out.extend_from_slice(&self.buf);
        } else {
            out.extend_from_slice(&self.buf[self.head..]);
            out.extend_from_slice(&self.buf[..self.head]);
        }
    }
}

#[cfg(test)]
mod tests;
