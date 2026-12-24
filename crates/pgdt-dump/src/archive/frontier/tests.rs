//! A map told its entries' places one at a time, held to the one an archive
//! stating them opens with. What finds each place is `pgdt-mapping`'s
//! `tests/archive.rs`.

use std::sync::Arc;

use pgdt_fixtures::{archive_fixture, unplaced_archive};
use pgdt_io::LocalFileSource;
use pgdt_model::{ArchiveFormat, DumpIndex, EntryData};

use super::super::contents::Contents;
use super::super::{custom, mapped};
use super::{Frontier, mark_cut, reach};
use crate::map::check_tiling;

/// `bytes`' map, as its open builds it.
async fn opened(bytes: &[u8]) -> DumpIndex {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), bytes).unwrap();
    super::super::open(&LocalFileSource::open(file.path()).unwrap().into()).await.unwrap().unwrap()
}

/// `bytes`' map, as its open builds it where the file's length is not known.
fn opened_open(bytes: &[u8]) -> DumpIndex {
    let contents = Contents::read(bytes, ArchiveFormat::Custom, 0).ok().unwrap();
    mapped::map(&contents, custom::place(&contents, None).unwrap()).unwrap()
}

/// Where `index`'s entries are, in its order.
fn places(index: &DumpIndex) -> Vec<u64> {
    let place = |entry: &pgdt_model::ArchiveEntry| match entry.data {
        EntryData::At(at) => Some(at),
        EntryData::None | EntryData::Unplaced | EntryData::Cut => None,
    };
    index.archive.as_ref().unwrap().entries.iter().filter_map(place).collect()
}

/// **Placed in turn, an archive stating nothing becomes the map of the one
/// stating it all**, tiling the file at every step, large objects found among
/// them; and cut at any of them, it and one stating its places agree on which
/// entries are past the end.
#[tokio::test]
async fn a_map_placed_in_turn_is_the_one_that_states_its_places() {
    for (version, schema) in [(13, "edge_cases"), (16, "objects"), (18, "objects")] {
        let bytes = std::fs::read(archive_fixture(version, schema, "custom").0).unwrap();
        let stated = opened(&bytes).await;
        let places = places(&stated);
        let unplaced = unplaced_archive(&bytes, &places);
        let size = bytes.len() as u64;
        let ends = places.iter().copied().skip(1).chain([size]);
        for stop in 0..=places.len() {
            let mut index = opened(&unplaced).await;
            assert!(index.archive.as_ref().unwrap().unplaced());
            let shared = Arc::clone(index.archive.as_ref().unwrap());
            let mut frontier = Frontier::of(&index);
            for (&start, end) in places.iter().zip(ends.clone()).take(stop) {
                let at = frontier.expect("an entry left to place");
                assert_eq!(at.start(&index), start);
                frontier = at.place(&mut index, end, Some(size));
                assert_eq!(check_tiling(&index.spans, size), [], "{version} {schema}: {start}");
                let found = Frontier::of(&index).map(|at| (at.entry, at.span));
                assert_eq!(found, frontier.map(|at| (at.entry, at.span)));
            }
            assert!(shared.unplaced(), "another holder's is left as it was");
            let Some(at) = frontier else {
                assert_eq!((stop, &index), (places.len(), &stated), "{version} {schema}");
                continue;
            };
            let name = Arc::clone(at.entry(&index));
            at.cut(&mut index);
            assert_eq!(check_tiling(&index.spans, size), [], "{version} {schema}: cut");
            assert_eq!(index.archive.as_ref().unwrap().cut(), Some(&name));
            assert!(Frontier::of(&index).is_none());
            let mut other = stated.clone();
            mark_cut(&mut other, &name);
            assert_eq!(index.archive, other.archive);
        }
    }
}

/// **A file ending where an entry does holds none after it**, as one ending
/// where its table of contents does holds none at all.
#[tokio::test]
async fn a_file_ending_at_an_entry_s_end_is_cut_there() {
    let bytes = std::fs::read(archive_fixture(16, "edge_cases", "custom").0).unwrap();
    let places = places(&opened(&bytes).await);
    let unplaced = unplaced_archive(&bytes, &places);
    for (whole, &end) in places.iter().enumerate() {
        let mut index = opened(&unplaced[..end as usize]).await;
        for &next in &places[1..=whole] {
            let at = Frontier::of(&index).unwrap();
            let left = at.place(&mut index, next, Some(end));
            assert_eq!(left.is_none(), next == end);
        }
        assert!(Frontier::of(&index).is_none(), "{whole}");
        assert_eq!(check_tiling(&index.spans, end), [], "{whole}");
        let archive = index.archive.as_ref().unwrap();
        let held = archive.entries.iter().filter(|entry| entry.data != EntryData::None);
        assert!(archive.cut() == held.clone().nth(whole).map(|entry| &entry.name), "{whole}");
        assert!(!archive.unplaced());
    }
}

/// **Where the file's length is not known, the map ends as far as the archive
/// says it runs, and grows as its entries are placed**, tiling what is known at
/// every step; told the file's length, it is the map of the file whose length
/// was known, whether it states its places or a pass found them
/// (`docs/design/decisions.md`, "D315").
#[tokio::test]
async fn a_map_of_a_file_of_no_known_length_grows_into_the_one_that_knows_it() {
    for (version, schema) in [(13, "edge_cases"), (16, "objects"), (18, "objects")] {
        let bytes = std::fs::read(archive_fixture(version, schema, "custom").0).unwrap();
        let stated = opened(&bytes).await;
        let places = places(&stated);
        let size = bytes.len() as u64;

        let mut open = opened_open(&bytes);
        let last = *places.last().unwrap();
        assert_eq!(open.scanned_through, last, "{version} {schema}: as far as it states");
        assert_eq!(check_tiling(&open.spans, last), [], "{version} {schema}");
        reach(&mut open, size);
        assert_eq!(open, stated, "{version} {schema}: stated");

        let unplaced = unplaced_archive(&bytes, &places);
        let mut index = opened_open(&unplaced);
        let contents_end = index.scanned_through;
        assert_eq!(contents_end, places[0], "{version} {schema}: its table of contents");
        assert_eq!(check_tiling(&index.spans, contents_end), [], "{version} {schema}");
        let ends = places.iter().copied().skip(1).chain([size]);
        let mut frontier = Frontier::of(&index);
        for (&start, end) in places.iter().zip(ends) {
            let at = frontier.expect("an entry left to place");
            assert_eq!(at.start(&index), start);
            frontier = at.place(&mut index, end, None);
            assert_eq!(index.scanned_through, end, "{version} {schema}: {start}");
            assert_eq!(check_tiling(&index.spans, end), [], "{version} {schema}: {start}");
        }
        assert!(frontier.is_none(), "{version} {schema}: every entry placed");
        reach(&mut index, size);
        assert_eq!(index, stated, "{version} {schema}: found");
    }
}
