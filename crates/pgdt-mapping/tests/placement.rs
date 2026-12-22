//! **The placement instrument** (`pgdt_core::instrument`'s placement), over a
//! mapping pass: every chunk a reader scans is one `debug` event under
//! `pgdt::placement`, naming its reader and the write that filled it — the
//! serial loop's, a `COPY` block's pieces' and an `INSERT` run's pieces' alike
//! — and the cache domains are said once beside them.
//!
//! Only an `introspect` build has the instrument, so only it has this test.
//! **Its subscriber is the process's**, a chunk's events being emitted on the
//! blocking pool's threads, which a thread's default never reaches: one test
//! in its own target, so nothing else in the process hears it. `mise run
//! check` lints the `introspect` build and does not test it, so this runs by
//! hand: `cargo nextest run -p pgdt-mapping --features introspect --test
//! placement`, beside `-p pgdt-core --features introspect placement`.

#![cfg(feature = "introspect")]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use pgdt_dump::ReadOptions;
use pgdt_dump::cache::CacheMode;
use pgdt_io::{ByteRangeSource, LocalFileSource};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::PostgresInvalidValues;
use tokio_util::sync::CancellationToken;
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt};

/// One event under the target: its message and its fields, each as text.
#[derive(Debug, Default, Clone)]
struct Heard(BTreeMap<String, String>);

impl Visit for Heard {
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}

#[derive(Clone, Default)]
struct Events(Arc<Mutex<Vec<Heard>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Events {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        let meta = event.metadata();
        if meta.target() == "pgdt::placement" && *meta.level() == tracing::Level::DEBUG {
            let mut heard = Heard::default();
            event.record(&mut heard);
            self.0.lock().unwrap().push(heard);
        }
    }
}

/// A dump holding a `COPY` block and an `INSERT` run, each long enough at
/// 8 bytes a read to be cut into several pieces.
fn dump() -> String {
    let mut file = String::from(
        "SET standard_conforming_strings = on;\n\n\
         CREATE TABLE public.c (\n    a integer\n);\n\n\
         CREATE TABLE public.u (\n    a integer,\n    b text\n);\n\n\
         COPY public.c (a) FROM stdin;\n",
    );
    for i in 0..400 {
        file.push_str(&format!("{i}\n"));
    }
    file.push_str("\\.\n\n\n");
    for i in 0..120 {
        file.push_str(&format!("INSERT INTO public.u VALUES ({i}, 'q{i}');\n"));
    }
    file.push_str("\n\n--\n-- end\n--\n\n");
    file
}

#[tokio::test]
async fn every_chunk_scanned_names_its_reader_and_the_read_that_filled_it() {
    let events = Events::default();
    tracing::subscriber::set_global_default(tracing_subscriber::registry().with(events.clone()))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dump.sql");
    std::fs::write(&path, dump()).unwrap();
    let local_file = LocalFileSource::open(&path).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
    let opened = CacheMode::DISABLED.open_source(source, &holdings).await.unwrap();
    let read = ReadOptions::default().with_chunk_size(8);
    let request = pgdt_io::ArrangementRequest {
        jobs: pgdt_io::Jobs::Stated(2),
        ..pgdt_io::ArrangementRequest::recommended(2, None)
    };
    let arranged = pgdt_io::Arrangement::resolve(&pgdt_io::Allowance::NoneFound, request).unwrap();
    let (statistics, invalid) = (StatisticsRequest::METADATA, PostgresInvalidValues::Default);
    let cancel = CancellationToken::new();
    map_file(opened, read, &arranged, invalid, &statistics, &cancel).await.unwrap();

    let heard = events.0.lock().unwrap().clone();
    let domains: Vec<_> = heard.iter().filter(|h| h.0.contains_key("l3")).collect();
    assert_eq!(domains.len(), 1, "the cache domains are said once: {domains:?}");
    let chunks: Vec<_> = heard.iter().filter(|h| h.0.contains_key("reader")).collect();
    let mut readers = BTreeMap::<&str, usize>::new();
    for chunk in &chunks {
        let field = |name: &str| chunk.0.get(name).map(String::as_str).unwrap_or("");
        *readers.entry(field("reader")).or_default() += 1;
        // A plain file's chunk, re-fed from a read's rest or not, names the
        // positioned read that filled its buffer, on a thread the event says.
        assert_eq!(field("wrote"), "read", "{chunk:?}");
        for name in ["write_tid", "scan_tid", "len", "offset"] {
            assert!(field(name).parse::<u64>().is_ok(), "{name} in {chunk:?}");
        }
        assert!(field("len").parse::<u64>().unwrap() <= 8, "{chunk:?}");
        #[cfg(target_os = "linux")]
        for name in ["write_began", "write_ended", "scan_began", "scan_ended"] {
            assert!(field(name).parse::<u64>().is_ok(), "{name} on a CPU in {chunk:?}");
        }
    }
    for reader in ["serial", "rows", "run"] {
        assert!(readers.get(reader).is_some_and(|&n| n > 1), "{reader} in {readers:?}");
    }
}
