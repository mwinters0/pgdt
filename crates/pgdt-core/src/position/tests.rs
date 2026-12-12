use super::*;

/// An entry at `place` of a table of contents, listed under `dump_id`.
fn entry(place: u32, dump_id: u32, table: Option<&str>) -> Arc<EntryName> {
    let kind = if table.is_some() { "TABLE DATA" } else { "BLOBS" };
    Arc::new(EntryName { place, dump_id, kind: kind.into(), table: table.map(str::to_owned) })
}

/// **A position prints as what a message puts after "offset"**: the bare
/// number in a file, and in an entry the entry as `pg_restore -l` lists it
/// too.
#[test]
fn a_position_prints_its_offset_and_the_entry_it_is_in() {
    assert_eq!(Position::in_file(93).to_string(), "93");
    let big = Position::in_entry(entry(7, 3456, Some("public.big")), 93);
    assert_eq!(big.to_string(), "93 of entry 3456 (TABLE DATA public.big)");
    let blobs = Position::in_entry(entry(8, 3457, None), 0);
    assert_eq!(blobs.to_string(), "0 of entry 3457 (BLOBS)");
}

/// **Positions order as the dump does**: the file's own bytes, then each
/// entry's in the order the table of contents lists them — whatever their dump
/// IDs or their tables — and by offset within one.
#[test]
fn positions_order_by_entry_and_then_offset() {
    let (first, second) = (entry(1, 90, Some("public.z")), entry(2, 12, Some("public.a")));
    let in_order = [
        Position::in_file(0),
        Position::in_file(u64::MAX),
        Position::in_entry(Arc::clone(&first), 0),
        Position::in_entry(Arc::clone(&first), 500),
        Position::in_entry(Arc::clone(&second), 0),
        Position::in_entry(second, 3),
    ];
    assert!(in_order.is_sorted_by(|a, b| a < b), "{in_order:?}");
}

/// **A position derived from another is in the same entry**, or the file, and
/// equals one made there.
#[test]
fn a_position_derived_from_another_is_in_what_that_one_is_in() {
    assert_eq!(Position::in_file(9).at(40), Position::in_file(40));
    let name = entry(1, 5, Some("public.t"));
    let start = Position::in_entry(Arc::clone(&name), 0);
    assert_eq!(start.at(40), Position::in_entry(entry(1, 5, Some("public.t")), 40));
    assert_eq!(start.at(30).past(10), start.at(40));
    assert_eq!((start.at(40).offset(), start.at(40).entry()), (40, Some(&*name)));
    assert_ne!(start.at(40), Position::in_file(40));
}
