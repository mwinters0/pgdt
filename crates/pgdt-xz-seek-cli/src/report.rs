//! What the CLI prints on stderr and what exit code it settles on — the
//! three exit codes, the unsupported-check warning, `-Q`/`-q`/`-v`, and the
//! terminal refusal. Kept as pure functions, so the decision logic is
//! unit-testable without a process boundary; `main.rs` is left holding only
//! the I/O. `docs/design/decisions.md`, "D260".

use std::path::Path;

use pgdt_xz_seek::SeekTable;

/// `xz`'s own verbosity ladder (`message.c`'s `message_verbosity`), collapsed
/// to the four rungs this tool consults. `xz` has a fifth, `V_DEBUG`, reached
/// by a second `-v`; nothing this tool prints earns that distinction, so a
/// second `-v` has no further effect here, which [`Verbosity::from_counts`]
/// achieves by clamping at [`Verbosity::Verbose`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verbosity {
    /// Nothing is printed, not even an error. `xz`'s `-qq`.
    Silent,
    /// Errors print; warnings do not. `xz`'s `-q`.
    ErrorOnly,
    /// The default: both errors and warnings print.
    Warning,
    /// [`Verbosity::Warning`], plus one extra detail on whatever printed.
    /// `-v`.
    Verbose,
}

impl Verbosity {
    /// Fold `-q`'s and `-v`'s counts into one level.
    ///
    /// `xz` applies each `-q`/`-v` in the order it appears on the command
    /// line, stepping the ladder one rung at a time and clamping at either
    /// end before the next flag is applied
    /// (`message_verbosity_increase`/`_decrease` in `xz/src/xz/message.c`).
    /// `clap`'s `ArgAction::Count` hands back totals rather than the
    /// interleaving, so this applies the net difference once and clamps only
    /// at the end. The two agree everywhere except where flags clamp at either
    /// end — `Silent`, or `xz`'s `V_DEBUG` — before later opposite flags step
    /// back off it: `-vvv -qq` is `xz`'s `Warning` and `Verbose` here, and
    /// `-qqq -v` its `ErrorOnly` and `Silent` here. Combinations this tool
    /// documents nowhere, since `-q` and `-v` are never both reached for in the
    /// same invocation.
    pub fn from_counts(quiet: u8, verbose: u8) -> Verbosity {
        let net = 2i16 + i16::from(verbose) - i16::from(quiet);
        match net.clamp(0, 3) {
            0 => Verbosity::Silent,
            1 => Verbosity::ErrorOnly,
            2 => Verbosity::Warning,
            _ => Verbosity::Verbose,
        }
    }

    /// Whether an error report prints: `-q`, given twice, suppresses errors
    /// as well, following `xz`.
    pub fn prints_errors(self) -> bool {
        self >= Verbosity::ErrorOnly
    }

    /// Whether the warning prints. Independent of whether it affects the
    /// exit status, which is `-Q`'s axis and not `-q`'s.
    pub fn prints_warnings(self) -> bool {
        self >= Verbosity::Warning
    }

    /// Whether a message earns its one extra detail: the file's name, appended
    /// to the same line.
    pub fn is_verbose(self) -> bool {
        self >= Verbosity::Verbose
    }
}

/// The terminal refusal: true only when the output is actually headed for
/// the terminal that would be corrupted — never when `-o` names a file, and
/// never under `-f`.
pub fn refuses_terminal(stdout_is_terminal: bool, output_to_file: bool, force: bool) -> bool {
    stdout_is_terminal && !output_to_file && !force
}

/// The warning condition: a stream overlapping `range` declares a check
/// this build cannot compute. Returns the reserved check id, for the
/// message; `None` means every stream the range touches has a check this
/// build implements (or the range is empty).
///
/// Computed before the read, its result used only once the read has
/// succeeded. Under `Verify::Full`
/// the library raises `Error::UnsupportedCheck` before a byte of such a
/// block decodes (`crates/pgdt-xz-seek/src/decode.rs`), so a caller who reaches this function
/// with a successful read has already proven that either this returns
/// `None` or the verify mode was `Streaming`/`Off`, for which the library
/// decodes the block unverified and raises nothing.
pub fn touches_unsupported_check(table: &SeekTable, range: std::ops::Range<u64>) -> Option<u8> {
    // xz: XZ2 — `xz` decodes a stream with a check it does not support, with a
    // warning, so this tool warns where `xz` would.
    if range.start >= range.end {
        return None;
    }
    table.streams.iter().find_map(|s| {
        let stream_start = s.uncompressed_offset;
        let stream_end = stream_start + s.uncompressed_size;
        let overlaps = stream_start < range.end && range.start < stream_end;
        (overlaps && !s.check.is_supported()).then(|| s.check.id())
    })
}

/// Print an error, per `verbosity`, and exit `1`. Every error exits
/// `1`, whichever of the library's variants raised it, and `-Q` has no say
/// here: it opts a caller out of the *warning*'s exit status, never an
/// error's.
pub fn fail(verbosity: Verbosity, file: &Path, message: impl std::fmt::Display) -> ! {
    // xz: XZ21 — `xz`'s `E_ERROR` is 1, and no later warning lowers it.
    if verbosity.prints_errors() {
        if verbosity.is_verbose() {
            eprintln!("xz-seek: {message} [{}]", file.display());
        } else {
            eprintln!("xz-seek: {message}");
        }
    }
    std::process::exit(1);
}

/// Print the unsupported-check warning, per `verbosity`, and exit `2` unless `no_warn`
/// (`-Q`) says the exit status should stay `0`. `no_warn` never affects
/// whether the message prints — that is `verbosity`'s axis alone, matching
/// `xz`'s own `-Q`/`-q` being independent switches (`set_exit_no_warn` vs.
/// `message_verbosity_decrease` in `xz/src/xz/args.c`).
pub fn warn(verbosity: Verbosity, file: &Path, no_warn: bool, message: impl std::fmt::Display) {
    // xz: XZ21 — `xz`'s `E_WARNING` is 2, below `E_ERROR` and above success.
    if verbosity.prints_warnings() {
        if verbosity.is_verbose() {
            eprintln!("xz-seek: warning: {message} [{}]", file.display());
        } else {
            eprintln!("xz-seek: warning: {message}");
        }
    }
    if !no_warn {
        std::process::exit(2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pgdt_xz_seek::Check;

    #[test]
    fn verbosity_from_counts_matches_xz_at_zero_and_one() {
        assert_eq!(Verbosity::from_counts(0, 0), Verbosity::Warning);
        assert_eq!(Verbosity::from_counts(1, 0), Verbosity::ErrorOnly);
        assert_eq!(Verbosity::from_counts(2, 0), Verbosity::Silent);
        assert_eq!(Verbosity::from_counts(3, 0), Verbosity::Silent); // clamped
        assert_eq!(Verbosity::from_counts(0, 1), Verbosity::Verbose);
        assert_eq!(Verbosity::from_counts(0, 2), Verbosity::Verbose); // clamped
    }

    #[test]
    fn verbosity_predicates_are_monotone() {
        assert!(!Verbosity::Silent.prints_errors());
        assert!(!Verbosity::Silent.prints_warnings());
        assert!(Verbosity::ErrorOnly.prints_errors());
        assert!(!Verbosity::ErrorOnly.prints_warnings());
        assert!(Verbosity::Warning.prints_errors());
        assert!(Verbosity::Warning.prints_warnings());
        assert!(!Verbosity::Warning.is_verbose());
        assert!(Verbosity::Verbose.prints_errors());
        assert!(Verbosity::Verbose.prints_warnings());
        assert!(Verbosity::Verbose.is_verbose());
    }

    #[test]
    fn terminal_is_refused_only_when_it_would_be_written_to() {
        assert!(refuses_terminal(true, false, false));
        assert!(!refuses_terminal(false, false, false)); // not a terminal
        assert!(!refuses_terminal(true, true, false)); // `-o` names a file
        assert!(!refuses_terminal(true, false, true)); // `-f`
    }

    fn stream(offset: u64, size: u64, check: Check) -> pgdt_xz_seek::StreamEntry {
        pgdt_xz_seek::StreamEntry {
            compressed_offset: 0,
            uncompressed_offset: offset,
            compressed_size: 0,
            uncompressed_size: size,
            check,
            padding: 0,
            first_block: 0,
            block_count: 1,
            first_block_dict_size: Some(0),
        }
    }

    fn table(streams: Vec<pgdt_xz_seek::StreamEntry>) -> SeekTable {
        SeekTable { compressed_file_size: 0, streams, blocks: Vec::new() }
    }

    #[test]
    fn touches_unsupported_check_finds_an_overlapping_reserved_stream() {
        let t =
            table(vec![stream(0, 100, Check::Crc64), stream(100, 50, Check::Unsupported(0x05))]);
        assert_eq!(touches_unsupported_check(&t, 0..100), None);
        assert_eq!(touches_unsupported_check(&t, 90..110), Some(0x05));
        assert_eq!(touches_unsupported_check(&t, 100..150), Some(0x05));
        assert_eq!(touches_unsupported_check(&t, 150..150), None); // empty
        assert_eq!(touches_unsupported_check(&t, 200..300), None); // past both
    }
}
