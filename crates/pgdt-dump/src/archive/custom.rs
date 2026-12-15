//! Where a `--format=custom` archive's data is ([`place`]): in the one file, as
//! its table of contents says or does not
//! (`docs/design/postgres-invariants.md`, I109, I110).

use pgdt_core::Result;
use pgdt_model::{ArchiveFormat, EntryData};

use super::contents::{Contents, DataPlace};
use super::mapped::{Placed, Placing, damaged};

/// **Each entry's data in the file of `size` bytes**, every one unplaced where
/// one is (`docs/design/decisions.md`, "D307"), and one past the file's end cut.
pub(super) fn place(contents: &Contents<'_>, size: u64) -> Result<Placing> {
    let all = all_placed(contents)?;
    let entries = contents.entries.iter().map(|entry| {
        let data = match entry.data {
            DataPlace::None => EntryData::None,
            DataPlace::At(at) if all && at < size => EntryData::At(at),
            _ if !all && contents.end < size => EntryData::Unplaced,
            // The file ends ahead of it.
            _ => EntryData::Cut,
        };
        let start = match data {
            EntryData::At(at) => at,
            EntryData::None | EntryData::Unplaced | EntryData::Cut => size,
        };
        // Every entry of one is written alike (I112).
        let method = (data != EntryData::None).then_some(contents.method);
        Placed { data, start, method, file: None }
    });
    let entries: Vec<Placed> = entries.collect();
    let placed = entries.iter().any(|entry| matches!(entry.data, EntryData::At(_)));
    let unscanned = !placed && contents.end < size;
    Ok(Placing { format: ArchiveFormat::Custom, size, unscanned, entries })
}

/// Whether every entry holding data says where it is, each past the last and
/// all past the table of contents, as they are written (I109).
fn all_placed(contents: &Contents<'_>) -> Result<bool> {
    let (mut after, mut placed) = (contents.end, true);
    for entry in &contents.entries {
        match entry.data {
            DataPlace::None => {}
            DataPlace::Unplaced | DataPlace::File(_) => placed = false,
            DataPlace::At(at) if at >= after => after = at.saturating_add(1),
            DataPlace::At(at) => {
                let found = format!(
                    "entry {}, its data at byte {at}, ahead of what is written before it",
                    entry.dump_id
                );
                return Err(damaged(entry.start, found));
            }
        }
    }
    Ok(placed)
}
