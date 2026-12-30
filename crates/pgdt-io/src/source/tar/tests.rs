//! A tar's headers read as `pg_restore` reads them, the hop to an entry's
//! member, the member read as the file's bytes, and that it answers for every
//! method of the trait.

use super::*;
use crate::source::{CompressedFileSource, OwnedSource};
use crate::test_support::{gzip_test_payload, seek_table_of, source_of, xz_compress};
use crate::{BuiltOver, Extent, PartitionBoundaries, Recommendation};

/// A ustar header for the member `name` of `size` bytes, its size written by
/// `size_field` where given.
fn header(name: &str, size: u64, size_field: Option<[u8; 12]>) -> [u8; TAR_BLOCK] {
    let mut block = [0; TAR_BLOCK];
    block[..name.len()].copy_from_slice(name.as_bytes());
    block[100..108].copy_from_slice(b"0000600\0");
    let size = size_field.unwrap_or_else(|| {
        let mut field = [0; 12];
        field[..11].copy_from_slice(format!("{size:011o}").as_bytes());
        field
    });
    block[SIZE].copy_from_slice(&size);
    block[156] = b'0';
    block[MAGIC..MAGIC + 8].copy_from_slice(b"ustar\x0000");
    let sum = checksum(&block);
    block[CHECKSUM].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    block
}

/// A tar of `members`, each padded to a block, ending in two blocks of zeros.
fn tar(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, data) in members {
        out.extend(header(name, data.len() as u64, None));
        out.extend(*data);
        out.resize(out.len().next_multiple_of(TAR_BLOCK), 0);
    }
    out.extend([0; 2 * TAR_BLOCK]);
    out
}

/// Entry `dump_id`, a table's rows, or large objects where `rows` is false.
fn named(dump_id: u32, rows: bool) -> Arc<EntryName> {
    let (kind, table) = match rows {
        true => ("TABLE DATA".into(), Some("public.t".into())),
        false => ("BLOBS".into(), None),
    };
    Arc::new(EntryName { place: 1, dump_id, kind, table })
}

fn file_of(bytes: &[u8]) -> (tempfile::NamedTempFile, OwnedSource) {
    let (file, local) = source_of(bytes);
    (file, local.into())
}

/// **A header is what `pg_restore` takes for one**: its checksum holding, its
/// size octal or from 8 GiB base 256, and of the three magics one where a file
/// is told for a tar by it.
#[test]
fn a_header_is_read_as_pg_restore_reads_it() {
    let read = |block: &[u8; TAR_BLOCK]| TarBlock::of(block);
    let member = |name: &str, size, ustar| TarBlock::Member { name: name.into(), size, ustar };
    assert_eq!(read(&header("toc.dat", 1234, None)), member("toc.dat", 1234, true));
    let mut huge = [0; 12];
    huge[0] = 0x80;
    huge[6..].copy_from_slice(&[0x02, 0, 0, 0, 0, 1]);
    assert_eq!(read(&header("3.dat", 0, Some(huge))), member("3.dat", (2 << 40) + 1, true));
    let long = "x".repeat(100);
    assert_eq!(read(&header(&long, 0, None)), member(&long, 0, true));
    for (magic, ustar) in
        [(&b"ustar  \0"[..], true), (b"ustar00\0", true), (b"ustar\x0001", false), (b"\0", false)]
    {
        let mut block = header("toc.dat", 7, None);
        block[MAGIC..MAGIC + 8].fill(0);
        block[MAGIC..MAGIC + magic.len()].copy_from_slice(magic);
        let sum = checksum(&block);
        block[CHECKSUM].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        assert_eq!(read(&block), member("toc.dat", 7, ustar), "{magic:?}");
    }
    assert_eq!(read(&[0; TAR_BLOCK]), TarBlock::Zeros);
    let mut damaged = header("toc.dat", 7, None);
    damaged[0] = b'T';
    assert_eq!(read(&damaged), TarBlock::Damaged);
    assert_eq!(TarBlock::leading(&damaged[..TAR_BLOCK - 1]), None);
}

/// **The hop finds an entry's member from where the last one's data ended**,
/// passing over a member named otherwise and a block of zeros; large objects
/// are their objects and the listing after them. A file ending first cuts the
/// entry, and a header that does not read is damage.
#[tokio::test]
async fn the_hop_finds_an_entry_s_member() {
    let bytes = tar(&[
        ("toc.dat", b"contents"),
        ("README", b"something else"),
        ("7.dat", b"rows\n\\.\n\n"),
        ("blob_16384.dat", b"one"),
        ("blob_16385.dat", b"two"),
        ("blobs.toc", b"16384 blob_16384.dat\n16385 blob_16385.dat\n"),
        ("restore.sql", b"--"),
    ]);
    let (_file, file) = file_of(&bytes);
    let cancel = CancellationToken::new();
    let end = member_end(file.as_ref(), 512 + 8, &named(7, true), &cancel).await.unwrap().unwrap();
    assert_eq!(end, 5 * 512 + 9);
    let end = member_end(file.as_ref(), end, &named(9, false), &cancel).await.unwrap().unwrap();
    assert_eq!(end, 11 * 512 + 42);
    assert!(tar_ends_whole(file.as_ref()).await.unwrap());

    // Zeros where a header is looked for are passed over.
    let mut padded = bytes[..1024].to_vec();
    padded.extend([0; TAR_BLOCK]);
    padded.extend(&bytes[1024..]);
    let (_padded, padded) = file_of(&padded);
    let at = member_end(padded.as_ref(), 520, &named(7, true), &cancel).await.unwrap();
    assert_eq!(at, Some(6 * 512 + 9));

    for cut in [520, 1024, 1500, 2048, 5 * 512 + 5] {
        let (_cut, cut) = file_of(&bytes[..cut]);
        match member_end(cut.as_ref(), 520, &named(7, true), &cancel).await {
            Err(Error::ArchiveRefused(ArchiveRefusal::EntryCut(of))) => assert_eq!(of.dump_id, 7),
            other => panic!("not cut: {other:?}"),
        }
        assert!(!tar_ends_whole(cut.as_ref()).await.unwrap());
    }
    // Not there at all: the hop runs past the end.
    let gone = member_end(file.as_ref(), 520, &named(8, true), &cancel).await;
    assert!(matches!(gone, Err(Error::ArchiveRefused(ArchiveRefusal::EntryCut(_)))), "{gone:?}");

    let mut damaged = bytes.clone();
    damaged[1024] ^= 1;
    let (_damaged, damaged) = file_of(&damaged);
    match member_end(damaged.as_ref(), 520, &named(7, true), &cancel).await {
        Err(Error::ArchiveRefused(ArchiveRefusal::EntryDamaged { dump_id: 7, offset, .. })) => {
            assert_eq!(offset, 1024);
        }
        other => panic!("not damaged: {other:?}"),
    }
    cancel.cancel();
    assert_eq!(member_end(file.as_ref(), 520, &named(7, true), &cancel).await.unwrap(), None);
}

/// **A member reads as the file's bytes from its data's first**, never past
/// its size, by either read and from any offset; its extent is its size, its
/// end the byte past its data, and the file ending inside it cuts its entry.
#[tokio::test]
async fn a_member_reads_its_own_bytes() {
    let rows = b"1\tone\n2\ttwo\n\\.\n\n";
    let bytes = tar(&[("toc.dat", b"contents"), ("README", b"else"), ("7.dat", rows)]);
    let (_file, file) = file_of(&bytes);
    let member = MemberSource::new(&file, 520, named(7, true));
    assert_eq!(member.data_end(), None);
    assert_eq!(member.extent().await.unwrap(), Extent::Exact(rows.len() as u64));
    assert_eq!(member.data_end(), Some(5 * 512 + rows.len() as u64));
    assert_eq!(&member.read_at_most(0, 1 << 10).await.unwrap()[..], rows);
    assert_eq!(&member.read_at_most(6, 6).await.unwrap()[..], b"2\ttwo\n");
    assert!(member.read_at_most(rows.len() as u64, 4).await.unwrap().is_empty());
    assert!(member.read_range(10, 100).await.is_err());

    let blocking = MemberSource::new(&file, 520, named(7, true));
    let read = blocking.blocking_read().unwrap();
    assert_eq!(&read.read_at_most(2, 4).unwrap()[..], b"one\n");
    assert_eq!(blocking.data_end(), member.data_end());

    let (_cut, cut) = file_of(&bytes[..5 * 512 + 4]);
    let member = MemberSource::new(&cut, 520, named(7, true));
    let read = member.read_at_most(0, 64).await;
    assert!(matches!(read, Err(Error::ArchiveRefused(ArchiveRefusal::EntryCut(_)))));
    let blocking = member.blocking_read().unwrap().read_at_most(0, 4).unwrap();
    assert_eq!(&blocking[..], b"1\ton");
    let past = member.blocking_read().unwrap().read_at_most(2, 64);
    assert!(matches!(past, Err(Error::ArchiveRefused(ArchiveRefusal::EntryCut(_)))));
}

/// **A member of a compressed tar is cut at its file's pallets' starts, counted
/// from its own first byte**: one lying further into the tar than it is long,
/// and over any range of it, asked ahead of any read, as a query's plan asks,
/// as after its header is read. A member somebody put ahead of it moves what
/// is asked ahead of a read off those starts, and inside the range still.
#[tokio::test]
async fn a_member_of_a_compressed_tar_is_cut_at_its_own_offsets() {
    let ahead = gzip_test_payload();
    let rows = &ahead[..ahead.len() / 4];
    for passed in [None, Some(("README", &ahead[..700]))] {
        let listed = [("toc.dat", &b"contents"[..]), ("6.dat", &ahead)];
        let members: Vec<_> = listed.into_iter().chain(passed).chain([("7.dat", rows)]).collect();
        let compressed = xz_compress(&tar(&members), &["--block-size=4096"]);
        let file = Arc::new(CompressedFileSource::open(compressed.path()).unwrap());
        let pallets: Vec<u64> =
            seek_table_of(file.dump()).block_ranges().map(|pallet| pallet.start).collect();
        let start = 1024 + 512 + ahead.len() as u64;
        let member = MemberSource::new(&OwnedSource::built(file), start, named(7, true));
        let advised = |range| {
            member.partitions(
                range,
                crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES,
                crate::DEFAULT_MEMORY_BUDGET,
            )
        };
        let cuts = |range: std::ops::Range<u64>| match advised(range).boundaries() {
            PartitionBoundaries::At(cuts) => cuts.clone(),
            PartitionBoundaries::Anywhere => panic!("a compressed file is cut at its pallets"),
        };
        let size = rows.len() as u64;
        let planned = cuts(0..size);
        assert_eq!(member.data_end(), None, "a plan reads nothing");
        assert_eq!(member.extent().await.unwrap(), Extent::Exact(size));
        let data = member.data_end().unwrap() - size;
        assert!(data > size && !data.is_multiple_of(4096), "{data}");
        for range in [0..size, 5000..size - 5000, 1..2] {
            let inside = |pallet: &u64| *pallet > data + range.start && *pallet < data + range.end;
            let own = pallets.iter().filter(|pallet| inside(pallet)).map(|pallet| pallet - data);
            assert_eq!(cuts(range.clone()), own.collect::<Vec<_>>(), "{range:?}");
        }
        assert!(cuts(0..size).len() > 10, "{size} bytes of rows");
        assert_eq!(planned == cuts(0..size), passed.is_none());
        assert!(planned.len() > 10 && planned.iter().all(|cut| (1..size).contains(cut)));
    }
}

/// **No method of the trait is left to its default here**, each answered by
/// the file beneath it but the member's own extent, and a member is cut among
/// readers as the file is.
#[tokio::test]
async fn every_method_of_the_trait_is_the_file_s() {
    fn declared<'t>(text: &'t str, opening: &str) -> Vec<&'t str> {
        let body = text.split_once(opening).unwrap().1.split_once("\n}\n").unwrap().0;
        let names = body.lines().filter_map(|line| line.strip_prefix("    fn "));
        let mut names: Vec<&str> =
            names.map(|rest| rest.split(['(', '<']).next().unwrap()).collect();
        names.sort_unstable();
        names
    }
    let methods = declared(include_str!("../../source.rs"), "pub trait ByteRangeSource");
    let answered = declared(include_str!("member.rs"), "impl ByteRangeSource for MemberSource");
    assert_eq!(answered, methods);

    let bytes = tar(&[("toc.dat", b"contents"), ("7.dat", b"rows\n\\.\n\n")]);
    let (_held, file) = file_of(&bytes);
    let member = MemberSource::new(&file, 520, named(7, true));
    let advice =
        member.partitions(0..9, crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES, crate::DEFAULT_MEMORY_BUDGET);
    assert_eq!(*advice.boundaries(), PartitionBoundaries::Anywhere);
    assert_eq!(
        member.default_workers(crate::RowWork::Passed),
        file.default_workers(crate::RowWork::Passed)
    );
    member.dump().set_entry_charge(crate::EntryCharge::passing(1, 1));
    assert_eq!(file.default_workers(crate::RowWork::Passed), Recommendation::Workers(1));
}

/// A file noting how far it is told a fold has come.
struct Told(Arc<dyn ByteRangeSource>, std::sync::Mutex<Vec<Option<u64>>>);

impl ByteRangeSource for Told {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<bytes::Bytes>> + Send + '_>> {
        self.0.read_range(offset, len)
    }
    fn extent(&self) -> std::pin::Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        self.0.extent()
    }
    fn hint_folded(&self, through: Option<u64>) {
        self.1.lock().unwrap().push(through);
    }
}

/// **A fold over a member is told its file in the file's own bytes.**
#[tokio::test]
async fn a_fold_over_a_member_tells_its_file_where_it_has_come_to() {
    let (_held, file) = file_of(&tar(&[("toc.dat", b"contents"), ("7.dat", b"rows\n\\.\n\n")]));
    let (told, file) = file.wrapped(|file| Told(file, std::sync::Mutex::default()));
    let member = MemberSource::new(&file, 1024, named(7, true));
    [Some(0), Some(5), None].into_iter().for_each(|through| member.hint_folded(through));
    assert_eq!(*told.1.lock().unwrap(), [Some(1536), Some(1541), None]);
}
