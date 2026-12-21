//! **What a stream's checkpoints may cost beside it**: the share of its stored
//! bytes their windows are kept within ([`CheckpointBudget`]), and what an
//! index's took of it ([`WindowSpend`]) — one rule for every codec a first pass
//! places checkpoints in (`docs/design/decisions.md`, "D319").

/// **The share of a compressed stream's stored bytes its checkpoints' windows
/// may take**, as a cache keeps them: what a person sees beside a dump is a
/// share of the dump's own size.
///
/// A checkpoint the spacing owes is kept where the windows stored so far with
/// its own are within this share of the compressed bytes before it, and passed
/// over where they are not, the pallet before it running on to the next the
/// spacing owes, or to a place before it that needs no window. So the rule is the file's and the share's alone, a pass stopped
/// short is inside the share too, and a wider share places checkpoints closer,
/// up to the spacing and no closer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CheckpointBudget(u32);

impl CheckpointBudget {
    /// No window kept: only the checkpoints needing none, a gzip member's or an
    /// lz4 or zstd frame's start, and an lz4 block's that leans on none.
    pub const NONE: CheckpointBudget = CheckpointBudget(0);

    /// What a pass told of no other places within: far past a gzip or an lz4
    /// dump's windows, and a ceiling a zstd one may meet, its windows being
    /// near it at zstd's default level and past it at some higher one
    /// (`docs/design/decisions.md`, "D319"). *Rejected:* a default for zstd
    /// apart, gzip and lz4 reaching neither.
    pub const DEFAULT: CheckpointBudget = CheckpointBudget::percent(10);

    /// `percent` hundredths of the stream's stored bytes.
    pub const fn percent(percent: u16) -> CheckpointBudget {
        CheckpointBudget(percent as u32 * 100)
    }

    /// `points` hundredths of a percent, the finest share there is.
    pub const fn basis_points(points: u32) -> CheckpointBudget {
        CheckpointBudget(points)
    }

    /// What windows may take of a stream `passed` stored bytes into it.
    fn of(self, passed: u64) -> u64 {
        u64::try_from(u128::from(passed) * u128::from(self.0) / 10_000).unwrap_or(u64::MAX)
    }
}

impl Default for CheckpointBudget {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl std::fmt::Display for CheckpointBudget {
    /// `15%`, `2.5%`, or `none`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (whole, rest) = (self.0 / 100, self.0 % 100);
        match (self.0, rest) {
            (0, _) => f.write_str("none"),
            (_, 0) => write!(f, "{whole}%"),
            (_, rest) if rest % 10 == 0 => write!(f, "{whole}.{}%", rest / 10),
            (_, rest) => write!(f, "{whole}.{rest:02}%"),
        }
    }
}

impl std::str::FromStr for CheckpointBudget {
    type Err = String;

    /// A percentage, `15%` or `2.5%`, to a hundredth of one, or `none`.
    fn from_str(text: &str) -> Result<Self, String> {
        let refused = || {
            format!(
                "`{text}` is no budget: state a percentage of the file, as `10%` or `2.5%`, or `none`"
            )
        };
        if text == "none" {
            return Ok(Self::NONE);
        }
        let number = text.strip_suffix('%').ok_or_else(refused)?;
        let (whole, rest) = number.split_once('.').unwrap_or((number, "0"));
        let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        if !digits(whole) || !digits(rest) || rest.len() > 2 {
            return Err(refused());
        }
        let points = format!("{whole}{rest:0<2}").parse().map_err(|_| refused())?;
        Ok(Self::basis_points(points))
    }
}

/// **What an index's windows took of the budget they were placed within**, as
/// far as its last checkpoint: what a pass resumed over the index goes on from,
/// at the share it states, so the index it builds is the one an uninterrupted
/// pass builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct WindowSpend {
    /// The share the checkpoints were placed within.
    pub budget: CheckpointBudget,
    /// The bytes their windows take, stored.
    pub stored: u64,
    /// How many checkpoints the spacing owed before the last, or before the
    /// file's end where the index is complete, were passed over, each leaving a
    /// pallet wider by up to about a spacing.
    pub passed_over: u64,
}

impl WindowSpend {
    /// Nothing placed yet, within `budget`.
    pub(super) fn none_of(budget: CheckpointBudget) -> WindowSpend {
        WindowSpend { budget, stored: 0, passed_over: 0 }
    }

    /// How many stored bytes a window placed `passed` compressed bytes into the
    /// stream may take.
    pub(super) fn room(&self, passed: u64) -> u64 {
        self.budget.of(passed).saturating_sub(self.stored)
    }
}

#[cfg(test)]
mod tests;
