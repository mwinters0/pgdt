//! What a dump answers whichever source of it is asked, and its table of
//! indexes by stream.

use crate::test_support::*;
use crate::*;

use super::*;

/// An entry's name, its rows', at `place` in the table of contents.
fn named(place: u32) -> Arc<EntryName> {
    let (kind, table) = ("TABLE DATA".into(), Some("public.t".into()));
    Arc::new(EntryName { place, dump_id: 90 - place, kind, table })
}

/// **What a dump is, is asked of it through any source of it**
/// (`docs/design/decisions.md`, "D330"): an entry, a member, a wrapper and an
/// unseated pair answer the one dump's identity and hear one entry decode,
/// which the file's own advice is charged by.
#[tokio::test]
async fn a_dump_is_the_same_whichever_source_of_it_is_asked() {
    let (held, file) = source_of(b"0123456789");
    let (path, file) = (held.path(), OwnedSource::from(file));
    let sources = [
        file.wrap(|inner| inner),
        file.unseated(),
        EntrySource::new(&file, 0, named(1), None).into(),
        MemberSource::new(&file, 0, named(1)).into(),
    ];
    let modified = std::fs::metadata(path).unwrap().modified().unwrap();
    for (decoder, source) in (1..).zip(&sources) {
        let dump = source.dump();
        assert_eq!(dump.identity().stored_size().await.unwrap(), 10);
        assert_eq!(dump.identity().modified().await.unwrap(), Some(modified));
        assert!(!dump.is_fetched() && !dump.is_compressed() && dump.directory().is_none());
        dump.set_entry_decode(decoder);
        assert_eq!(file.default_worker_memory(1 << 10).unwrap().decoder(), decoder);
    }

    // The identity is live: a file grown is seen through each.
    std::fs::write(path, b"0123456789a").unwrap();
    for source in &sources {
        assert_eq!(source.dump().identity().stored_size().await.unwrap(), 11);
    }
}

/// **A pair identified otherwise changes no other pair's dump**, and shares
/// everything else known of it.
#[tokio::test]
async fn a_pair_identified_otherwise_is_the_same_dump_otherwise() {
    let (_held, file) = source_of(b"0123456789");
    let file = OwnedSource::from(file);
    let other = file.identified(Arc::new(BareSource));
    assert_eq!(other.dump().identity().stored_size().await.unwrap(), 0);
    assert_eq!(file.dump().identity().stored_size().await.unwrap(), 10);
    assert!(Arc::ptr_eq(&other.holdings().owned, &file.holdings().owned), "one owner");
    other.dump().set_entry_decode(7);
    assert_eq!(file.default_worker_memory(1 << 10).unwrap().decoder(), 7);
}

/// **Each stream's index is a row of the dump's table**, the file's own first
/// and the entries' in the archive's order, answered as it stands when it is
/// asked and replaced by the next filed for it.
#[test]
fn a_dump_s_streams_are_indexed_in_the_archive_s_order() {
    let (file, index) = gzip_indexed(&gzip_test_payload(), 64 << 10);
    let source = CompressedFileSource::with_index(file.path(), CompressionIndex::Gzip(index));
    let source = source.unwrap();
    let dump = source.dump();
    let whole = dump.compression_index().unwrap();
    assert!(dump.is_compressed() && dump.in_first_pass().is_none());

    let asked = Arc::new(AtomicU64::new(0));
    for place in [9, 2, 4, 2] {
        let (whole, asked) = (whole.clone(), Arc::clone(&asked));
        dump.file_index(Some(named(place)), move || {
            asked.fetch_add(1, Ordering::Relaxed);
            whole.clone()
        });
    }
    let streams: Vec<_> = dump.compression_indexes().into_iter().map(|(name, _)| name).collect();
    assert_eq!(streams, [None, Some(named(2)), Some(named(4)), Some(named(9))]);
    assert_eq!(asked.load(Ordering::Relaxed), 3, "each row asked once, the replaced one never");
}

/// **A first pass's index is the dump's until the indexed source's takes its
/// place**, under the lock the pass answers under: the codec named as in its
/// first pass until a read meets the end, and complete from then on.
#[tokio::test]
async fn a_first_pass_s_index_gives_way_to_the_indexed_source_s() {
    let payload = lz4_test_payload();
    let (file, _) = lz4_indexed(&payload, 64 << 10);
    let origin = Origin::local(file.path());
    let opened = open(&origin, KnownCompression::Unknown, &WindowStore::default()).await;
    let Recognized::Source(source) = opened.unwrap() else { panic!("nothing was known") };
    let dump = source.dump();
    assert_eq!(dump.in_first_pass(), Some("lz4"));
    source.read_at_most(0, 1000).await.unwrap();
    assert!(!dump.compression_index().unwrap().is_complete());
    let read = source.read_at_most(0, payload.len() + 1).await.unwrap();
    assert!(read[..] == payload[..]);
    assert_eq!(dump.in_first_pass(), None);
    assert!(dump.compression_index().unwrap().is_complete());
    assert_eq!(dump.compression_indexes().len(), 1, "one row, replaced");
}
