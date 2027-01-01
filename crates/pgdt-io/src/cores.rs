//! How many cores a local compressed stream is recommended, by what it allows
//! (`docs/design/decisions.md`, "D2"): the CPUs this process was given, and
//! the physical cores among those it may run on, which a gzip first pass whose
//! rows are passed by is capped at.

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

/// **How many stored bytes of a stream no read has indexed are taken for a parcel
/// of its text**: one packed twenty-four times over, a line no table's rows but
/// very repetitive ones pass (`docs/design/decisions.md`, "D2"). Those of a stream
/// packed further are more parcels than it counts, so fewer readers than could
/// share them.
pub(crate) const PARCEL_STORED: u64 = 1 << 20;

/// **The most workers that find work in the first read of a stream `stored` bytes
/// long**, its rows gathered or checked: one for the pass and a reader for each
/// parcel its text is taken to fill ([`PARCEL_STORED`]), no more than the cores
/// given. `None` where that is one parcel, which is one reader's: a second worker
/// would be handed the text and shorten nothing.
pub(crate) fn sharing(stored: u64) -> Option<usize> {
    let parcels = usize::try_from(stored.div_ceil(PARCEL_STORED)).unwrap_or(usize::MAX);
    (parcels > 1).then(|| given().min(parcels.saturating_add(1)))
}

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
