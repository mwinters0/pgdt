//! An entry's de-framing against its plaintext, whatever its chunks and its
//! reads; the walks it makes; what it refuses; and that it answers for every
//! method of the trait.

use std::sync::Mutex;

use pgdt_core::ArchiveRefusal;

use super::walk::{FRAMED_READ, entry_end, large_objects_end};
use super::*;
use crate::Parallelism;
use crate::test_support::{read_under, source_of};

mod compressed;

/// Entry `dump_id`, holding a table's rows.
fn named(dump_id: u32) -> Arc<EntryName> {
    let (kind, table) = ("TABLE DATA".into(), Some("public.t".into()));
    Arc::new(EntryName { place: 3, dump_id, kind, table })
}

/// The uncompressed entry `dump_id` at `start` of `file`.
fn plain_entry(file: &OwnedSource, start: u64, dump_id: u32) -> EntrySource {
    EntrySource::new(file, start, named(dump_id), None)
}

/// `WriteInt`'s encoding of a length.
fn length(bytes: usize) -> Vec<u8> {
    [&[0][..], &(bytes as u32).to_le_bytes()].concat()
}

/// The data block of entry `dump_id` holding `plain` in chunks of `chunk`
/// bytes, behind `ahead` bytes of something else and ahead of another's.
fn framed(plain: &[u8], chunk: usize, ahead: usize, dump_id: u32) -> Vec<u8> {
    let mut out = vec![b'#'; ahead];
    out.push(1);
    out.extend(length(dump_id as usize));
    for chunk in plain.chunks(chunk) {
        out.extend(length(chunk.len()));
        out.extend(chunk);
    }
    out.extend(length(0));
    out.extend([1; 64]);
    out
}

/// `bytes` bytes, no two runs of them alike.
fn plaintext(bytes: usize) -> Vec<u8> {
    (0u32..).flat_map(|i| format!("{i}\n").into_bytes()).take(bytes).collect()
}

/// What a [`Watched`] file is told or asked.
#[derive(Default)]
struct Heard {
    reads: Vec<(u64, usize)>,
    asked: Vec<&'static str>,
}

/// A file counting the reads made of it, giving a synchronous one only where
/// `blocks`, and noting each other method it hears.
struct Watched {
    file: crate::LocalFileSource,
    blocks: bool,
    heard: Arc<Mutex<Heard>>,
}

impl Watched {
    fn over(file: crate::LocalFileSource, blocks: bool) -> Arc<Self> {
        Arc::new(Self { file, blocks, heard: Arc::default() })
    }

    /// It, a wrapper over its file, paired with its file's owner.
    fn owned(self: &Arc<Self>) -> OwnedSource {
        OwnedSource::paired(Arc::clone(self) as _, self.file.holdings().clone())
    }

    fn note(&self, method: &'static str) {
        self.heard.lock().unwrap().asked.push(method);
    }

    /// The bytes read of it since last asked.
    fn read(&self) -> usize {
        let reads = std::mem::take(&mut self.heard.lock().unwrap().reads);
        reads.iter().map(|(_, len)| len).sum()
    }
}

struct WatchedRead(Arc<dyn BlockingRead>, Arc<Mutex<Heard>>);

impl BlockingRead for WatchedRead {
    fn read_range(&self, _: u64, _: usize) -> Result<Bytes> {
        panic!("an entry's reads may pass the file's end")
    }
    fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes> {
        self.1.lock().unwrap().reads.push((offset, len));
        self.0.read_at_most(offset, len)
    }
}

impl ByteRangeSource for Watched {
    fn read_range(
        &self,
        _: u64,
        _: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        panic!("an entry's reads may pass the file's end")
    }
    fn read_at_most(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        self.heard.lock().unwrap().reads.push((offset, len));
        self.file.read_at_most(offset, len)
    }
    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        let read = self.file.blocking_read()?;
        self.blocks.then(|| Arc::new(WatchedRead(read, Arc::clone(&self.heard))) as _)
    }
    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        panic!("the file's extent is not its entry's")
    }
    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        self.note("modified");
        self.file.modified()
    }
    fn stored_size(&self) -> Pin<Box<dyn Future<Output = Result<u64>> + Send + '_>> {
        self.note("stored_size");
        self.file.stored_size()
    }
    fn hint_floor(&self, _: Option<RunFloor>) {
        self.note("hint_floor");
    }
    fn hint_entry_decode(&self, _: u64) {
        self.note("hint_entry_decode");
    }
    fn hint_cancellation(&self, _: CancellationToken) {
        self.note("hint_cancellation");
    }
    fn directory(&self) -> Option<&crate::DirectoryFiles> {
        self.note("directory");
        self.file.directory()
    }
    fn remote_identity(&self) -> Option<RemoteIdentity> {
        self.note("remote_identity");
        None
    }
    fn hint_in_flight_identity(&self, _: bool) {
        self.note("hint_in_flight_identity");
    }
    fn in_flight_unchecked(&self) -> Option<String> {
        self.note("in_flight_unchecked");
        None
    }
    fn complete_reads(&self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        self.note("complete_reads");
        Box::pin(async { Ok(()) })
    }
}

/// **Every read answers the plaintext's own bytes**, short only at its end,
/// whatever its chunks, its length and its place, and whichever way the file
/// is read; and the extent is open until a read meets the end.
#[tokio::test]
async fn a_read_answers_the_entry_s_plaintext() {
    let plain = plaintext(300_000);
    for (chunk, blocks) in [(1, true), (3, false), (90, true), (4096, true), (1 << 20, false)] {
        let (_file, local) = source_of(&framed(&plain, chunk, 1000, 77));
        let entry = plain_entry(&Watched::over(local, blocks).owned(), 1000, 77);
        assert_eq!(entry.extent().await.unwrap(), Extent::Open { at_least: 0 });
        for len in [1, 5, 100_000, 400_000] {
            for at in [0, 1, 89, 90, 91, 150_000, 299_999, 300_000, 300_007] {
                let want = &plain[at.min(plain.len())..(at + len).min(plain.len())];
                let read = entry.read_at_most(at as u64, len).await.unwrap();
                assert!(read == want, "{chunk}: {len} at {at}, {} read", read.len());
                let exact = entry.read_range(at as u64, len).await;
                match want.len() == len {
                    true => assert!(exact.unwrap() == want),
                    false => match exact {
                        Err(Error::Io(e)) => assert_eq!(e.kind(), ErrorKind::UnexpectedEof),
                        other => panic!("{chunk}: {len} at {at}: {other:?}"),
                    },
                }
            }
        }
        assert_eq!(entry.extent().await.unwrap(), Extent::Exact(300_000));
    }
}

/// **An entry of no bytes ends where it starts.**
#[tokio::test]
async fn an_entry_of_no_chunk_is_empty() {
    let (_file, local) = source_of(&framed(b"", 1, 0, 1));
    let entry = plain_entry(&local.into(), 0, 1);
    assert!(entry.read_at_most(0, 10).await.unwrap().is_empty());
    assert_eq!(entry.extent().await.unwrap(), Extent::Exact(0));
}

/// **Readers going on through an entry each read it once**: two taken in turns
/// cost the file what their own stretches hold, not a walk from its start a
/// read, and what one passes over inside a chunk it does not read.
#[tokio::test]
async fn a_reader_goes_on_from_where_it_stopped() {
    let plain = plaintext(4 << 20);
    let (_file, local) = source_of(&framed(&plain, 100, 0, 5));
    let file = Watched::over(local, true);
    let entry = plain_entry(&file.owned(), 0, 5);
    let (chunk, half) = (64 * 1024, 2u64 << 20);
    entry.read_range(half, chunk).await.unwrap();
    file.read();
    for step in 0..31 {
        for from in [0, half + chunk as u64] {
            let at = from + step * chunk as u64;
            let read = entry.read_range(at, chunk).await.unwrap();
            assert!(read == plain[at as usize..at as usize + chunk]);
        }
    }
    let (read, wanted) = (file.read(), 62 * chunk);
    assert!(read < wanted * 5 / 4, "{read} bytes read for {wanted}");

    let (_file, local) = source_of(&framed(&plain, 4 << 20, 0, 5));
    let file = Watched::over(local, true);
    let entry = plain_entry(&file.owned(), 0, 5);
    entry.read_range(3 << 20, 10).await.unwrap();
    assert!(file.read() < 4 * FRAMED_READ);
}

/// **What is not the entry's data is refused by the byte it is at**: another
/// entry's block, and a length no chunk has; and a file ending inside it as cut
/// short there, by a walk over it as by a read.
#[tokio::test]
async fn data_that_is_not_the_entry_s_is_damaged() {
    let plain = plaintext(10_000);
    let whole = framed(&plain, 1000, 20, 9);
    let refused = |bytes: Vec<u8>, dump_id| async move {
        let (_file, local) = source_of(&bytes);
        let entry = plain_entry(&local.into(), 20, dump_id);
        match entry.read_at_most(0, 10_000).await {
            Err(Error::ArchiveRefused(ArchiveRefusal::EntryDamaged {
                dump_id: named,
                offset,
                found,
            })) => {
                assert_eq!(named, dump_id);
                (offset, found)
            }
            other => panic!("not refused: {other:?}"),
        }
    };
    let (offset, found) = refused(whole.clone(), 8).await;
    assert_eq!((offset, found.as_str()), (20, "a data block of type 1, entry 9's"));
    let mut signed = whole.clone();
    signed[26 + 1005] = 1;
    let (offset, found) = refused(signed, 9).await;
    assert_eq!((offset, found.as_str()), (1031, "a chunk's length whose sign is the byte 1"));
    for cut in [10, 20, 25, 26, 28, 31, 500, 1031, 1033, 10_070] {
        let (_file, local) = source_of(&whole[..cut]);
        let file = OwnedSource::from(local);
        let read = plain_entry(&file, 20, 9).read_at_most(0, 10_001).await.map(drop);
        let walked = entry_end(file.as_ref(), 20, &named(9), &CancellationToken::new()).await;
        for refused in [read, walked.map(drop)] {
            match refused {
                Err(Error::ArchiveRefused(ArchiveRefusal::EntryCut(of))) => {
                    assert_eq!(of, named(9), "{cut}");
                }
                other => panic!("{cut}: {other:?}"),
            }
        }
    }
}

/// The data block of entry `dump_id` holding large objects, each its OID and
/// what it holds, in chunks of `chunk` bytes.
fn objects(objects: &[(u32, &[u8])], chunk: usize, dump_id: u32) -> Vec<u8> {
    let mut out = [&[3][..], &length(dump_id as usize)].concat();
    for (oid, plain) in objects {
        // Written as the integer its bits are.
        let oid = *oid as i32;
        out.push(u8::from(oid < 0));
        out.extend(oid.unsigned_abs().to_le_bytes());
        for chunk in plain.chunks(chunk) {
            out.extend(length(chunk.len()));
            out.extend(chunk);
        }
        out.extend(length(0));
    }
    out.extend(length(0));
    out
}

/// **A walk ends where the next entry starts**, over a table's rows and over
/// large objects, whatever their chunks and whichever way the file is read; it
/// reads past no more than a chunk it can pass over; and a read that met its
/// entry's end found the same byte.
#[tokio::test]
async fn an_entry_is_walked_to_where_the_next_starts() {
    let plain = plaintext(300_000);
    let cancel = CancellationToken::new();
    for (chunk, blocks) in [(1, true), (90, false), (4096, true), (1 << 20, false)] {
        let rows = framed(&plain, chunk, 50, 77);
        let (_file, local) = source_of(&rows);
        let file = Watched::over(local, blocks);
        let end = entry_end(file.as_ref(), 50, &named(77), &cancel).await.unwrap().unwrap();
        // Ahead of the bytes behind it.
        assert_eq!(end, rows.len() as u64 - 64, "{chunk}");
        let read = file.read();
        if chunk == 1 << 20 {
            assert!(read <= 2 * FRAMED_READ, "{read}");
        }
        let entry = plain_entry(&file.owned(), 50, 77);
        entry.read_range(0, 299_999).await.unwrap();
        assert_eq!(entry.data_end(), None);
        entry.read_at_most(299_999, 10).await.unwrap();
        assert_eq!(entry.data_end(), Some(end), "{chunk}");

        let held: [(u32, &[u8]); 4] =
            [(16_400, &plain), (16_401, b""), (u32::MAX, &plain[..10]), (1 << 31, b"0")];
        let blobs = objects(&held, chunk, 78);
        let (_file, local) = source_of(&[&blobs[..], &[1; 64]].concat());
        let file = Watched::over(local, blocks);
        let of = EntryName { place: 4, dump_id: 78, kind: "BLOBS".into(), table: None };
        let of = Arc::new(of);
        let end = entry_end(file.as_ref(), 0, &of, &cancel).await.unwrap();
        assert_eq!(end, Some(blobs.len() as u64), "{chunk}");
        // A file ending with them says so, and one ending sooner does not.
        assert!(large_objects_end(file.as_ref(), blobs.len() as u64).await.unwrap());
        for short in [1, 5, 9] {
            let size = blobs.len() as u64 - short;
            assert!(!large_objects_end(file.as_ref(), size).await.unwrap());
        }
        assert!(!large_objects_end(file.as_ref(), 4).await.unwrap());
    }

    for blocks in [true, false] {
        let (_file, local) = source_of(&framed(&plain, 90, 0, 77));
        let file = Watched::over(local, blocks);
        let stopped = CancellationToken::new();
        stopped.cancel();
        assert_eq!(entry_end(file.as_ref(), 0, &named(77), &stopped).await.unwrap(), None);
        assert_eq!(file.read(), 0);
    }
}

/// **No method of the trait is left to its default here** — a forgotten one
/// compiles and answers for no source at all — and each the file answers for
/// reaches it: the methods are read off the trait's own text.
#[tokio::test]
async fn every_method_of_the_trait_is_answered() {
    /// The names of the functions declared at one indent in `text`, from
    /// `opening` to the brace closing it.
    fn declared<'t>(text: &'t str, opening: &str) -> Vec<&'t str> {
        let body = text.split_once(opening).unwrap().1.split_once("\n}\n").unwrap().0;
        let names = body.lines().filter_map(|line| line.strip_prefix("    fn "));
        let mut names: Vec<&str> =
            names.map(|rest| rest.split(['(', '<']).next().unwrap()).collect();
        names.sort_unstable();
        names
    }
    let methods = declared(include_str!("../../source.rs"), "pub trait ByteRangeSource");
    assert!(methods.len() > 15, "{methods:?}");
    let answered = declared(include_str!("../entry.rs"), "impl ByteRangeSource for EntrySource");
    assert_eq!(answered, methods);

    let (_file, local) = source_of(&framed(b"1\n", 2, 0, 1));
    let file = Watched::over(local, true);
    let entry = plain_entry(&file.owned(), 0, 1);
    entry.modified().await.unwrap();
    entry.stored_size().await.unwrap();
    entry.hint_floor(None);
    entry.hint_entry_decode(1);
    entry.hint_cancellation(CancellationToken::new());
    entry.remote_identity();
    entry.directory();
    entry.hint_in_flight_identity(true);
    entry.in_flight_unchecked();
    entry.complete_reads().await.unwrap();
    let asked = file.heard.lock().unwrap().asked.clone();
    let forwarded = [
        "modified",
        "stored_size",
        "hint_floor",
        "hint_entry_decode",
        "hint_cancellation",
        "remote_identity",
        "directory",
        "hint_in_flight_identity",
        "in_flight_unchecked",
        "complete_reads",
    ];
    assert_eq!(asked, forwarded);
    // The rest are the entry's own, the file hearing none of them.
    entry.hint_read_size(1 << 10);
    read_under(&entry, Parallelism::workers(3, 1 << 20));
    entry.hint_wait_policy(WaitPolicy::MayWait);
    entry.hint_parked(true);
    entry.hint_parked(false);
    let advice = entry.partitions(0..10, 1 << 10, crate::DEFAULT_MEMORY_BUDGET);
    assert_eq!(advice.max_partitions(), Some(1));
    assert_eq!(advice.partition_bytes(), 1 << 10);
    assert_eq!(entry.default_worker_memory(1 << 10).unwrap().bytes_per_worker(), 1 << 10);
    assert_eq!(entry.default_workers(), super::super::Recommendation::Workers(1));
    assert!(entry.compression_index().is_none() && entry.parcel_decode_bytes(1 << 10).is_none());
    assert_eq!(file.heard.lock().unwrap().asked, forwarded);
}
