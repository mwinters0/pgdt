use super::*;

/// The coverage line states a ratio only against an exact total: a first
/// pass that has not reached the end of its source says how far it read and
/// that the total is not known, rather than a percentage of a bound.
#[test]
fn the_completion_line_states_no_ratio_without_a_total() {
    assert_eq!(completion_line(25, Extent::Exact(100)), "Scan completion: 25% (25 bytes)");
    assert_eq!(completion_line(0, Extent::Exact(0)), "Scan completion: 100% (0 bytes)");
    assert_eq!(
        completion_line(25, Extent::Open { at_least: 40 }),
        "Scan completion: 25 bytes scanned; the total is not known until a scan reaches the end"
    );
}

/// **An archive's stored bytes are counted only where the file's length is
/// known**, its last entry ending where the file does
/// (`docs/design/decisions.md`, "D315").
#[tokio::test]
async fn an_archive_s_stored_bytes_wait_on_the_file_s_length() {
    let (path, _) = pgdt_fixtures::archive_fixture(16, "edge_cases", "custom");
    let origin = pgdt_io::Origin::local(&path);
    let opened = pgdt_dump::cache::CacheMode::DISABLED.open(&origin).await.unwrap();
    let index = opened.contents.unwrap().index;
    let size = std::fs::metadata(&path).unwrap().len();
    let known = archive_completion_line(&index, Extent::Exact(size));
    assert!(known.contains("stored bytes"), "{known}");
    let open = archive_completion_line(&index, Extent::Open { at_least: 0 });
    assert_eq!(known.split(" (").next(), Some(&*open));
}
