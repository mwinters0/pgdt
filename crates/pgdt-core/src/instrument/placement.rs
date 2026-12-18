//! Where each chunk a reader scans was written and where it was scanned: one
//! `debug` event a chunk under [`PLACEMENT_TARGET`], the cache domains the
//! CPUs share said once beside them — the reading thread made observable
//! where a profile could only infer it (`docs/design/threading.md`, "What
//! the placement profile read").
//!
//! **Three hooks, each called where the thing it names happens, on the
//! thread it happens on**: a pooled buffer filled by a positioned read, a
//! decode or a copy, or a fetched body landing ([`writing`], then
//! [`Writing::wrote`]); a pooled buffer coming back to its pool
//! ([`released`]); and a reader scanning a chunk ([`scanning`], its event
//! emitted as the guard drops). A scan finds what wrote its bytes by
//! address, the latest write whose region holds its first byte, so a chunk
//! sliced out of a decoded block names the block's decode, and one a reader
//! re-feeds from a read's rest names that read.
//!
//! **Only with the instrument, and only while the target is raised**: a
//! shipped build compiles none of it, and an `introspect` build whose
//! subscriber leaves the target below `debug` records nothing, so it takes
//! no lock. An event's CPUs are `sched_getcpu`'s at the moment named, `-1`
//! where it cannot say, and a thread is its kernel id: a thread may move
//! between the two readings of one span, which is why both are kept.

#[cfg(feature = "introspect")]
pub use enabled::{
    PLACEMENT_TARGET, Reader, Scanning, Writing, Wrote, released, scanning, writing,
};

#[cfg(feature = "introspect")]
mod enabled {
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::sync::{Mutex, Once, PoisonError};
    use std::time::Instant;

    /// The target every event is emitted under, so a subscriber raises it
    /// alone: what `PGDT_LOG` names to read the placement.
    pub const PLACEMENT_TARGET: &str = "pgdt::placement";

    /// Which reader scanned a chunk.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Reader {
        /// The serial loop: a mapping pass's, or a test's.
        Serial,
        /// A back-fill's re-read of one block or run.
        Backfill,
        /// A piece of a `COPY` block's rows, in a mapping pass's split.
        Rows,
        /// A piece of an `INSERT` run, in a mapping pass's split or read
        /// alone on its leader's loop.
        Run,
        /// A query's replay of a sub-stream.
        Replay,
        /// The preamble scan, up to the first block or run.
        Preamble,
    }

    impl Reader {
        /// Its name in an event.
        pub fn name(self) -> &'static str {
            match self {
                Self::Serial => "serial",
                Self::Backfill => "backfill",
                Self::Rows => "rows",
                Self::Run => "run",
                Self::Replay => "replay",
                Self::Preamble => "preamble",
            }
        }
    }

    /// How a chunk's bytes came to be where its reader scans them.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Wrote {
        /// A positioned read of a plain file, the kernel copying from the page
        /// cache on the reading thread's CPU.
        Read,
        /// A decode of a compressed pallet, or of a part of one.
        Decode,
        /// A copy into a chunk: out of decoded pallets, where a read straddles
        /// them, or out of an archive entry's framed bytes.
        Copy,
        /// A fetched body, as the transport handed it over.
        Fetch,
    }

    impl Wrote {
        /// Its name in an event.
        pub fn name(self) -> &'static str {
            match self {
                Self::Read => "read",
                Self::Decode => "decode",
                Self::Copy => "copy",
                Self::Fetch => "fetch",
            }
        }
    }

    /// Where the calling thread stands: its CPU and its kernel thread id,
    /// each `-1` where the platform cannot say.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct On {
        pub(super) cpu: i64,
        pub(super) tid: i64,
    }

    /// The calling thread's [`On`].
    #[allow(unused_unsafe, unsafe_code)]
    fn here() -> On {
        #[cfg(target_os = "linux")]
        // SAFETY: neither call takes an argument or reads memory of ours.
        let (cpu, tid) = unsafe { (i64::from(libc::sched_getcpu()), i64::from(libc::gettid())) };
        #[cfg(not(target_os = "linux"))]
        let (cpu, tid) = (-1, -1);
        On { cpu, tid }
    }

    /// Whether a subscriber hears the target: every hook does nothing where
    /// none does.
    fn heard() -> bool {
        tracing::enabled!(target: PLACEMENT_TARGET, tracing::Level::DEBUG)
    }

    /// One write of a region: how, by which thread, the CPUs it began and
    /// ended on, the CPU that last released the region's pooled buffer before
    /// it (`-1` for none heard), and when it ended.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct Written {
        pub(super) end: usize,
        pub(super) how: Wrote,
        pub(super) tid: i64,
        pub(super) began: i64,
        pub(super) ended: i64,
        pub(super) released: i64,
        pub(super) at: Instant,
    }

    /// Every region written and not yet released, by its first byte's
    /// address, disjoint; and the CPU each buffer was last released on, by
    /// the same address, until it is written again.
    #[derive(Debug, Default)]
    pub(super) struct Regions {
        written: BTreeMap<usize, Written>,
        released: BTreeMap<usize, i64>,
    }

    impl Regions {
        const fn new() -> Self {
            Self { written: BTreeMap::new(), released: BTreeMap::new() }
        }

        /// `[start, end)` written as `written` says, but for the released CPU,
        /// which the region's own release supplies: every earlier region it
        /// overlaps forgotten, so a lookup never finds a write the region's
        /// memory has since outlived.
        pub(super) fn wrote(&mut self, start: usize, mut written: Written) {
            written.released = self.released.remove(&start).unwrap_or(-1);
            self.forget(start, written.end);
            self.written.insert(start, written);
        }

        /// `[start, end)`, a pooled buffer, released on `cpu`: no scan can see
        /// it now, so what wrote it is forgotten, and the CPU kept for its
        /// next write.
        pub(super) fn released(&mut self, (start, end): (usize, usize), cpu: i64) {
            self.forget(start, end);
            self.released.insert(start, cpu);
        }

        /// Forget every region `[start, end)` overlaps. They are disjoint, so
        /// walking down from `end` stops at the first that ends by `start`.
        fn forget(&mut self, start: usize, end: usize) {
            let overlapped: Vec<usize> = self
                .written
                .range(..end)
                .rev()
                .take_while(|(_, w)| w.end > start)
                .map(|(&at, _)| at)
                .collect();
            for at in overlapped {
                self.written.remove(&at);
            }
        }

        /// The write whose region holds `at`, where one is recorded.
        pub(super) fn find(&self, at: usize) -> Option<Written> {
            let (_, written) = self.written.range(..=at).next_back()?;
            (written.end > at).then_some(*written)
        }
    }

    static REGIONS: Mutex<Regions> = Mutex::new(Regions::new());

    fn regions() -> std::sync::MutexGuard<'static, Regions> {
        REGIONS.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A write begun on the calling thread; [`Writing::wrote`] where it ends,
    /// on that thread.
    #[must_use = "a write is recorded when it is said to have ended"]
    #[derive(Debug)]
    pub struct Writing(Option<On>);

    /// A write begins here: a pooled buffer was taken to be filled, or a
    /// fetch is about to land.
    #[inline]
    pub fn writing() -> Writing {
        Writing(heard().then(here))
    }

    impl Writing {
        /// The write ended, having filled `bytes` as `how` says.
        pub fn wrote(self, bytes: &[u8], how: Wrote) {
            let Some(began) = self.0 else { return };
            if bytes.is_empty() {
                return;
            }
            let ended = here();
            let start = bytes.as_ptr() as usize;
            let written = Written {
                end: start + bytes.len(),
                how,
                tid: began.tid,
                began: began.cpu,
                ended: ended.cpu,
                released: -1,
                at: Instant::now(),
            };
            regions().wrote(start, written);
        }
    }

    /// `buffer`, a pooled buffer whole, came back to its pool on the calling
    /// thread.
    #[inline]
    pub fn released(buffer: &[u8]) {
        if buffer.is_empty() || !heard() {
            return;
        }
        let start = buffer.as_ptr() as usize;
        regions().released((start, start + buffer.len()), here().cpu);
    }

    /// One chunk's scan, begun on the calling thread: its event is emitted as
    /// it drops, which a reader lets happen where the chunk's events run out.
    #[must_use = "a scan is its guard's life"]
    #[derive(Debug)]
    pub struct Scanning(Option<Scan>);

    #[derive(Debug)]
    struct Scan {
        reader: Reader,
        offset: u64,
        len: usize,
        at: usize,
        began: On,
        started: Instant,
    }

    /// `chunk`, `offset`'s bytes in the file, is about to be scanned by
    /// `reader` on the calling thread.
    #[inline]
    pub fn scanning(chunk: &[u8], reader: Reader, offset: u64) -> Scanning {
        if chunk.is_empty() || !heard() {
            return Scanning(None);
        }
        DOMAINS.call_once(|| {
            let l3 = cache_domains(Path::new(CPU_SYSFS)).join(" ");
            tracing::debug!(target: PLACEMENT_TARGET, l3 = l3.as_str(), "cache domains");
        });
        Scanning(Some(Scan {
            reader,
            offset,
            len: chunk.len(),
            at: chunk.as_ptr() as usize,
            began: here(),
            started: Instant::now(),
        }))
    }

    impl Drop for Scanning {
        fn drop(&mut self) {
            let Some(scan) = self.0.take() else { return };
            let ended = here();
            let written = regions().find(scan.at);
            let nanos = |d: std::time::Duration| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX);
            let w = written.as_ref();
            tracing::debug!(
                target: PLACEMENT_TARGET,
                reader = scan.reader.name(),
                offset = scan.offset,
                len = scan.len,
                scan_tid = scan.began.tid,
                scan_began = scan.began.cpu,
                scan_ended = ended.cpu,
                scan_nanos = nanos(scan.started.elapsed()),
                wrote = w.map_or("unknown", |w| w.how.name()),
                write_tid = w.map_or(-1, |w| w.tid),
                write_began = w.map_or(-1, |w| w.began),
                write_ended = w.map_or(-1, |w| w.ended),
                released = w.map_or(-1, |w| w.released),
                waited_nanos = w.map_or(0, |w| nanos(scan.started.saturating_duration_since(w.at))),
                "chunk",
            );
        }
    }

    /// Where the CPUs' caches are described.
    const CPU_SYSFS: &str = "/sys/devices/system/cpu";

    /// The cache domains are said once a process, at its first scan heard.
    static DOMAINS: Once = Once::new();

    /// Each distinct set of CPUs sharing a level-3 cache, as sysfs lists it
    /// (`0-2,12-14`), by its lowest CPU: empty where `root` describes none.
    pub(super) fn cache_domains(root: &Path) -> Vec<String> {
        let mut domains = std::collections::BTreeSet::new();
        let Ok(cpus) = std::fs::read_dir(root) else { return Vec::new() };
        for cpu in cpus.flatten() {
            let name = cpu.file_name();
            let Some(n) = name.to_str().and_then(|n| n.strip_prefix("cpu")) else { continue };
            if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let Ok(indices) = std::fs::read_dir(cpu.path().join("cache")) else { continue };
            for index in indices.flatten() {
                let read = |file: &str| std::fs::read_to_string(index.path().join(file));
                if read("level").is_ok_and(|level| level.trim() == "3")
                    && let Ok(list) = read("shared_cpu_list")
                {
                    let list = list.trim().to_string();
                    let lowest = list
                        .split([',', '-'])
                        .next()
                        .and_then(|first| first.parse::<u64>().ok())
                        .unwrap_or(u64::MAX);
                    domains.insert((lowest, list));
                }
            }
        }
        domains.into_iter().map(|(_, list)| list).collect()
    }
}

#[cfg(all(test, feature = "introspect"))]
mod tests {
    use super::enabled::{Regions, Written, cache_domains};
    use super::*;
    use std::time::Instant;

    fn written(end: usize, how: Wrote, ended: i64) -> Written {
        Written { end, how, tid: 7, began: ended, ended, released: -1, at: Instant::now() }
    }

    #[test]
    fn a_scan_finds_the_write_holding_its_first_byte_and_none_once_released() {
        let mut regions = Regions::default();
        // A decoded block, sliced by two chunks, and a read chunk beside it.
        regions.wrote(1000, written(2000, Wrote::Decode, 3));
        regions.wrote(4000, written(4100, Wrote::Read, 5));
        assert_eq!(regions.find(1000).map(|w| w.how), Some(Wrote::Decode));
        assert_eq!(regions.find(1999).map(|w| w.ended), Some(3));
        assert_eq!(regions.find(2000), None);
        assert_eq!(regions.find(999), None);
        assert_eq!(regions.find(4050).map(|w| w.how), Some(Wrote::Read));
        // The block's buffer comes back to its pool on CPU 9: nothing a scan
        // could see is left of it, and its next write names that release.
        regions.released((1000, 2000), 9);
        assert_eq!(regions.find(1500), None);
        regions.wrote(1000, written(1600, Wrote::Copy, 4));
        assert_eq!(regions.find(1500).map(|w| (w.how, w.released)), Some((Wrote::Copy, 9)));
        // A second write of the same buffer heard no release since.
        regions.wrote(1000, written(1600, Wrote::Copy, 4));
        assert_eq!(regions.find(1500).map(|w| w.released), Some(-1));
    }

    #[test]
    fn a_write_forgets_every_region_it_overlaps() {
        let mut regions = Regions::default();
        regions.wrote(100, written(200, Wrote::Read, 1));
        regions.wrote(300, written(400, Wrote::Read, 2));
        regions.wrote(500, written(600, Wrote::Read, 3));
        // Freed and reused by one larger allocation spanning the first two.
        regions.wrote(150, written(350, Wrote::Fetch, 4));
        assert_eq!(regions.find(120), None);
        assert_eq!(regions.find(390), None);
        assert_eq!(regions.find(160).map(|w| w.how), Some(Wrote::Fetch));
        assert_eq!(regions.find(550).map(|w| w.ended), Some(3));
    }

    #[test]
    fn the_cache_domains_are_each_level_3_list_once_by_its_lowest_cpu() {
        let root = std::env::temp_dir().join(format!("pgdt-placement-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cache = |cpu: u32, index: u32, level: &str, list: &str| {
            let dir = root.join(format!("cpu{cpu}/cache/index{index}"));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("level"), format!("{level}\n")).unwrap();
            std::fs::write(dir.join("shared_cpu_list"), format!("{list}\n")).unwrap();
        };
        for cpu in [0, 1, 4, 5] {
            cache(cpu, 2, "2", &cpu.to_string());
        }
        for cpu in [10, 11] {
            cache(cpu, 3, "3", "3-5,10-11");
        }
        cache(0, 3, "3", "0-2,6-8");
        cache(1, 3, "3", "0-2,6-8");
        std::fs::create_dir_all(root.join("cpufreq")).unwrap();
        assert_eq!(cache_domains(&root), ["0-2,6-8", "3-5,10-11"]);
        assert!(cache_domains(&root.join("absent")).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn no_subscriber_hears_the_target_so_nothing_is_recorded() {
        // A test process installs none: each hook answers before its lock.
        let bytes = [1u8; 8];
        writing().wrote(&bytes, Wrote::Read);
        released(&bytes);
        let scan = scanning(&bytes, Reader::Serial, 0);
        assert!(format!("{scan:?}").contains("None"));
    }
}
