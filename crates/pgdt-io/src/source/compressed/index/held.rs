//! An index with places withdrawn, as a pass whose budget kept none of their
//! windows leaves it, the places chosen by the test that reads through it, in
//! this crate and above it under `test-support`: a pass's own are chosen by
//! how its windows compress.

use std::sync::Arc;

use super::super::budget::{CheckpointBudget, WindowSpend};
use super::super::deflate::GzipIndex;
use super::super::lz4::Lz4Index;
use super::super::window::HeldWindows;
use super::super::zstd::ZstdIndex;
use super::CompressionIndex;

/// `index`, complete and its windows at hand, without each checkpoint `left_out`
/// answers for, counted from the file's start at zero, which is never left out:
/// its parcel starts unchanged, the pallet before each running on past it, and
/// each counted as its budget's doing.
///
/// # Panics
///
/// Where `index` is an `.xz` file's, in which no pass places anything, or is
/// not such an index: a test's fixture, not a reader's input.
pub fn withdrawing(index: &CompressionIndex, left_out: impl Fn(usize) -> bool) -> CompressionIndex {
    let count = index.window_count().expect("an index a first pass builds");
    let kept: Vec<usize> = (0..count).filter(|&n| n == 0 || !left_out(n)).collect();
    let windows: Vec<Vec<u8>> = kept
        .iter()
        .map(|&n| {
            let mut window = vec![0; index.window_len(n).expect("a counted checkpoint")];
            index.read_window(n, &mut window).expect("its window at hand");
            window
        })
        .collect();
    let spend = Some(WindowSpend {
        budget: CheckpointBudget::DEFAULT,
        stored: windows.iter().map(|w| w.len() as u64).sum(),
        passed_over: (count - kept.len()) as u64,
    });
    let windows: Option<Arc<dyn super::WindowProvider>> = Some(Arc::new(HeldWindows(windows)));
    match index {
        CompressionIndex::Gzip(layout) => {
            let i = &layout.index;
            let index = pgdt_gzip_seek::Index::from_parts(
                i.framing(),
                i.spacing(),
                kept.iter().map(|&n| i.checkpoints()[n]).collect(),
                i.parcel_starts().to_vec(),
                i.member_count(),
                i.end(),
            );
            let index = index.expect("a complete index's parts");
            CompressionIndex::Gzip(GzipIndex { index, windows, spend })
        }
        CompressionIndex::Lz4(layout) => {
            let i = &layout.index;
            let index = pgdt_lz4_seek::Index::from_parts(
                i.spacing(),
                kept.iter().map(|&n| i.checkpoints()[n]).collect(),
                i.parcel_starts().to_vec(),
                i.frame_count(),
                i.largest_descriptor(),
                i.end(),
            );
            let index = index.expect("a complete index's parts");
            CompressionIndex::Lz4(Lz4Index { index, windows, spend })
        }
        CompressionIndex::Zstd(layout) => {
            let i = &layout.index;
            let index = pgdt_zstd_seek::Index::from_parts(
                i.spacing(),
                kept.iter().map(|&n| i.checkpoints()[n]).collect(),
                i.parcel_starts().to_vec(),
                i.frame_count(),
                i.largest_window(),
                i.end(),
            );
            let index = index.expect("a complete index's parts");
            CompressionIndex::Zstd(ZstdIndex { index, windows, spend })
        }
        CompressionIndex::Xz(_) => unreachable!("no first pass places an `.xz` file's"),
    }
}
