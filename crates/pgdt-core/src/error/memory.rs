//! [`Error::LineOutgrowsMemory`](super::Error::LineOutgrowsMemory)'s
//! vocabulary and sentence: an insufficient-memory refusal, worded as one, in
//! binary units, ending in the least allowance that reads it.

use crate::Position;
use crate::amount::{at_least, nearest};

/// **What one reader could not be given room for**: a line, the rows an
/// `INSERT` run's statements write while their reader reads them — the term
/// every reader of a run draws, which a `COPY` dump's never does
/// (`docs/design/decisions.md`, "D190", "D191") — or the one decode a
/// compressed source's reader holds whatever its allowance, which no floor
/// shrinks (`docs/design/decisions.md`, "D288").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Holding {
    /// A line, or the field of a streamed row held whole.
    Line,
    /// The rows a run's statements write, `table` theirs where the reader
    /// knows it.
    Rows { table: Option<String> },
    /// One decode of the source, refused while its run is planned, before a
    /// byte is read, the error's `offset` then meaningless; or where a first
    /// pass reaches a frame whose decode is wider than the one it was charged,
    /// `offset` that frame's (`docs/design/decisions.md`, "D289"), in an entry
    /// of an archive where the pass is over one ("D306").
    Decoder,
}

/// **Where a refused allowance came from**, which decides what a refusal
/// tells its reader to raise: an allowance stated is stated again, larger; a
/// discovered one is the memory limit, or the memory the machine has
/// available (`pgdt_io::Allowance`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllowanceFrom {
    /// Stated by whoever resolved the run: `pgdt --memory`, or an
    /// embedder's.
    Stated,
    /// Stated by a session's setting, in place of the embedder's.
    Setting,
    /// The memory limit the process runs under.
    Limit,
    /// Half of what the machine reports available, no limit being found.
    HalfAvailable,
}

/// The fields [`Error::LineOutgrowsMemory`](super::Error::LineOutgrowsMemory)
/// says, by name.
pub(super) struct Outgrows<'a> {
    pub offset: &'a Position,
    pub needs: u64,
    pub holds: u64,
    pub beside: u64,
    pub allowance: u64,
    pub holding: &'a Holding,
    pub from: AllowanceFrom,
    pub least: Option<u64>,
}

impl Outgrows<'_> {
    /// The refusal's sentence: what could not be read and why, then what
    /// would read it.
    pub(super) fn sentence(&self) -> String {
        let Self { offset, needs, holds, beside, allowance, holding, from, least } = *self;
        let (needs, holds, allowance) = (nearest(needs), nearest(holds), nearest(allowance));
        let allowance = match from {
            AllowanceFrom::Stated => format!("the {allowance} allowance stated"),
            AllowanceFrom::Setting => format!("the {allowance} allowance its setting states"),
            AllowanceFrom::Limit => format!("the {allowance} memory limit found"),
            AllowanceFrom::HalfAvailable => {
                format!("the {allowance} allowance, half of what the machine has available,")
            }
        };
        let aside = match beside {
            0 => String::new(),
            beside => format!(
                " once the {} kept for statistics, other reads and the allocator is set aside",
                nearest(beside)
            ),
        };
        let what = match holding {
            Holding::Line => format!(
                "not enough memory to read the line at offset {offset}: it takes {needs}, and \
                 {allowance} leaves one reader {holds}{aside}"
            ),
            Holding::Rows { table } => {
                let statements = match table {
                    Some(table) => format!("`INSERT INTO {table}` statements"),
                    None => "`INSERT` statements".to_string(),
                };
                format!(
                    "not enough memory to read the {statements} from offset {offset}: the rows they \
                     write take {needs} of each reader reading them, and {allowance} leaves one \
                     reader {holds}{aside}; a dump written with `--inserts` needs more memory than \
                     its `COPY` form"
                )
            }
            Holding::Decoder => {
                let input = match offset.entry() {
                    Some(entry) => entry.to_string(),
                    None => "this compressed input".to_string(),
                };
                format!(
                    "not enough memory to decode {input}: one decode of it takes {needs}, \
                     whatever the allowance, and {allowance} leaves one reader {holds}{aside}"
                )
            }
        };
        let guidance = match (least, from) {
            (None, _) => "read it under a larger allowance".to_string(),
            (Some(least), AllowanceFrom::Stated | AllowanceFrom::Setting) => {
                format!(
                    "this workload needs at least {} available, stated as its allowance",
                    at_least(least)
                )
            }
            (Some(least), AllowanceFrom::Limit) => format!(
                "this workload needs at least {} available, as the memory limit it runs under",
                at_least(least)
            ),
            (Some(least), AllowanceFrom::HalfAvailable) => format!(
                "this workload needs at least {} available on the machine, half of it taken as \
                 its allowance",
                at_least(least.saturating_mul(2))
            ),
        };
        format!("{what} — {guidance}")
    }
}
