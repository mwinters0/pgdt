//! The argument grammar: the positional arity, each argument's reading of
//! `size.rs`'s suffix grammar, every flag, `--verify`/`--ignore-check`, `-o`/`--output`, the sidecar path
//! (`Cli::sidecar_path`, resolved here so `Cli::validate` can refuse
//! `--index --seektable none`), and the plan surface — `--budget`
//! (`Cli::resolved_budget`) and `--dry-run`, with `--index --dry-run` refused
//! for the same reason as `--index START`: there is no range to plan. The
//! sidecar's own I/O and the plan's rendering are `src/sidecar.rs`'s and
//! `src/plan.rs`'s. `docs/design/decisions.md`, "D259".

use std::path::PathBuf;

use clap::{Parser, ValueEnum};

use crate::size::{Magnitude, parse_magnitude};

/// `--verify`'s three states, spelled the way a user types them.
///
/// `pgdt_xz_seek::Verify` is what the library takes; this is the CLI-facing copy
/// `clap`'s `ValueEnum` derive needs. [`Cli::verify`] holds it, and
/// `Cli::resolved_verify` folds `--ignore-check` and this value back into one
/// `pgdt_xz_seek::Verify` for the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum VerifyArg {
    /// Every block the read touches is fully verified before the reader
    /// leaves it.
    Full,
    /// A block is verified as its decode reaches its end, which a range read
    /// reaches before handing over any of its bytes; a block declaring a
    /// check this build does not implement decodes unverified.
    Streaming,
    /// No checks are computed.
    Off,
}

impl From<VerifyArg> for pgdt_xz_seek::Verify {
    fn from(value: VerifyArg) -> pgdt_xz_seek::Verify {
        match value {
            VerifyArg::Full => pgdt_xz_seek::Verify::Full,
            VerifyArg::Streaming => pgdt_xz_seek::Verify::Streaming,
            VerifyArg::Off => pgdt_xz_seek::Verify::Off,
        }
    }
}

/// `START`'s parser: the shared grammar with `max` refused.
///
/// `max` is kept, meaning the same as `0` for `stop`, and an error for
/// `start`.
fn parse_start(s: &str) -> Result<u64, String> {
    match parse_magnitude(s)? {
        Magnitude::Value(n) => Ok(n),
        Magnitude::Max => {
            Err("'max' is not a valid START; only STOP means end of file".to_string())
        }
    }
}

/// `STOP`'s parser: the shared grammar, with `max` meaning the same as `0` —
/// end of file.
fn parse_stop(s: &str) -> Result<u64, String> {
    match parse_magnitude(s)? {
        Magnitude::Value(n) => Ok(n),
        Magnitude::Max => Ok(0),
    }
}

/// `-T`/`--threads` and `--budget`: the shared grammar with `max` refused.
/// Nothing gives `max` a meaning here — a caller who wants no budget writes
/// `--budget 0`, which is unbounded ([`Cli::resolved_budget`]), not `max`.
fn parse_plain_size(s: &str) -> Result<u64, String> {
    match parse_magnitude(s)? {
        Magnitude::Value(n) => Ok(n),
        Magnitude::Max => Err(format!("{s}: 'max' is not accepted here")),
    }
}

/// `-M`'s default. `Cli`'s `default_value` and `parse_memlimit`'s `0` both
/// parse this one string, so the two cannot drift apart.
pub(crate) const DEFAULT_MEMLIMIT: &str = "64MiB";

/// `-M`/`--memlimit`'s parser: the shared grammar, `0` resetting the limit to
/// its default and `max` lifting it (`docs/design/decisions.md`, "D259").
// xz: XZ27 — `xz`'s `--memlimit` reads `0` as its default and `max` as no limit
fn parse_memlimit(s: &str) -> Result<u64, String> {
    match parse_magnitude(s)? {
        Magnitude::Value(0) => parse_plain_size(DEFAULT_MEMLIMIT),
        Magnitude::Value(n) => Ok(n),
        Magnitude::Max => Ok(u64::MAX),
    }
}

/// The default budget. The number is `xz`'s `mem_ceiling` on a 32-bit build
/// (`src/xz/hardware.c`) — **not** its `-T0` default on a 64-bit one, which
/// is `total_ram / 4`, lowered to a data or address-space rlimit where one
/// is set; see `docs/design/xz-invariants.md`,
/// XZ22, and `docs/design/decisions.md`, "D263".
///
/// `Cli`'s `--budget` default and `crate::plan`'s own test pinning the clamp
/// it produces both parse this one string, so the two cannot drift apart.
pub(crate) const DEFAULT_BUDGET: &str = "1400MiB";

/// A positioned range read over an `.xz` file, on the command line.
///
/// The arity: exactly one `FILE`, and `START`/`STOP` are positional and
/// not options, so an option's value never competes with them.
#[derive(Debug, Parser)]
#[command(
    name = "xz-seek",
    about = "A positioned range read over an .xz file: an uncompressed byte offset in, the bytes there out."
)]
pub struct Cli {
    /// The `.xz` file to read from.
    ///
    /// Never `-`: the walk starts at the end of the file and needs its size,
    /// so the input must be a real file.
    pub file: PathBuf,

    /// First uncompressed byte of the range (inclusive). Required unless
    /// `--index`.
    #[arg(value_parser = parse_start)]
    pub start: Option<u64>,

    /// One past the last uncompressed byte of the range (exclusive). Omitted,
    /// `0`, or `max` means end of file.
    #[arg(value_parser = parse_stop)]
    pub stop: Option<u64>,

    /// Decoder worker count. `0` (the default) is every core; `1` is serial.
    #[arg(
        short = 'T',
        long = "threads",
        value_name = "NUM",
        value_parser = parse_plain_size,
        default_value = "0"
    )]
    pub threads: u64,

    /// The largest LZMA2 dictionary a block may declare, in bytes. `0` is the
    /// default, 64 MiB; `max` is no limit.
    #[arg(
        short = 'M',
        long = "memlimit",
        value_name = "LIMIT",
        value_parser = parse_memlimit,
        default_value = DEFAULT_MEMLIMIT
    )]
    pub memlimit: u64,

    /// Write to this file instead of stdout.
    ///
    /// `xz` has no equivalent — its alternative is a filename derived
    /// from the input, and a byte range has nothing to derive one from.
    #[arg(short = 'o', long = "output", value_name = "PATH")]
    pub output: Option<PathBuf>,

    /// Write to a terminal anyway.
    #[arg(short = 'f', long = "force")]
    pub force: bool,

    /// Suppress warnings. Given twice, suppress the error report too.
    #[arg(short = 'q', long = "quiet", action = clap::ArgAction::Count)]
    pub quiet: u8,

    /// Print more detail on stderr.
    #[arg(short = 'v', long = "verbose", action = clap::ArgAction::Count)]
    pub verbose: u8,

    /// A warning does not affect the exit status.
    #[arg(short = 'Q', long = "no-warn")]
    pub no_warn: bool,

    /// How much verification the read does.
    #[arg(long = "verify", value_enum, default_value = "streaming")]
    pub verify: VerifyArg,

    /// Alias for `--verify off`.
    #[arg(long = "ignore-check", conflicts_with = "verify")]
    pub ignore_check: bool,

    /// Machine-parsable messages. Has no effect without `--dry-run`.
    #[arg(long = "robot")]
    pub robot: bool,

    /// Print the plan for this range and read nothing.
    #[arg(long = "dry-run")]
    pub dry_run: bool,

    /// The memory a bulk read may hold at once, across every worker. `0`
    /// means unbounded; the default is a fixed 1400 MiB, so it behaves the
    /// same on every machine.
    #[arg(
        long = "budget",
        value_name = "BYTES",
        value_parser = parse_plain_size,
        default_value = DEFAULT_BUDGET
    )]
    pub budget: u64,

    /// Build the seek table and stop. Refuses `START`/`STOP` rather than
    /// ignoring them.
    #[arg(long = "index")]
    pub index: bool,

    /// The sidecar seek table's path. Defaults to `<FILE>.seektable`; the
    /// literal `none` means neither read nor write one.
    #[arg(long = "seektable", value_name = "PATH")]
    pub seektable: Option<String>,
}

impl Cli {
    /// Parse from the process's own arguments, exiting the process on
    /// `--help`, `--version`, or a malformed command line — `clap`'s own
    /// behaviour, with the version string overridden to carry the build's own
    /// backends and check implementation.
    ///
    /// Deficiency register: `deficiency: KD217` — a command line `clap`
    /// refuses — an unknown flag, no `FILE`, a bad size — exits through
    /// `clap::Error::exit` with status 2, the code `docs/design/decisions.md`,
    /// "D260" reserves for the unsupported-check warning, while `validate`'s
    /// refusals exit 1; a caller following `xz`, as `pgdt_xz_seek_harness::oracle`
    /// does, reads 2 as bytes delivered with a warning. **(c) unowned** — the
    /// fix is `try_get_matches` and status 1 for every error printed to
    /// stderr, 0 for help and version, `xz`'s own `E_ERROR` on bad usage
    /// (`docs/design/xz-invariants.md`, XZ21). Promoted by a script branching
    /// on the status.
    pub fn parse_or_exit() -> Cli {
        use clap::{CommandFactory, FromArgMatches};

        // `Command::version` wants a `'static str`. This process runs once
        // and exits, so leaking the small, one-time version string costs
        // nothing real and avoids threading a lifetime through `Cli` for a
        // value computed once at startup.
        let version: &'static str = Box::leak(version_string().into_boxed_str());
        let command = Cli::command().version(version);
        let matches = command.get_matches();
        Cli::from_arg_matches(&matches).unwrap_or_else(|e| e.exit())
    }

    /// The arity check: `START` is required unless `--index`,
    /// `--index` refuses a range rather than silently ignoring it, and
    /// `--index` requires a sidecar path to write: "it requires a
    /// sidecar path, which `--seektable`'s default supplies" — so pairing it
    /// with `--seektable none` leaves it nothing to write and is refused here
    /// rather than silently doing nothing.
    ///
    /// `--index --dry-run` is refused the same way: `--index` has no range,
    /// so there is nothing for `--dry-run` to plan, and a flag that would
    /// otherwise silently do nothing is refused rather than accepted.
    ///
    /// Deficiency register: `deficiency: KD216` — beyond `--index`'s own
    /// refusals, a combination that does nothing is accepted: `--robot`
    /// without `--dry-run`, `-f` beside `-o`; `-o`, `-f`, `-Q`, `--verify` or
    /// `--ignore-check` under `--dry-run`; and those, `-M`, `-T` or `--budget`
    /// under `--index` are read by no branch of `run`, so a misremembered
    /// grammar is a silent no-op where `--index START` is refused
    /// (`docs/design/decisions.md`, "D259"). **(c) unowned** — the fix is an
    /// arm a pairing here, telling a typed flag from a defaulted one, since
    /// `-M`, `-T`, `--budget` and `--verify` carry a `default_value`. Promoted
    /// by a caller who relied on one taking effect.
    pub fn validate(&self) -> Result<(), String> {
        if self.index {
            if self.start.is_some() || self.stop.is_some() {
                return Err("--index takes no range".to_string());
            }
            if self.sidecar_path().is_none() {
                return Err(
                    "--index requires a sidecar path; --seektable none leaves it nothing to \
                     write"
                        .to_string(),
                );
            }
            if self.dry_run {
                return Err("--index has no range for --dry-run to plan".to_string());
            }
        } else if self.start.is_none() {
            return Err(
                "the following required arguments were not provided:\n  <START>".to_string()
            );
        }
        Ok(())
    }

    /// The sidecar path: `--seektable`'s value, `<FILE>.seektable` by
    /// default, or `None` for the literal `none` — "neither read nor write
    /// one".
    pub fn sidecar_path(&self) -> Option<PathBuf> {
        match self.seektable.as_deref() {
            Some("none") => None,
            Some(path) => Some(PathBuf::from(path)),
            None => {
                let mut name = self.file.clone().into_os_string();
                name.push(".seektable");
                Some(PathBuf::from(name))
            }
        }
    }

    /// The fold: `--ignore-check` is an alias for `--verify off`.
    /// `conflicts_with` on `--ignore-check` already keeps a caller from
    /// setting both, so this is a fold rather than a precedence rule.
    pub fn resolved_verify(&self) -> pgdt_xz_seek::Verify {
        if self.ignore_check { pgdt_xz_seek::Verify::Off } else { self.verify.into() }
    }

    /// The fold: `--budget 0` means unbounded. Every other value passes through
    /// to [`pgdt_xz_seek::Bulk::new`] exactly as typed.
    pub fn resolved_budget(&self) -> u64 {
        if self.budget == 0 { u64::MAX } else { self.budget }
    }
}

/// `-V`/`--version`'s content: the crate version, the backends this build
/// compiled, and which check implementation it carries.
/// `pgdt_xz_seek::check_implementation()` is the only way to learn the latter: it
/// is a feature's absence and leaves no trace in any command line.
///
/// `clap` prints this beside the command's own name (`#[command(name = ...)]`
/// above), so it starts at the version number rather than repeating the name.
fn version_string() -> String {
    let backends: Vec<&str> = [pgdt_xz_seek::Backend::Liblzma, pgdt_xz_seek::Backend::Xz4rust]
        .into_iter()
        .filter(|b| b.is_available())
        .map(pgdt_xz_seek::Backend::feature)
        .collect();
    format!(
        "{}\nbackends: {}\ncheck implementation: {}",
        env!("CARGO_PKG_VERSION"),
        backends.join(", "),
        pgdt_xz_seek::check_implementation(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_string_names_a_compiled_backend() {
        // Whichever backends this build carries, at least one is compiled —
        // `lib.rs` refuses to build otherwise — so the line is never empty.
        assert!(version_string().contains("backends: "));
        assert!(!version_string().lines().nth(1).unwrap().ends_with(": "));
    }

    fn parse(args: &[&str]) -> Cli {
        use clap::Parser;
        let mut full = vec!["xz-seek", "f.xz", "0"];
        full.extend_from_slice(args);
        Cli::parse_from(full)
    }

    /// The default budget, parsed the same way `Cli`'s own `default_value` is.
    #[test]
    fn budget_defaults_to_the_documented_string() {
        assert_eq!(
            parse(&[]).budget,
            match parse_magnitude(DEFAULT_BUDGET).unwrap() {
                Magnitude::Value(n) => n,
                Magnitude::Max => unreachable!("DEFAULT_BUDGET is a concrete size"),
            }
        );
    }

    /// The pass-through, at the one place the fold happens: every
    /// nonzero budget passes through unmodified, and `0` means unbounded.
    #[test]
    fn resolved_budget_passes_through_except_zero() {
        assert_eq!(parse(&["--budget", "0"]).resolved_budget(), u64::MAX);
        assert_eq!(parse(&["--budget", "1"]).resolved_budget(), 1);
        assert_eq!(parse(&["--budget", "512MiB"]).resolved_budget(), 512 << 20);
    }

    #[test]
    fn index_and_dry_run_together_are_refused() {
        let cli = parse(&["--index", "--dry-run"]);
        // `--index` alone already refuses `START`, so build one that only
        // trips the dry-run/index combination.
        let cli = Cli { start: None, ..cli };
        assert!(cli.validate().is_err());
    }

    /// A command line `clap` accepts, before `validate` has looked at it.
    fn parse_whole(args: &[&str]) -> Cli {
        use clap::Parser;
        Cli::parse_from(std::iter::once("xz-seek").chain(args.iter().copied()))
    }

    /// `--index` refuses a range, `START` alone or with `STOP`, rather than
    /// ignoring it.
    #[test]
    fn index_with_a_range_is_refused() {
        assert_eq!(parse_whole(&["f.xz", "--index"]).validate(), Ok(()));
        for range in [&["0"][..], &["0", "100"]] {
            let mut args = vec!["f.xz", "--index"];
            args.extend_from_slice(range);
            let refusal = parse_whole(&args).validate().unwrap_err();
            assert!(refusal.contains("no range"), "{range:?}: {refusal}");
        }
    }

    /// `--index --seektable none` leaves `--index` nothing to write.
    #[test]
    fn index_with_seektable_none_is_refused() {
        assert_eq!(parse_whole(&["f.xz", "--index", "--seektable", "t.json"]).validate(), Ok(()));
        let refusal =
            parse_whole(&["f.xz", "--index", "--seektable", "none"]).validate().unwrap_err();
        assert!(refusal.contains("--seektable none"), "{refusal}");
    }

    /// `-M 0` is the default and `-M max` no limit, as `xz`'s `--memlimit`
    /// reads them; any other value passes through.
    #[test]
    fn memlimit_zero_is_the_default_and_max_lifts_it() {
        let default = parse(&[]).memlimit;
        assert_eq!(default, 64 << 20);
        assert_eq!(parse(&["-M", "0"]).memlimit, default);
        assert_eq!(parse(&["-M", "max"]).memlimit, u64::MAX);
        assert_eq!(parse(&["-M", "1"]).memlimit, 1);
        assert_eq!(parse(&["-M", "128MiB"]).memlimit, 128 << 20);
    }

    /// `max` is no `START`, while `STOP` reads it as end of file.
    #[test]
    fn max_is_refused_as_start() {
        assert!(parse_start("max").is_err());
        assert_eq!(parse_start("0"), Ok(0));
        assert_eq!(parse_stop("max"), Ok(0));
    }
}
