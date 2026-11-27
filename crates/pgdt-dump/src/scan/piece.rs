//! **A piece of an `INSERT` run read, and the pieces folded**: the run's lines from a line's start inside
//! it to a limit, read by a scanner entered there, answering what the run's
//! serial read answers over its bytes, relative to where it was entered
//! (`docs/design/roadmap-P8-inserts.md`, "A run is held to the device-bound
//! target").
//!
//! **A piece is entered** ([`RunEntry`]) in one of three places a line's
//! start can be in — between statements, between a statement's tuples, or
//! inside a tuple the piece before owns — its lexer in one of three states
//! ([`Entry`](crate::lex::Entry)), the run's columns and its statement's layout as founded
//! before it: a place a guess can name. Or it is entered exactly where the
//! piece before left the run's read, wherever that is, the statement in
//! flight's head or the tuple it stands in held from where it begins.
//!
//! **A piece reads every line starting before its limit, and a tuple
//! straddling the limit is its own**: it reads on past the limit to that
//! tuple's `)`, hands it out, and stops there. The piece after it is entered
//! at the limit inside that tuple, which it reads past handing nothing out.
//! **Where it leaves the run is its exit** ([`RunExit`]): the run's read
//! exactly at the limit, and the place it stands in there where it is one —
//! for a straddling tuple, the place after its `)`
//! (`docs/design/decisions.md`, "D195").
//!
//! **What it answers is relative to its entry** ([`PieceEnd`]): its tuples
//! counted from its first, the statement it was entered inside counted from
//! its entry, its first tuple a checkpoint only where the pieces before it
//! leave it the first in its window. [`RunFold`] folds the pieces' answers
//! in file order into what the run's serial read answers ("D194").
//! Synchronous, and no I/O: a piece is read out of a buffer its caller hands
//! it.

use pgdt_core::Result;
use pgdt_model::{Construct, FileLine};

use super::{
    BegunStatement, Checkpoint, Event, Excess, Met, PieceEnd, RunEnd, RunEntry, RunRow, RunTuple,
    ScannedLine, Scanner, StatementEnd, StatementStart, Unwritten,
};

/// **A piece of an `INSERT` run read out of a buffer**: a scanner entered at
/// its [`RunEntry`], handing out its tuples and statement ends as the run's
/// read does, relative to its entry, until its limit or the run's end.
#[derive(Debug)]
pub struct RunPiece {
    scanner: Scanner,
    done: bool,
}

impl RunPiece {
    /// **The piece entered at `entry`, at `at`, the start of a line on
    /// `line` inside the run, to `limit`**: it reads every line starting
    /// before `limit`, and past it a tuple straddling it.
    pub fn new(entry: &RunEntry, at: u64, line: FileLine, limit: u64) -> Self {
        Self { scanner: Scanner::enter_run(entry, at, line, limit), done: false }
    }

    /// The absolute offset the buffer it reads must begin at: the first
    /// byte its entry holds, or where it was entered.
    pub fn base(&self) -> u64 {
        self.scanner.held_from()
    }

    /// **Its next tuple or statement end**, out of `buf`, the bytes from
    /// [`base`](Self::base) on, `eof` where they run to the file's end —
    /// `None` once it has reached its exit or its run's end, or where it
    /// needs bytes `buf` does not hold.
    pub fn next_event<'b>(&mut self, buf: &'b [u8], eof: bool) -> Result<Option<Event<'b>>> {
        if self.done {
            return Ok(None);
        }
        match self.scanner.next_event(buf, eof)? {
            Some(Event::RunEnd(_)) => {
                self.done = true;
                Ok(None)
            }
            event => {
                self.done = event.is_none() && self.scanner.piece_ended();
                Ok(event)
            }
        }
    }

    /// The row written for the tuple it last handed out, as
    /// [`Scanner::run_row`] has it.
    pub fn run_row(&self) -> Option<std::result::Result<RunRow<'_>, Unwritten>> {
        self.scanner.run_row()
    }

    /// **What it answers**, once it has handed out its last event: `None`
    /// before.
    pub fn end(mut self) -> Option<PieceEnd> {
        self.done.then(|| self.scanner.take_piece_end()).flatten()
    }
}

/// **A run's pieces folded in file order**: each one's tuples and statement
/// ends made the run's ([`tuple`](Self::tuple),
/// [`statement_end`](Self::statement_end)), then its answers
/// ([`piece`](Self::piece)), and the run's end as its serial read states it
/// ([`end`](Self::end)).
#[derive(Debug, Default)]
pub struct RunFold {
    tuples: u64,
    /// The statement in flight at the last piece's exit.
    statement: Option<BegunStatement>,
    /// Whether the piece folded next was entered inside it, until its end.
    entering: bool,
    last_window: Option<u64>,
    blank: Option<ScannedLine>,
    longest: Option<ScannedLine>,
    excess: Option<Excess>,
    unread: Option<(StatementStart, Construct)>,
    vertical_tab: Option<StatementStart>,
    checkpoints: Vec<Checkpoint>,
    last_line: Option<(u64, FileLine, FileLine)>,
}

impl RunFold {
    /// The run's tuple a piece's `tuple` is.
    pub fn tuple(&self, tuple: RunTuple) -> RunTuple {
        let entered = self.statement.as_ref().filter(|_| self.entering);
        let place = tuple.place + entered.map_or(0, |statement| statement.tuples);
        RunTuple { index: tuple.index + self.tuples, place, ..tuple }
    }

    /// The run's statement end a piece's `end` is: the first a piece entered
    /// inside a statement hands out ends that one, which the pieces before
    /// it met too.
    pub fn statement_end(&mut self, end: StatementEnd) -> StatementEnd {
        if !std::mem::take(&mut self.entering) {
            return end;
        }
        let met = self.statement.as_ref().map(|statement| statement.met).unwrap_or_default();
        StatementEnd {
            read: end.read && met.unread.is_none(),
            vertical_tab: end.vertical_tab || met.vertical_tab,
            ..end
        }
    }

    /// **Fold a piece's answers**, after its tuples and statement ends.
    pub fn piece(&mut self, end: &PieceEnd) {
        let base = self.tuples;
        let (mut before, mut entered_tuples, mut head) = (0, 0, None);
        if let Some(entered) = &end.entered {
            let statement = self.statement.as_mut().expect("a piece entered inside a statement");
            (before, entered_tuples) = (statement.tuples, entered.tuples);
            statement.head_end = statement.head_end.or(entered.head_end);
            head = Some((statement.statement, statement.head_end));
            statement.tuples += entered.tuples;
            statement.met = Met {
                unread: statement.met.unread.or(entered.met.unread),
                vertical_tab: statement.met.vertical_tab || entered.met.vertical_tab,
            };
            if entered.closed {
                let BegunStatement { start, met, .. } = self.statement.take().expect("entered");
                if let Some(construct) = met.unread {
                    self.unread.get_or_insert((start, construct));
                }
                if met.vertical_tab {
                    self.vertical_tab.get_or_insert(start);
                }
            }
        }
        if let Some(unread) = end.unread {
            self.unread.get_or_insert(unread);
        }
        if let Some(vertical_tab) = end.vertical_tab {
            self.vertical_tab.get_or_insert(vertical_tab);
        }
        if let Some(begun) = end.begun {
            self.statement = Some(begun);
        }
        let rebased = |checkpoint: &Checkpoint| {
            let mut checkpoint = *checkpoint;
            if checkpoint.row < entered_tuples {
                checkpoint.place += before;
                // Its statement's start and head lie behind a guessed piece.
                if let (false, Some((statement, head_end))) = (end.exact, head) {
                    checkpoint.statement = statement;
                    checkpoint.head = head_end.map_or(0, |head_end| head_end - statement);
                }
            }
            checkpoint.row += base;
            checkpoint
        };
        if let Some((first, window)) = &end.first
            && self.last_window.is_some_and(|last| last != *window)
        {
            self.checkpoints.push(rebased(first));
        }
        self.checkpoints.extend(end.checkpoints.iter().map(rebased));
        self.last_window = end.last_window.or(self.last_window);
        if end.last_line.is_some() {
            self.longest = ScannedLine::fold(self.longest, self.blank.take());
            self.last_line = end.last_line;
        }
        self.longest = ScannedLine::fold(self.longest, end.longest_line);
        self.blank = ScannedLine::fold(self.blank, end.blank);
        self.excess = Excess::fold(self.excess, end.row_excess);
        self.tuples += end.tuples;
        self.entering = self.statement.is_some();
    }

    /// **The run's end**, `end` as the piece it ended in read it and
    /// `unclosed` its statement closed by it, as
    /// [`statement_end`](Self::statement_end) made it the run's — folded
    /// before that piece's answers.
    pub fn end(&self, end: &RunEnd, unclosed: Option<StatementEnd>) -> RunEnd {
        let (end_offset, end_line, last) =
            self.last_line.unwrap_or((end.end_offset, end.end_line, end.end_line));
        RunEnd {
            end_offset,
            end_line,
            row_count: self.tuples,
            columns: end.columns.clone(),
            unclosed: unclosed.map(|unclosed| StatementEnd { line: last, ..unclosed }),
            unread: self.unread,
            vertical_tab: self.vertical_tab,
            checkpoints: self.checkpoints.clone(),
            longest_line: self.longest,
            row_excess: self.excess,
        }
    }
}

#[cfg(test)]
mod tests;
