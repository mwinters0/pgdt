//! How many cores a local compressed stream is recommended, by what it allows
//! (`docs/design/decisions.md`, "D2"): the CPUs this process was given, and
//! the physical cores among those it may run on, which a gzip first pass is
//! capped at.

use std::collections::BTreeSet;
use std::num::NonZeroUsize;
use std::path::Path;

/// **The CPUs this process was given**: the minimum of its affinity mask and
/// the CPU quota of every ancestor cgroup it can see, rounded down and floored
/// at one (`docs/design/runtime-invariants.md`, `RT7`), and one where the count
/// does not read.
pub(crate) fn given() -> usize {
    std::thread::available_parallelism().map_or(1, NonZeroUsize::get)
}

/// How many readers a stream indexed in `pallets` pallets is recommended: the
/// cores given, no more of them than there are pallets to begin a decode at,
/// and one at the fewest.
pub(crate) fn reading(pallets: usize) -> usize {
    given().min(pallets.max(1))
}

/// **How many bytes an archive's entry is stored in at the least for its first
/// read to be shared among readers**, a ceiling recommended for it
/// (`docs/design/decisions.md`, "D336"): a parcel's text packed twenty-four times
/// over, which is no bound on how far rows pack. The rows of a shorter one that
/// packs less are one parcel, and a parcel is one reader's; sharing it would cost a
/// hand across threads an entry, and the archive's statistics the memory of readers
/// nothing feeds.
pub(crate) const SHARED_ENTRY: u64 = 1 << 20;

/// How many workers a first pass cut into `reaches` reaches is recommended: the
/// cores given, no more of them than are physical, one a reach, and one at the
/// fewest.
pub(crate) fn passing(reaches: u64) -> usize {
    let cores = physical_cores().map_or_else(given, |physical| given().min(physical));
    cores.min(usize::try_from(reaches).unwrap_or(usize::MAX)).max(1)
}

/// How many physical cores hold the CPUs this process's affinity allows: each
/// allowed CPU's core read as the hardware threads sharing it, and the
/// distinct cores counted, so a core counts once whether one of its threads
/// is allowed or both (`docs/design/runtime-invariants.md`, `RT27`).
///
/// **`None` where nothing can be read** — no `/proc`, or no allowed CPU's
/// topology, as off Linux — and the caller keeps the count it had. A CPU
/// whose topology alone is missing, as an offline one's is, is skipped.
pub(crate) fn physical_cores() -> Option<usize> {
    physical_cores_in(Path::new("/"))
}

/// [`physical_cores`] against a root a test built.
pub(crate) fn physical_cores_in(root: &Path) -> Option<usize> {
    let status = std::fs::read_to_string(root.join("proc/self/status")).ok()?;
    let allowed = status.lines().find_map(|line| line.strip_prefix("Cpus_allowed_list:"))?;
    let cpus = root.join("sys/devices/system/cpu");
    let cores: BTreeSet<Vec<u32>> = cpu_list(allowed.trim())?
        .into_iter()
        .filter_map(|cpu| {
            let topology = cpus.join(format!("cpu{cpu}/topology"));
            // `thread_siblings_list` is the older name for the same list.
            ["core_cpus_list", "thread_siblings_list"]
                .iter()
                .find_map(|name| std::fs::read_to_string(topology.join(name)).ok())
                .and_then(|list| cpu_list(list.trim()))
        })
        .collect();
    (!cores.is_empty()).then_some(cores.len())
}

/// A kernel CPU list, `0-3,8,10-11`, as its CPUs in order; `None` where any
/// part of it is not a CPU or a range of them.
fn cpu_list(list: &str) -> Option<Vec<u32>> {
    let mut cpus = Vec::new();
    for part in list.split(',') {
        let (first, last): (u32, u32) = match part.split_once('-') {
            Some((first, last)) => (first.parse().ok()?, last.parse().ok()?),
            None => {
                let cpu = part.parse().ok()?;
                (cpu, cpu)
            }
        };
        if first > last {
            return None;
        }
        cpus.extend(first..=last);
    }
    Some(cpus)
}

#[cfg(test)]
mod tests;
