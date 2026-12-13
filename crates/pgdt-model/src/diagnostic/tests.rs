use super::*;

fn tiling_message(issues: Vec<TilingIssue>) -> String {
    Finding::message(&<Diagnostic as DiagnosticExt>::tiling_broken(issues))
}

/// **A tiling failure is tallied by kind**: a discontinuity is a gap or an
/// overlap by whether the next span starts past this one's end, every kind
/// is named in `TilingIssue`'s order, and a kind with none is left out.
#[test]
fn a_tiling_failure_names_each_kind_it_counts() {
    let gap =
        |after_index| TilingIssue::Discontinuity { after_index, span_end: 10, next_start: 12 };
    let overlap = TilingIssue::Discontinuity { after_index: 3, span_end: 10, next_start: 8 };
    assert_eq!(
        tiling_message(vec![gap(0), overlap, gap(5)]),
        "the file map does not tile the file (2 gap(s), 1 overlap(s)) — this is a pgdt bug, \
         please report it"
    );
    assert_eq!(
        tiling_message(vec![
            TilingIssue::Empty { index: 1 },
            TilingIssue::OutOfOrder { index: 2 },
            TilingIssue::DoesNotStartAtZero { first_start: 4 },
            TilingIssue::DoesNotReachEnd { last_end: 10, expected_end: 20 },
        ]),
        "the file map does not tile the file (1 span(s) out of order, not starting at byte 0, \
         not reaching the end of the file, 1 empty span(s)) — this is a pgdt bug, please report it"
    );
    assert_eq!(
        tiling_message(vec![TilingIssue::DoesNotReachEnd { last_end: 0, expected_end: 20 }]),
        "the file map does not tile the file (not reaching the end of the file) — this is a pgdt \
         bug, please report it"
    );
}

/// **A TimescaleDB finding names its database only where the dump does**,
/// the first absent chunk and how many more, and which tables an unreadable
/// catalog leaves unread with their descendants.
#[test]
fn a_timescaledb_finding_names_what_it_is_about() {
    let names = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let absent = <Diagnostic as DiagnosticExt>::timescale_chunks_absent(
        Some("tsdb".to_owned()),
        "public.metrics".to_owned(),
        names(&[
            "_timescaledb_internal._hyper_1_1_chunk",
            "_timescaledb_internal._hyper_1_2_chunk",
        ]),
    );
    assert_eq!(
        absent.message(),
        "the TimescaleDB catalog of hypertable `public.metrics` in database `tsdb` lists chunk \
         `_timescaledb_internal._hyper_1_1_chunk` and 1 more that the file does not hold; read \
         as absent, as a restore of this file lacks them"
    );
    let root = <Diagnostic as DiagnosticExt>::timescale_root_rows(None, "public.m".to_owned(), 2);
    assert!(
        root.message().starts_with("TimescaleDB hypertable `public.m` holds 2 row(s) in its root")
    );
    let unreadable = |hypertables| {
        <Diagnostic as DiagnosticExt>::timescale_catalog_unreadable(
            None,
            names(&["dimension_slice.chunk_id"]),
            Vec::new(),
            hypertables,
        )
        .message()
    };
    assert_eq!(
        unreadable(Some(names(&["public.m"]))),
        "the TimescaleDB catalog lacks `dimension_slice.chunk_id`: each hypertable its rows name \
         and the file holds a chunk of is not read with its descendants, and each chunk reads \
         under its own name, unchecked for compression"
    );
    assert!(unreadable(None).contains(": every table with a descendant is not read"));
}

/// **What refuses a read is named by its finding**: a partition root's
/// blocks by offset and the partitions they hold, or every one below it
/// where a block's TOC entry names none; a hypertable's compressed chunks,
/// the first and how many more.
#[test]
fn a_refusal_s_finding_names_what_refuses() {
    let names = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let through = |partitions| {
        <Diagnostic as DiagnosticExt>::partitions_through_root(
            Some("app".to_owned()),
            "public.reading".to_owned(),
            vec![Position::in_file(120), Position::in_file(480)],
            partitions,
        )
        .message()
    };
    assert_eq!(
        through(Some(names(&["public.reading_2021", "public.reading_2020_north"]))),
        "partition root `public.reading` in database `app` has its partitions' rows written \
         through it, in the blocks at offsets 120, 480, and which partition a row belongs \
         to is not read: each partition they hold, `public.reading_2021` and 1 more, refuses \
         read under its own name, with its descendants or alone, as does each partitioned table \
         below `public.reading` read with its descendants; `public.reading` read with its \
         descendants holds them whole"
    );
    assert!(through(None).contains("is not read: each partition below it refuses read"));
    let compressed = <Diagnostic as DiagnosticExt>::timescale_chunks_compressed(
        None,
        "public.metrics".to_owned(),
        names(&[
            "_timescaledb_internal._hyper_1_2_chunk",
            "_timescaledb_internal._hyper_1_3_chunk",
        ]),
    );
    assert_eq!(compressed.severity(), Severity::Warning);
    assert!(compressed.message().starts_with(
        "TimescaleDB hypertable `public.metrics` has chunk `_timescaledb_internal._hyper_1_2_chunk` \
         and 1 more whose rows are compressed, which are not decoded: `public.metrics` refuses \
         read with its descendants"
    ));
}

/// **A partition written through its root in another order names both
/// orders**, the partition's first, and the runs by offset.
#[test]
fn a_reordered_partition_s_finding_names_both_orders() {
    let names = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let reordered = <Diagnostic as DiagnosticExt>::partition_columns_reordered(
        None,
        "public.shuffle".to_owned(),
        "public.shuffle_z".to_owned(),
        names(&["id", "m", "note"]),
        names(&["note", "m", "id"]),
        vec![Position::in_file(9120)],
    );
    assert_eq!(reordered.severity(), Severity::Warning);
    assert_eq!(
        reordered.message(),
        "partition `public.shuffle_z` is written through its root `public.shuffle` by INSERT \
         statements naming no columns, at offsets 9120: pg_dump lists its values in its own \
         column order (note, m, id), and they are read in `public.shuffle`'s (id, m, note), as a \
         restore reads them — a value a column of `public.shuffle` refuses is a refused field, \
         and one it holds is read in that column"
    );
}
