//! **The entry-state speculation** (`docs/design/roadmap-P8-inserts.md`, "A
//! run is held to the device-bound target"): a piece of an `INSERT` run cut at
//! a line's start, lexed from each state a line's start inside a run can be in,
//! so pieces lexed at once are settled in file order, each taking the exit of
//! the state the one before left.
//!
//! **The states are three** ([`Entry`]): between tokens, inside a plain
//! literal, and inside an escape literal. A backslash ending a line inside an
//! escape literal escapes its newline and ends the line (`Lexer::line_observed`),
//! so a line's start is never mid-escape and needs no state of its own. A
//! line starting anywhere else — inside a quoted identifier, a bit string, a
//! `/* */` comment or a dollar-quoted body, or after a literal a newline may
//! continue — is outside the set, which a `pg_dump` run reaches only where a
//! name it quotes holds an LF, and no fixture's does; a piece entered so is
//! lexed again from it ([`Speculation::settle`]), correct and serial.

use super::{Lexer, Quote, Region};

/// **A state a line's start inside an `INSERT` run can be in**, which a piece
/// cut there is lexed from ([`Speculation`]). See the module docs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Entry {
    /// Between tokens, no literal before it a newline may continue.
    Code,
    /// Inside a literal `''` alone escapes in ([`Quote::Plain`]).
    Plain,
    /// Inside a literal a backslash escapes in ([`Quote::Escape`]).
    Escape,
}

impl Entry {
    /// Every entry, in the order a [`Speculation`] holds their exits.
    pub(crate) const ALL: [Self; 3] = [Self::Code, Self::Plain, Self::Escape];

    /// The entry `lexer` stands in at a line's start, `None` where it is
    /// outside the set.
    pub(crate) fn of(lexer: &Lexer) -> Option<Self> {
        match (&lexer.region, lexer.continuation) {
            (Region::Code, None) => Some(Self::Code),
            (Region::Quoted(Quote::Plain), _) => Some(Self::Plain),
            (Region::Quoted(Quote::Escape), _) => Some(Self::Escape),
            _ => None,
        }
    }

    /// A lexer standing in it under `standard_conforming_strings`, as a run
    /// opened under it reads its values (I50).
    pub(crate) const fn lexer(self, standard_strings: bool) -> Lexer {
        let region = match self {
            Self::Code => Region::Code,
            Self::Plain => Region::Quoted(Quote::Plain),
            Self::Escape => Region::Quoted(Quote::Escape),
        };
        Lexer { region, standard_strings, continuation: None }
    }
}

/// **Where a piece of whole lines leaves the lexer from each [`Entry`]**: what
/// a worker answers of its piece before it knows which state the piece
/// starts in, which the pieces before it settle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Speculation {
    /// Each entry's lexer past the piece, in [`Entry::ALL`]'s order.
    exits: [Lexer; 3],
}

impl Speculation {
    /// Lex `piece` — whole lines, each ending at an LF but its last, which
    /// may end where the file does — from each entry under
    /// `standard_conforming_strings`.
    pub(crate) fn lex(piece: &[u8], standard_strings: bool) -> Self {
        let exits = Entry::ALL.map(|entry| {
            let mut lexer = entry.lexer(standard_strings);
            lexer.lines(piece);
            lexer
        });
        Self { exits }
    }

    /// Where the piece leaves a lexer it was entered at in `entry`.
    pub(crate) fn exit(&self, entry: Entry) -> &Lexer {
        &self.exits[entry as usize]
    }

    /// **Where `piece`, the piece this speculated, leaves `from`**, the lexer
    /// the pieces before it left: its entry's exit, or, where `from` is
    /// outside the set, the piece lexed again from it, as the serial pass
    /// lexes it.
    pub(crate) fn settle(&self, from: &Lexer, piece: &[u8]) -> Lexer {
        debug_assert_eq!(
            from.standard_strings, self.exits[0].standard_strings,
            "a run reads its values under one setting"
        );
        match Entry::of(from) {
            Some(entry) => self.exit(entry).clone(),
            None => {
                let mut lexer = from.clone();
                lexer.lines(piece);
                lexer
            }
        }
    }
}

impl Lexer {
    /// Lex `piece`'s whole lines in order, each with its LF stripped, the
    /// last where no LF ends it: what [`Lexer::line_observed`] does a line at
    /// a time, telling nothing of what it found.
    pub(crate) fn lines(&mut self, piece: &[u8]) {
        for line in piece.split_inclusive(|&b| b == b'\n') {
            let line = line.strip_suffix(b"\n").unwrap_or(line);
            self.line_observed(line, |_, _| {}, &mut ());
        }
    }
}

#[cfg(test)]
mod tests;
