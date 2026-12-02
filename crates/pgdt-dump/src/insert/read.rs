//! Reading one `INSERT` statement a line at a time: each line lexed for its
//! regions' [`Boundary`]s, the code between them cut into tokens, and the
//! tokens read against the statement's grammar, what a line leaves open — a
//! region, a tuple, the header — carried to the next.
//!
//! **A position is the caller's**: whatever origin it gives the first line,
//! held to across the statement, every [`Tuple`], [`Field`] and [`Refusal`]
//! naming one. Each line comes in a slice holding it, and every byte from
//! [`InsertReader::held_from`] before it, so a caller reading a file a buffer
//! at a time keeps no more of a statement than its head or the tuple it
//! stands in
//! (`docs/design/decisions.md`, "D173").

use std::ops::Range;

use pgdt_core::internal::Cursor;

use super::{Construct, Field, Header, Refusal, StatementScan, Text, Tuple, Value};
use crate::lex::{Boundary, Entry, Lexer, Prefix, ident_cont, ident_start};

/// What a statement's reader hands on as it reads.
pub(crate) trait Tuples {
    /// The statement's header, once its `VALUES` or `DEFAULT VALUES` is read.
    fn header(&mut self, header: &Header);
    /// A tuple, once its `)` is read, a `DEFAULT VALUES` statement's at its
    /// `VALUES`. A tuple handed on may still belong to
    /// a statement refused later, its `;` deciding.
    fn tuple(&mut self, tuple: &Tuple<'_>);
    /// **Whether the reader stops at `tuple`'s `(`** rather than hand it on,
    /// asked as its `)` is read: the line is read no further, and the reader
    /// stands at that `(` as before it, but for the arity the tuple settled,
    /// so a line read next from there reads the tuple again ([`Stop::At`]). Never, by default.
    fn stops(&mut self, _tuple: &Tuple<'_>) -> bool {
        false
    }
    /// **Whether the reader reads no further past `tuple`'s `)`**, asked once
    /// it is handed on: the line is read no further, and the reader stands
    /// past the `)`, its grammar between tuples but its depth and lexer where
    /// they stood, so it is read no further ([`Stop::Past`]). Never, by default.
    fn ends(&mut self, _tuple: &Tuple<'_>) -> bool {
        false
    }
}

/// **Where a reader entered at a line's start inside a statement stands**
/// (`crate::scan::RunEntry`): between its tuples, a `(` expected next, or
/// inside a tuple the piece before owns, which it reads past to its `)`
/// handing nothing on, and then stands after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Within {
    /// Between tuples, its tuples as wide as `arity` where it is known.
    Tuples { arity: Option<usize> },
    /// Inside a tuple the piece before owns, its tuples `arity` wide.
    Owned { arity: usize },
}

/// **Where its out stopped the last line a reader read**
/// ([`InsertReader::stop`]), the rest of the line unread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    /// At a tuple's `(`, at this position ([`Tuples::stops`]): it stands
    /// between tuples, its lexer as before the `(`, so its next line is read
    /// from there.
    At(usize),
    /// Past a tuple's `)` ([`Tuples::ends`]): its grammar stands between
    /// tuples, its depth and lexer not, so it reads no further.
    Past,
}

/// Where a statement ended, and whether it was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Statement {
    /// The position of the `;` ending it: the first outside every region and
    /// every parenthesis, psql's rule (I96), as [`StatementScan`] finds it
    /// for every other statement — here counted over the tokens the reader
    /// cuts ([`InsertReader::line`]). `None` where the slice ended first.
    pub semicolon: Option<usize>,
    /// Just past its `;`, or the slice's end.
    pub end: usize,
    /// What made it unreadable, at the first token that did.
    pub refused: Option<Refusal>,
}

/// Reads `INSERT` statements under one `standard_conforming_strings`
/// setting (I50), a line at a time, its buffers reused from one statement to
/// the next. Not a statement at a time: under `--rows-per-insert` one holds
/// as many tuples as asked, so a tuple is the unit a caller holds.
#[derive(Debug, Clone)]
pub(crate) struct InsertReader {
    standard_strings: bool,
    /// Where the statement's lines leave the lexer; its `;` is the
    /// reader's to find.
    scan: StatementScan,
    boundaries: Vec<Boundary>,
    parse: Parse,
}

impl InsertReader {
    pub(crate) fn new(standard_strings: bool) -> Self {
        Self {
            standard_strings,
            scan: StatementScan::new(standard_strings),
            boundaries: Vec::new(),
            parse: Parse::at(0),
        }
    }

    /// Read the statement starting at `src[at..]`, whitespace and comments
    /// ahead of it included, handing `out` its header and each tuple as it
    /// closes, and say where it ended: [`begin`](Self::begin) and
    /// [`line`](Self::line) over every line of `src` from `at`, positions
    /// being offsets into it. A refused statement is still read to its `;`,
    /// so the caller knows where the next one starts.
    #[cfg(test)]
    pub(crate) fn statement(&mut self, src: &[u8], at: usize, out: &mut impl Tuples) -> Statement {
        self.begin(at);
        let mut start = at;
        loop {
            let end = memchr::memchr(b'\n', &src[start..]).map_or(src.len(), |k| start + k);
            if let Some(statement) = self.line(src, 0, start..end, out) {
                return statement;
            }
            if end == src.len() {
                return Statement { semicolon: None, end, refused: self.refused() };
            }
            start = end + 1;
        }
    }

    /// **A reader entered at position `at`, a line's start inside a
    /// statement**, its lexer in `entry`, standing `within` it: between its
    /// tuples, or inside one a reader before it owns. Where its statement
    /// begins and its head ends lie behind it, so it says `at` for both
    /// ([`statement_start`](Self::statement_start),
    /// [`head_end`](Self::head_end)).
    pub(crate) fn entered(standard_strings: bool, entry: Entry, at: usize, within: Within) -> Self {
        let mut reader = Self::new(standard_strings);
        reader.scan = StatementScan::entered(entry.lexer(standard_strings));
        reader.parse.start = at;
        reader.parse.head_end = Some(at);
        match within {
            Within::Tuples { arity } => {
                reader.parse.state = State::TupleOpen;
                reader.parse.arity = arity;
            }
            Within::Owned { arity } => {
                reader.parse.state = State::Owned;
                reader.parse.arity = Some(arity);
                // The tuple's `(`, which its `)` closes.
                reader.parse.depth = 1;
            }
        }
        // A literal the line starts inside, read as one to its close.
        let kind = match entry {
            Entry::Code => None,
            Entry::Plain => Some(Text::Standard),
            Entry::Escape => Some(Text::Escape),
        };
        reader.parse.open =
            kind.map(|kind| Open::Literal { start: at, quote: at, kind, continued: false });
        reader
    }

    /// **Where a reader standing at a line's start inside a statement can
    /// be entered from**: between its tuples, a `(` expected next, no region
    /// open and none to continue; or inside a tuple a reader before it owns,
    /// which it was entered in — `None` anywhere else.
    pub(crate) fn within(&self) -> Option<Within> {
        match self.parse.state {
            State::TupleOpen
                if self.parse.open.is_none()
                    && self.parse.pending.is_none()
                    && Entry::of(self.scan.lexer()) == Some(Entry::Code) =>
            {
                Some(Within::Tuples { arity: self.arity() })
            }
            State::Owned => self.parse.arity.map(|arity| Within::Owned { arity }),
            _ => None,
        }
    }

    /// The width the statement's tuples must have: its column list's, or its
    /// first tuple's once read.
    pub(crate) fn arity(&self) -> Option<usize> {
        match self.parse.columns.len() {
            0 => self.parse.arity,
            listed => Some(listed),
        }
    }

    /// Where its lexer stands.
    pub(crate) fn lexer(&self) -> &Lexer {
        self.scan.lexer()
    }

    /// Start a statement at position `at`, whitespace and comments ahead of
    /// it included, whatever the last one left open.
    pub(crate) fn begin(&mut self, at: usize) {
        self.scan.reset();
        self.parse.reset(at);
    }

    /// **Where its out stopped the last line it read**, `None` where the
    /// line was read whole.
    pub(crate) fn stop(&self) -> Option<Stop> {
        self.parse.stop
    }

    /// Read the statement's next line, at positions `line` — its newline
    /// excluded, the line after a `;` starting there — out of `src`, whose
    /// first byte is at position `base` and which holds every byte from
    /// [`held_from`](Self::held_from) on, handing `out` what it closes. The
    /// statement's end where the line holds its `;`, past which the grammar
    /// reads nothing of the line, though the lexer has read it all.
    ///
    /// **The reader counts the statement's parentheses itself**, at each
    /// `(`, `)` and `;` it cuts from its code, its lexer counting none
    /// ([`StatementScan::feed_line_uncounted`]): every byte of code becomes
    /// a token here anyway. Its state alone would not do, a refused
    /// statement still ending at psql's `;` (`docs/design/decisions.md`,
    /// "D172").
    pub(crate) fn line(
        &mut self,
        src: &[u8],
        base: usize,
        line: Range<usize>,
        out: &mut impl Tuples,
    ) -> Option<Statement> {
        debug_assert!(self.held_from().is_none_or(|held| held >= base), "a held byte dropped");
        self.parse.stop = None;
        self.boundaries.clear();
        self.scan
            .feed_line_uncounted(&src[line.start - base..line.end - base], &mut self.boundaries);
        let mut read = Read {
            src,
            base,
            out,
            standard_strings: self.standard_strings,
            parse: &mut self.parse,
        };
        let semicolon = read.line(line.start, line.end, &self.boundaries);
        match self.parse.stop {
            None => {}
            Some(Stop::Past) => return None,
            Some(Stop::At(_)) => {
                // As at the tuple's `(`, which the whole line's lexing, and
                // any region it opened after the `)`, moved past.
                self.parse.at_tuple();
                self.scan.at_tuple();
                return None;
            }
        }
        let semicolon = semicolon?;
        self.scan.ended();
        Some(Statement { semicolon: Some(semicolon), end: semicolon + 1, refused: self.refused() })
    }

    /// Whether a statement is in flight: a token read since the last `;`,
    /// which a line after it on its own line begins.
    pub(crate) fn in_flight(&self) -> bool {
        self.scan.in_flight()
    }

    /// Whether the lines read end inside a literal, a quoted identifier, a
    /// comment or a dollar-quoted body.
    pub(crate) fn in_quote(&self) -> bool {
        self.scan.in_quote()
    }

    /// What made the statement read so far unreadable, at the first token
    /// that did.
    pub(crate) fn refused(&self) -> Option<Refusal> {
        self.parse.refused
    }

    /// Whether a plain literal's backslash is its value's own byte (I50).
    pub(crate) fn standard_strings(&self) -> bool {
        self.standard_strings
    }

    /// Where the statement in flight began ([`begin`](Self::begin)).
    pub(crate) fn statement_start(&self) -> usize {
        self.parse.start
    }

    /// Just past the statement's `VALUES`, once it is read, its header handed
    /// on or refused — `None` before, but in a reader [`entered`](Self::entered), and for
    /// `DEFAULT VALUES`, whose one tuple is in its head.
    pub(crate) fn head_end(&self) -> Option<usize> {
        self.parse.head_end
    }

    /// The `(` of the tuple the lines read end inside, `None` between
    /// tuples and inside one a reader before it owns.
    pub(crate) fn open_tuple(&self) -> Option<usize> {
        use State as S;
        matches!(
            self.parse.state,
            S::Value | S::Sign(_) | S::WordValue | S::AfterValue | S::Uescape
        )
        .then_some(self.parse.tuple_start)
    }

    /// **Read a statement's head**, `head` its bytes from `at`, where it
    /// begins, through its `VALUES`, handing `out` its header: the reader
    /// then stands between its tuples, as at a run's checkpoint, so a tuple
    /// read next is laid out as the statement's first was
    /// (`docs/design/decisions.md`, "D181"). `false` where `head` is not
    /// one, the statement refused or anything following its `VALUES`.
    pub(crate) fn read_head(&mut self, head: &[u8], at: usize, out: &mut impl Tuples) -> bool {
        self.begin(at);
        let mut start = 0;
        loop {
            let end = memchr::memchr(b'\n', &head[start..]).map_or(head.len(), |k| start + k);
            if self.line(head, at, at + start..at + end, out).is_some() {
                return false;
            }
            if end == head.len() {
                break;
            }
            start = end + 1;
        }
        self.parse.state == State::TupleOpen && self.parse.head_end == Some(at + head.len())
    }

    /// The first byte the next line's slice must still hold: the statement's
    /// start until its header is handed on, then the `(` of a tuple not yet
    /// closed — `None` between tuples, and once the statement is refused,
    /// where the next line alone is read.
    pub(crate) fn held_from(&self) -> Option<usize> {
        use State as S;
        match self.parse.state {
            S::Insert
            | S::Into
            | S::Name
            | S::NameDot
            | S::NamePart
            | S::AfterName
            | S::Column
            | S::AfterColumn
            | S::AfterColumns
            | S::Overriding
            | S::OverridingValue
            | S::AfterOverriding
            | S::DefaultValues(_) => Some(self.parse.start),
            S::Value | S::Sign(_) | S::WordValue | S::AfterValue | S::Uescape => {
                Some(self.parse.tuple_start)
            }
            // A tuple the reader before owns, which holds it.
            S::Owned
            | S::TupleOpen
            | S::AfterTuple
            | S::Conflict
            | S::ConflictDo
            | S::ConflictAction
            | S::AfterConflict
            | S::Done
            | S::Refused => None,
        }
    }
}

/// A token of the code between regions, or a region read whole.
#[derive(Debug, Clone)]
enum Tok {
    /// An identifier or keyword, bare.
    Word(Range<usize>),
    /// A `"…"` identifier, its quotes included.
    Quoted(Range<usize>),
    /// An unsigned number.
    Number(Range<usize>),
    /// Any other byte of code, at its position.
    Punct(u8, usize),
    /// A string constant, its span from its prefix through its last piece.
    Literal { span: Range<usize>, kind: Text, pieces: Range<usize> },
}

/// A region open across what has been lexed so far.
#[derive(Debug, Clone, Copy)]
enum Open {
    Literal {
        start: usize,
        quote: usize,
        kind: Text,
        continued: bool,
    },
    Identifier(usize),
    Comment,
    /// A dollar-quoted body whose delimiter is `start..end`.
    Dollar {
        start: usize,
        end: usize,
    },
}

/// A literal closed whose next line may continue it, held until a token
/// says it was not continued.
#[derive(Debug, Clone, Copy)]
struct Pending {
    start: usize,
    end: usize,
    kind: Text,
    /// Its first piece's index in [`Parse::pieces`].
    first: usize,
}

/// Where the grammar stands, by what it expects next.
#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Insert,
    Into,
    Name,
    /// After a name's first part: a `.` or what follows the name.
    NameDot,
    NamePart,
    /// A column list, `OVERRIDING`, `VALUES` or `DEFAULT VALUES`.
    AfterName,
    Column,
    AfterColumn,
    AfterColumns,
    Overriding,
    OverridingValue,
    AfterOverriding,
    /// After `DEFAULT`, at its position.
    DefaultValues(usize),
    TupleOpen,
    /// Inside a tuple a reader before it owns, read past to its `)`.
    Owned,
    Value,
    /// After a `+` or `-` at this position.
    Sign(usize),
    /// After a word no constant is, at [`Parse::word`].
    WordValue,
    AfterValue,
    Uescape,
    AfterTuple,
    Conflict,
    ConflictDo,
    ConflictAction,
    AfterConflict,
    Done,
    Refused,
}

/// How a run of code ended.
enum Flow {
    Continue,
    /// The rest of the line is a comment, or a refused meta-command's
    /// arguments: no `;` on it ends the statement.
    LineDone,
    /// The statement's `;`, at this position.
    End(usize),
    /// Its out stopped the reader at a tuple ([`Tuples::stops`]).
    Stop,
}

/// What a statement's lines so far leave the grammar holding, every
/// position the caller's.
#[derive(Debug, Clone)]
struct Parse {
    /// Where the statement starts.
    start: usize,
    state: State,
    fields: Vec<Field>,
    pieces: Vec<Range<usize>>,
    columns: Vec<Range<usize>>,
    name: [Option<Range<usize>>; 2],
    word: Range<usize>,
    tuple_start: usize,
    /// The first tuple's field count.
    arity: Option<usize>,
    /// Just past `VALUES`, once read.
    head_end: Option<usize>,
    default_values: bool,
    /// The last field's `UESCAPE` has been read.
    uescaped: bool,
    open: Option<Open>,
    pending: Option<Pending>,
    refused: Option<Refusal>,
    /// Where its out stopped the line last read.
    stop: Option<Stop>,
    /// Parentheses open in the statement's code, psql's count (I96): a `)`
    /// with none open closes nothing. Not the grammar's state: a refused
    /// statement, its grammar given up, still ends at psql's `;`.
    depth: u32,
}

impl Parse {
    fn at(start: usize) -> Self {
        Self {
            start,
            state: State::Insert,
            fields: Vec::new(),
            pieces: Vec::new(),
            columns: Vec::new(),
            name: [None, None],
            word: 0..0,
            tuple_start: 0,
            arity: None,
            head_end: None,
            default_values: false,
            uescaped: false,
            open: None,
            pending: None,
            refused: None,
            stop: None,
            depth: 0,
        }
    }

    /// Between tuples, as at a tuple's `(`: no field read, no region open
    /// and no literal pending (`State::TupleOpen`).
    fn at_tuple(&mut self) {
        self.state = State::TupleOpen;
        self.depth = 0;
        self.fields.clear();
        self.pieces.clear();
        self.open = None;
        self.pending = None;
        self.uescaped = false;
    }

    /// A statement starting at `start`, the buffers kept.
    fn reset(&mut self, start: usize) {
        let (mut fields, mut pieces, mut columns) = (
            std::mem::take(&mut self.fields),
            std::mem::take(&mut self.pieces),
            std::mem::take(&mut self.columns),
        );
        fields.clear();
        pieces.clear();
        columns.clear();
        *self = Self { fields, pieces, columns, ..Self::at(start) };
    }
}

/// One line's reading: the grammar's state, and the slice holding the line
/// and every byte it may still read, whose first byte is at `base`.
struct Read<'s, 'r, T> {
    src: &'s [u8],
    base: usize,
    out: &'r mut T,
    standard_strings: bool,
    parse: &'r mut Parse,
}

impl<T> std::ops::Deref for Read<'_, '_, T> {
    type Target = Parse;

    fn deref(&self) -> &Parse {
        self.parse
    }
}

impl<T> std::ops::DerefMut for Read<'_, '_, T> {
    fn deref_mut(&mut self) -> &mut Parse {
        self.parse
    }
}

/// The bytes the grammar reads as an operator after a value.
const fn operator(b: u8) -> bool {
    matches!(
        b,
        b'+' | b'-'
            | b'*'
            | b'/'
            | b'%'
            | b'^'
            | b'<'
            | b'>'
            | b'='
            | b'~'
            | b'!'
            | b'@'
            | b'#'
            | b'&'
            | b'|'
            | b'`'
            | b'?'
    )
}

/// `scanner_isspace` from v17, which a `UESCAPE` character may not be; 13
/// through 16's lacks `\v`.
const fn sql_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

impl<'s, T: Tuples> Read<'s, '_, T> {
    /// The bytes at positions `range`.
    fn bytes(&self, range: Range<usize>) -> &'s [u8] {
        &self.src[range.start - self.base..range.end - self.base]
    }

    /// Read one line, at positions `start..end`, given its boundaries; the `;` ending
    /// the statement if the line holds it.
    fn line(&mut self, start: usize, end: usize, boundaries: &[Boundary]) -> Option<usize> {
        let mut i = start;
        for &boundary in boundaries {
            let flow = match boundary {
                Boundary::Literal { start: at, quote, prefix, continued } => {
                    let flow = self.code(i..start + at);
                    let kind = match prefix {
                        Prefix::None if self.standard_strings => Text::Standard,
                        Prefix::None | Prefix::Escape => Text::Escape,
                        Prefix::Bits => Text::Bits,
                        Prefix::Hex => Text::Hex,
                        Prefix::Unicode => Text::Unicode,
                    };
                    if !continued {
                        self.flush();
                    }
                    self.open = Some(Open::Literal {
                        start: start + at,
                        quote: start + quote,
                        kind,
                        continued,
                    });
                    flow
                }
                Boundary::Identifier(at) => {
                    let flow = self.code(i..start + at);
                    self.flush();
                    self.open = Some(Open::Identifier(start + at));
                    flow
                }
                Boundary::Comment(at) => {
                    let flow = self.code(i..start + at);
                    self.open = Some(Open::Comment);
                    flow
                }
                Boundary::Dollar { start: at, end: delimiter } => {
                    let flow = self.code(i..start + at);
                    self.flush();
                    self.open = Some(Open::Dollar { start: start + at, end: start + delimiter });
                    flow
                }
                Boundary::Close(close) => {
                    i = start + close;
                    self.close(i);
                    Flow::Continue
                }
            };
            match flow {
                Flow::Continue => {}
                Flow::End(semicolon) => return Some(semicolon),
                Flow::LineDone | Flow::Stop => return None,
            }
        }
        if self.open.is_some() {
            return None;
        }
        match self.code(i..end) {
            Flow::End(semicolon) => Some(semicolon),
            Flow::LineDone | Flow::Continue | Flow::Stop => None,
        }
    }

    /// The open region closed just before `end`.
    fn close(&mut self, end: usize) {
        match self.open.take() {
            Some(Open::Literal { start, quote, kind, continued }) => {
                let piece = quote + 1..end - 1;
                match &mut self.pending {
                    Some(pending) if continued => pending.end = end,
                    _ => {
                        self.pending = Some(Pending { start, end, kind, first: self.pieces.len() })
                    }
                }
                self.pieces.push(piece);
            }
            Some(Open::Identifier(start)) => self.token(Tok::Quoted(start..end)),
            Some(Open::Dollar { start, end: delimiter }) => {
                let first = self.pieces.len();
                self.pieces.push(delimiter..end - (delimiter - start));
                self.token(Tok::Literal {
                    span: start..end,
                    kind: Text::Dollar,
                    pieces: first..first + 1,
                });
            }
            Some(Open::Comment) | None => {}
        }
    }

    /// Cut a run of code, at positions `range`, into tokens.
    fn code(&mut self, range: Range<usize>) -> Flow {
        // Indexes into `src` here, each handed on as its position.
        let (src, base) = (self.src, self.base);
        let end = range.end - base;
        let mut k = range.start - base;
        while k < end {
            let b = src[k];
            match b {
                b' ' | b'\t' | b'\r' | 0x0b | 0x0c => k += 1,
                b'-' if k + 1 < end && src[k + 1] == b'-' => return Flow::LineDone,
                // A meta-command, or psql's `\;` or `\:`: nothing a server
                // reads. A `\;` sends a `;` that ends nothing, and the line's
                // `;` may follow it; a meta-command's arguments are the rest
                // of the line, as the lexer reads them.
                b'\\' => {
                    self.flush();
                    self.refuse(Construct::Syntax, base + k);
                    if k + 1 < end && matches!(src[k + 1], b';' | b':') {
                        k += 2;
                    } else {
                        return Flow::LineDone;
                    }
                }
                _ if ident_start(b) => {
                    let mut e = k + 1;
                    while e < end && ident_cont(src[e]) {
                        e += 1;
                    }
                    self.token(Tok::Word(base + k..base + e));
                    k = e;
                }
                b'0'..=b'9' => k = self.number(k, end),
                b'.' if k + 1 < end && src[k + 1].is_ascii_digit() => k = self.number(k, end),
                _ => {
                    self.token(Tok::Punct(b, base + k));
                    // A tuple's `)`, its out stopping the reader at its `(`,
                    // or past it.
                    if self.stop.is_some() {
                        return Flow::Stop;
                    }
                    match b {
                        b'(' => self.depth += 1,
                        b')' => self.depth = self.depth.saturating_sub(1),
                        b';' if self.depth == 0 => return Flow::End(base + k),
                        _ => {}
                    }
                    k += 1;
                }
            }
        }
        Flow::Continue
    }

    /// A number from `src[k..]`, `scan.l`'s `decinteger`, `numeric` and
    /// `real`: its end there, the token handed on, or the statement refused
    /// where the server's lexer would refuse it or this reader does not read
    /// it.
    fn number(&mut self, k: usize, end: usize) -> usize {
        let (src, base) = (self.src, self.base);
        let digits = |mut e: usize| {
            while e < end && (src[e].is_ascii_digit() || src[e] == b'_') {
                e += 1;
            }
            e
        };
        let mut e = digits(k);
        if e < end && src[e] == b'.' {
            e = digits(e + 1);
        }
        if e < end && matches!(src[e], b'e' | b'E') {
            let mut x = e + 1;
            if x < end && matches!(src[x], b'+' | b'-') {
                x += 1;
            }
            if x < end && src[x].is_ascii_digit() {
                e = digits(x);
            }
        }
        // `_` between two digits only, and no identifier running on: `1_`,
        // `0x1F` and `1abc` are refused (`integer_junk`), the non-decimal
        // integers PG16 reads among them: reading one means converting it to
        // decimal for its field, a conversion nothing here makes.
        let token = &src[k..e];
        let separated = token.iter().enumerate().all(|(j, &b)| {
            b != b'_'
                || (j > 0
                    && token[j - 1].is_ascii_digit()
                    && token.get(j + 1).is_some_and(u8::is_ascii_digit))
        });
        if !separated || (e < end && ident_cont(src[e])) {
            self.flush();
            self.refuse(Construct::Literal, base + k);
        } else {
            self.token(Tok::Number(base + k..base + e));
        }
        while e < end && ident_cont(src[e]) {
            e += 1;
        }
        e
    }

    /// The literal held for a continuation, handed on: it was not continued.
    fn flush(&mut self) {
        if let Some(pending) = self.pending.take() {
            self.accept(Tok::Literal {
                span: pending.start..pending.end,
                kind: pending.kind,
                pieces: pending.first..self.pieces.len(),
            });
        }
    }

    fn token(&mut self, tok: Tok) {
        self.flush();
        self.accept(tok);
    }

    fn refuse(&mut self, construct: Construct, at: usize) {
        self.refused.get_or_insert(Refusal { construct, at });
        self.state = State::Refused;
    }

    fn is(&self, range: &Range<usize>, keyword: &str) -> bool {
        self.bytes(range.clone()).eq_ignore_ascii_case(keyword.as_bytes())
    }

    /// A source other than `VALUES`, where one may start.
    fn select(&self, range: &Range<usize>) -> bool {
        ["select", "table", "with"].iter().any(|kw| self.is(range, kw))
    }

    fn field(&mut self, span: Range<usize>, value: Value) {
        self.fields.push(Field { span, value });
        self.uescaped = false;
        self.state = State::AfterValue;
    }

    /// Read one token against the grammar.
    fn accept(&mut self, tok: Tok) {
        use State as S;
        use Tok::{Literal, Number, Punct, Quoted, Word};
        let at = match &tok {
            Word(r) | Quoted(r) | Number(r) | Literal { span: r, .. } => r.start,
            Punct(_, at) => *at,
        };
        match (self.state.clone(), tok) {
            // Stopped at a tuple's `)`: the rest of the line is read again.
            _ if matches!(self.stop, Some(Stop::At(_))) => {}
            (S::Refused | S::Done, _) => {}
            (S::Insert, Word(r)) if self.is(&r, "insert") => self.state = S::Into,
            (S::Insert, Word(r)) if self.is(&r, "with") => self.refuse(Construct::With, at),
            (S::Into, Word(r)) if self.is(&r, "into") => self.state = S::Name,
            (S::Name, Word(r) | Quoted(r)) => {
                self.name[0] = Some(r);
                self.state = S::NameDot;
            }
            (S::NameDot, Punct(b'.', _)) => self.state = S::NamePart,
            (S::NameDot, tok) => {
                self.state = S::AfterName;
                self.accept(tok);
            }
            (S::NamePart, Word(r) | Quoted(r)) => {
                self.name[1] = Some(r);
                self.state = S::AfterName;
            }
            (S::AfterName, Punct(b'(', _)) => self.state = S::Column,
            (S::AfterName, Word(r)) if self.is(&r, "default") => self.state = S::DefaultValues(at),
            (S::AfterName | S::AfterColumns, Word(r)) if self.is(&r, "overriding") => {
                self.state = S::Overriding;
            }
            (S::AfterName | S::AfterColumns | S::AfterOverriding, Word(r)) => {
                if self.is(&r, "values") {
                    self.head_end = Some(r.end);
                    self.header(at);
                    if self.state != S::Refused {
                        self.state = S::TupleOpen;
                    }
                } else if self.select(&r) {
                    self.refuse(Construct::Select, at);
                } else {
                    self.refuse(Construct::Syntax, at);
                }
            }
            (S::Column, Word(r) | Quoted(r)) => {
                self.columns.push(r);
                self.state = S::AfterColumn;
            }
            (S::AfterColumn, Punct(b',', _)) => self.state = S::Column,
            (S::AfterColumn, Punct(b')', _)) => self.state = S::AfterColumns,
            (S::Overriding, Word(r)) if self.is(&r, "system") => self.state = S::OverridingValue,
            (S::Overriding, Word(r)) if self.is(&r, "user") => {
                self.refuse(Construct::OverridingUserValue, at);
            }
            (S::OverridingValue, Word(r)) if self.is(&r, "value") => {
                self.state = S::AfterOverriding;
            }
            (S::DefaultValues(default), Word(r)) if self.is(&r, "values") => {
                self.header(at);
                if self.state != S::Refused {
                    self.default_values = true;
                    self.emit(default, r.end);
                }
            }
            (S::Owned, Punct(b')', _)) => self.state = S::AfterTuple,
            (S::Owned, _) => {}
            (S::TupleOpen, Punct(b'(', at)) => {
                self.tuple_start = at;
                self.state = S::Value;
            }
            (S::Value, Word(r)) => {
                if self.is(&r, "null") {
                    self.field(r, Value::Null);
                } else if self.is(&r, "default") {
                    self.field(r, Value::Default);
                } else if self.is(&r, "true") {
                    self.field(r, Value::Bool(true));
                } else if self.is(&r, "false") {
                    self.field(r, Value::Bool(false));
                } else if self.is(&r, "cast") {
                    self.refuse(Construct::Cast, at);
                } else if self.is(&r, "array") || self.is(&r, "row") {
                    self.refuse(Construct::Expression, at);
                } else {
                    self.word = r;
                    self.state = S::WordValue;
                }
            }
            (S::Value, Number(r)) => self.field(r, Value::Number),
            (S::Value, Literal { kind: Text::Unicode, .. }) if !self.standard_strings => {
                // `scan.l`: "unsafe use of string constant with Unicode escapes".
                self.refuse(Construct::Literal, at);
            }
            (S::Value, Literal { span, kind, pieces }) => {
                self.field(span, Value::Text { kind, pieces, escape: b'\\' });
            }
            (S::Value, Punct(b'-' | b'+', at)) => self.state = S::Sign(at),
            (S::Value, Quoted(_) | Punct(b'(', _)) => self.refuse(Construct::Expression, at),
            (S::Sign(sign), Number(r)) if r.start == sign + 1 => {
                self.field(sign..r.end, Value::Number)
            }
            (S::Sign(sign), _) => self.refuse(Construct::Operator, sign),
            (S::WordValue, tok) => {
                let construct = match tok {
                    Punct(b'(', _) => Construct::FunctionCall,
                    Literal { .. } => Construct::Cast,
                    _ => Construct::Expression,
                };
                self.refuse(construct, self.word.start);
            }
            (S::AfterValue, Punct(b',', _)) => self.state = S::Value,
            (S::AfterValue, Punct(b')', at)) => self.emit(self.tuple_start, at + 1),
            (S::AfterValue, Punct(b':', _)) => self.refuse(Construct::Cast, at),
            (S::AfterValue, Punct(b'[', _)) => self.refuse(Construct::Expression, at),
            (S::AfterValue, Punct(b, _)) if operator(b) => self.refuse(Construct::Operator, at),
            (S::AfterValue, Word(r)) if self.is(&r, "uescape") && self.unescaped_unicode() => {
                self.state = S::Uescape;
            }
            (S::AfterValue, Word(r)) if self.is(&r, "collate") => {
                self.refuse(Construct::Expression, at);
            }
            // `AND`, `IS`, `LIKE` and every other keyword operator.
            (S::AfterValue, Word(_)) => self.refuse(Construct::Operator, at),
            (S::Uescape, Literal { kind: Text::Standard, pieces, .. }) => {
                match self.uescape(&pieces) {
                    Some(escape) => {
                        if let Some(Field { value: Value::Text { escape: e, .. }, .. }) =
                            self.fields.last_mut()
                        {
                            *e = escape;
                        }
                        self.uescaped = true;
                        self.state = S::AfterValue;
                    }
                    None => self.refuse(Construct::Literal, at),
                }
            }
            (S::AfterTuple, Punct(b',', _)) if !self.default_values => self.state = S::TupleOpen,
            (S::AfterTuple | S::AfterConflict, Punct(b';', _)) => self.state = S::Done,
            (S::AfterTuple, Word(r)) if self.is(&r, "on") => self.state = S::Conflict,
            (S::AfterTuple | S::AfterConflict, Word(r)) if self.is(&r, "returning") => {
                self.refuse(Construct::Returning, at);
            }
            (S::AfterTuple, Word(r))
                if ["order", "limit", "offset", "fetch", "union", "intersect", "except"]
                    .iter()
                    .any(|kw| self.is(&r, kw)) =>
            {
                self.refuse(Construct::Select, at);
            }
            (S::Conflict, Word(r)) if self.is(&r, "conflict") => self.state = S::ConflictDo,
            (S::ConflictDo, Word(r)) if self.is(&r, "do") => self.state = S::ConflictAction,
            // A conflict target, `(…)` or `ON CONSTRAINT`.
            (S::ConflictDo, Punct(b'(', _)) => self.refuse(Construct::OnConflict, at),
            (S::ConflictDo, Word(r)) if self.is(&r, "on") => self.refuse(Construct::OnConflict, at),
            (S::ConflictAction, Word(r)) if self.is(&r, "nothing") => self.state = S::AfterConflict,
            (S::ConflictAction, Word(r)) if self.is(&r, "update") => {
                self.refuse(Construct::OnConflict, at);
            }
            _ => self.refuse(Construct::Syntax, at),
        }
    }

    /// The last field is a `U&''` string no `UESCAPE` has followed yet.
    fn unescaped_unicode(&self) -> bool {
        !self.uescaped
            && matches!(
                self.fields.last(),
                Some(Field { value: Value::Text { kind: Text::Unicode, .. }, .. })
            )
    }

    /// `UESCAPE`'s character, where the server takes it (`check_uescapechar`):
    /// one byte, no hex digit, `+`, quote or space.
    fn uescape(&self, pieces: &Range<usize>) -> Option<u8> {
        let [piece] = &self.pieces[pieces.clone()] else { return None };
        match self.bytes(piece.clone()) {
            &[b] if !b.is_ascii_hexdigit()
                && !matches!(b, b'+' | b'\'' | b'"')
                && !sql_space(b) =>
            {
                Some(b)
            }
            _ => None,
        }
    }

    /// The header, at `VALUES` or `DEFAULT VALUES`.
    fn header(&mut self, at: usize) {
        let ident = |r: &Range<usize>| Cursor::new(self.bytes(r.clone())).parse_ident();
        let (schema, table) = match &self.name {
            [Some(table), None] => (Some(None), ident(table)),
            [Some(schema), Some(table)] => (ident(schema).map(Some), ident(table)),
            _ => (None, None),
        };
        let columns: Option<Vec<String>> = self.columns.iter().map(ident).collect();
        match (schema, table, columns) {
            (Some(schema), Some(table), Some(columns)) => {
                self.out.header(&Header { schema, table, columns });
            }
            _ => self.refuse(Construct::Syntax, at),
        }
    }

    /// A tuple closed: held to the statement's arity and handed on.
    fn emit(&mut self, start: usize, end: usize) {
        let n = self.fields.len();
        let expected = if self.columns.is_empty() { self.arity } else { Some(self.columns.len()) };
        if expected.is_some_and(|e| e != n) || (n == 0 && !self.default_values) {
            self.refuse(Construct::Syntax, start);
            return;
        }
        self.arity = Some(n);
        let parse = &*self.parse;
        let (fields, pieces) = (&parse.fields[..], &parse.pieces[..]);
        let tuple = Tuple { start, end, fields, pieces, src: self.src, base: self.base };
        if !self.default_values && self.out.stops(&tuple) {
            // Read no further: the reader stands at its `(` once the line
            // returns (`Parse::at_tuple`).
            self.stop = Some(Stop::At(start));
            return;
        }
        self.out.tuple(&tuple);
        // Read no further past it, standing between tuples.
        if self.out.ends(&tuple) {
            self.stop = Some(Stop::Past);
        }
        self.fields.clear();
        self.pieces.clear();
        self.state = State::AfterTuple;
    }
}
