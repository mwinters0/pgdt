use std::sync::Mutex;

use bytes::Bytes;
use futures::future::BoxFuture;
use pgdt_io::{ByteRangeSource, Ownerless, Parallelism, RunFloor};

use super::*;

/// What a source was told before a read loop, in order.
#[derive(Debug, PartialEq)]
enum Told {
    Chunk(usize),
    Run(ReadingRun, bool),
    Floor(bool),
    Cancellation,
}

/// A source of `len` bytes nothing reads, recording what it is told.
struct Announced {
    len: u64,
    told: Mutex<Vec<Told>>,
}

impl Announced {
    fn new(len: u64) -> Arc<Self> {
        Arc::new(Self { len, told: Mutex::default() })
    }

    fn tell(&self, told: Told) {
        self.told.lock().unwrap().push(told);
    }
}

impl Ownerless for Announced {}

impl ByteRangeSource for Announced {
    fn read_range(&self, _offset: u64, _len: usize) -> BoxFuture<'_, Result<Bytes>> {
        panic!("nothing is read of it")
    }
    fn extent(&self) -> BoxFuture<'_, Result<Extent>> {
        Box::pin(async { Ok(Extent::Exact(self.len)) })
    }
    fn modified(&self) -> BoxFuture<'_, Result<Option<std::time::SystemTime>>> {
        Box::pin(async { Ok(None) })
    }
    fn hint_read_size(&self, len: usize) {
        self.tell(Told::Chunk(len));
    }
    fn hint_run(&self, run: ReadingRun, reading: bool) {
        self.tell(Told::Run(run, reading));
    }
    fn hint_floor(&self, floor: Option<RunFloor>) {
        self.tell(Told::Floor(floor.is_some()));
    }
    fn hint_cancellation(&self, _cancel: CancellationToken) {
        self.tell(Told::Cancellation);
    }
}

/// **A block's own source is read as the file's is** (`docs/design/decisions.md`,
/// "D299"): one that is another than the pass's is told what its reads will be
/// and read to its own end, the pass registered with it while it is read, and
/// the pass's own is the context as it stands, told nothing twice.
#[tokio::test]
async fn a_block_s_own_source_is_announced_to_and_read_to_its_own_end() {
    let (file, entry) = (Announced::new(1000), Announced::new(70));
    let (shared, own) =
        (OwnedSource::ownerless(file.clone()), OwnedSource::ownerless(entry.clone()));
    let run = ReadingRun::new(Parallelism::workers(3, 1 << 20));
    let (ledger, cancel) = (Ledger::unlimited(), CancellationToken::new());
    let width = crate::interior::width::Width::fixed();
    let ctx = ReadContext {
        source: &shared,
        archive: None,
        options: ReadOptions::default().with_chunk_size(16),
        run,
        ledger: &ledger,
        cancel: &cancel,
        extent: Extent::Exact(1000),
        width: &width,
    };

    let (same, registered) = ctx.over(&shared).await.unwrap();
    assert!(registered.is_none(), "registered by the pass");
    assert!(Arc::ptr_eq(same.source.source(), shared.source()));
    assert_eq!(same.extent, Extent::Exact(1000));
    assert_eq!(*file.told.lock().unwrap(), []);

    let (over, registered) = ctx.over(&own).await.unwrap();
    assert!(Arc::ptr_eq(over.source.source(), own.source()));
    assert_eq!(over.extent, Extent::Exact(70));
    let floor = Told::Floor(ledger.run_floor().is_some());
    assert_eq!(
        *entry.told.lock().unwrap(),
        [Told::Chunk(16), Told::Run(run, true), floor, Told::Cancellation]
    );
    drop(registered);
    assert_eq!(entry.told.lock().unwrap().last(), Some(&Told::Run(run, false)));
}
