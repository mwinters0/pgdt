use std::sync::Mutex;

use bytes::Bytes;
use futures::future::BoxFuture;
use pgdt_io::{ByteRangeSource, Ownerless, Parallelism, RunFloor, WaitPolicy, internal};

use super::*;

/// What a source and its owner were told before a read loop, in order.
#[derive(Debug, PartialEq)]
enum Told {
    Owner(internal::Told),
    Floor(bool),
    Cancellation,
}

/// A source of `len` bytes nothing reads, recording what it and its owner
/// are told.
struct Announced {
    len: u64,
    told: Mutex<Vec<Told>>,
}

impl Announced {
    /// It, and it paired with a fresh owner it hears.
    fn new(len: u64) -> (Arc<Self>, OwnedSource) {
        let announced = Arc::new(Self { len, told: Mutex::default() });
        let owned = OwnedSource::ownerless(Arc::clone(&announced));
        let ear = Arc::clone(&announced);
        owned.holdings().tap(move |told| ear.tell(Told::Owner(told)));
        (announced, owned)
    }

    fn tell(&self, told: Told) {
        self.told.lock().unwrap().push(told);
    }
}

impl Ownerless for Announced {}

impl pgdt_io::Identity for Announced {
    fn modified(&self) -> BoxFuture<'_, Result<Option<std::time::SystemTime>>> {
        Box::pin(async { Ok(None) })
    }
    fn stored_size(&self) -> BoxFuture<'_, Result<u64>> {
        Box::pin(async { Ok(self.len) })
    }
}

impl ByteRangeSource for Announced {
    fn read_range(&self, _offset: u64, _len: usize) -> BoxFuture<'_, Result<Bytes>> {
        panic!("nothing is read of it")
    }
    fn extent(&self) -> BoxFuture<'_, Result<Extent>> {
        Box::pin(async { Ok(Extent::Exact(self.len)) })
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
    let ((file, shared), (entry, own)) = (Announced::new(1000), Announced::new(70));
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
        carved: Default::default(),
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
    let owner = |told| Told::Owner(told);
    let told = [
        owner(internal::Told::ReadSize(16)),
        owner(internal::Told::Run(run, true)),
        owner(internal::Told::Policy(WaitPolicy::NeverWait)),
        floor,
        Told::Cancellation,
    ];
    assert_eq!(*entry.told.lock().unwrap(), told);
    drop(registered);
    let ended = Told::Owner(internal::Told::Run(run, false));
    assert_eq!(entry.told.lock().unwrap().last(), Some(&ended));
}

/// **The bytes named are the run's bill at a count typed**, over any table they pay for
/// and a budget short of them; those of the table alone where the budget was carved of
/// no request; and none with no count typed (`docs/design/decisions.md`, "D64").
#[test]
fn the_bytes_named_are_the_run_s_at_a_count_typed() {
    let (_, file) = Announced::new(1000);
    let run = |jobs| {
        let cost = Some(pgdt_io::WorkerMemory::per_worker(10));
        let request = pgdt_io::ArrangementRequest::recommended(4, cost);
        let request = pgdt_io::ArrangementRequest { jobs, ..request };
        let arrangement = Arrangement::resolve(&pgdt_io::Allowance::Stated(1 << 30), request);
        Carved::of(&arrangement.unwrap(), &file, Extent::Exact(1000), RowWork::Passed)
    };
    let typed = run(pgdt_io::Jobs::Stated(4));
    assert_eq!([30, 40, 41].map(|needs| typed.names(needs, 39)), [Some(40), Some(40), None]);
    assert_eq!(typed.names(30, 40), None, "the run holds them");
    for found in [pgdt_io::Jobs::Recommended(4), pgdt_io::Jobs::Ceiling(4)] {
        assert_eq!(run(found).names(30, 20), None, "{found:?}");
    }
    assert_eq!(Carved::default().names(30, 20), Some(30));
}
