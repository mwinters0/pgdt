//! Reading one `INSERT` statement off a slice: each line lexed for its
//! regions' [`Boundary`]s, the code between them cut into tokens, and the
//! tokens read against the statement's grammar.

use std::ops::Range;

use pgdt_core::internal::Cursor;

use super::{Construct, Field, Header, Refusal, Text, Tuple, Value};
use crate::lex::{Boundary, Lexer, Prefix, ident_cont, ident_start};

/// What a statement's reader hands on as it reads.
pub(crate) trait Tuples {
    /// The statement's header, once its `VALUES` or `DEFAULT VALUES` is read.
    fn header(&mut self, header: &Header);
    /// A tuple, once its `)` is read. A tuple handed on may still belong to
    /// a statement refused later, its `;` deciding.
    fn tuple(&mut self, tuple: &Tuple<'_>);
}

/// Where a statement ended, and whether it was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Statement {
    /// The offset of the `;` ending it: the first outside every region and
    /// every parenthesis, psql's rule (I96). `None` where the slice ended
    /// first.
    pub semicolon: Option<usize>,
    /// Just past its `;`, or the slice's end.
    pub end: usize,
    /// What made it unreadable, at the first token that did.
    pub refused: Option<Refusal>,
}

/// Reads `INSERT` statements under one `standard_conforming_strings`
/// setting (I50), its buffers reused from one statement to the next.
#[derive(Debug, Default)]
pub(crate) struct InsertReader {
    standard_strings: bool,
    boundaries: Vec<Boundary>,
    fields: Vec<Field>,
    pieces: Vec<Range<usize>>,
    columns: Vec<Range<usize>>,
}

impl InsertReader {
    pub(crate) fn new(standard_strings: bool) -> Self {
        Self { standard_strings, ..Self::default() }
    }

    /// Read the statement starting at `src[at..]`, whitespace and comments
    /// ahead of it included, handing `out` its header and each tuple as it
    /// closes, and say where it ended. A refused statement is still read to
    /// its `;`, so the caller knows where the next one starts.
    pub(crate) fn statement(&mut self, src: &[u8], at: usize, out: &mut impl Tuples) -> Statement {
        let mut lexer = Lexer::with_standard_strings(self.standard_strings);
        self.fields.clear();
        self.pieces.clear();
        self.columns.clear();
        let mut parse = Parse {
            src,
            out,
            standard_strings: self.standard_strings,
            fields: &mut self.fields,
            pieces: &mut self.pieces,
            columns: &mut self.columns,
            state: State::Insert,
            name: [None, None],
            word: 0..0,
            tuple_start: 0,
            arity: None,
            default_values: false,
            uescaped: false,
            depth: 0,
            open: None,
            pending: None,
            refused: None,
        };
        let mut start = at;
        loop {
            let end = memchr::memchr(b'\n', &src[start..]).map_or(src.len(), |k| start + k);
            self.boundaries.clear();
            lexer.line_boundaries(&src[start..end], &mut self.boundaries);
            if let Some(semicolon) = parse.line(start, end, &self.boundaries) {
                return Statement {
                    semicolon: Some(semicolon),
                    end: semicolon + 1,
                    refused: parse.refused,
                };
            }
            if end == src.len() {
                return Statement { semicolon: None, end, refused: parse.refused };
            }
            start = end + 1;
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
    /// Any other byte of code, at its offset.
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
    /// After `DEFAULT`, at its offset.
    DefaultValues(usize),
    TupleOpen,
    Value,
    /// After a `+` or `-` at this offset.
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
    /// The rest of the line is a comment, or past a refusal's meta-command.
    LineDone,
    /// The statement's `;`, at this offset.
    End(usize),
}

struct Parse<'s, 'r, T> {
    src: &'s [u8],
    out: &'r mut T,
    standard_strings: bool,
    fields: &'r mut Vec<Field>,
    pieces: &'r mut Vec<Range<usize>>,
    columns: &'r mut Vec<Range<usize>>,
    state: State,
    name: [Option<Range<usize>>; 2],
    word: Range<usize>,
    tuple_start: usize,
    /// The first tuple's field count.
    arity: Option<usize>,
    default_values: bool,
    /// The last field's `UESCAPE` has been read.
    uescaped: bool,
    /// Parentheses open in code, which a `;` must close to end the statement.
    depth: i32,
    open: Option<Open>,
    pending: Option<Pending>,
    refused: Option<Refusal>,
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

/// `scanner_isspace`, which a `UESCAPE` character may not be.
const fn sql_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

impl<T: Tuples> Parse<'_, '_, T> {
    /// Read one line, `src[start..end]`, given its boundaries; the `;` ending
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
                Flow::LineDone => return None,
                Flow::End(semicolon) => return Some(semicolon),
            }
        }
        if self.open.is_some() {
            return None;
        }
        match self.code(i..end) {
            Flow::End(semicolon) => Some(semicolon),
            Flow::Continue | Flow::LineDone => None,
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

    /// Cut a run of code into tokens.
    fn code(&mut self, range: Range<usize>) -> Flow {
        let src = self.src;
        let end = range.end;
        let mut k = range.start;
        while k < end {
            let b = src[k];
            match b {
                b' ' | b'\t' | b'\r' | 0x0b | 0x0c => k += 1,
                b'-' if k + 1 < end && src[k + 1] == b'-' => return Flow::LineDone,
                // A meta-command, or psql's `\;`: nothing a server reads.
                b'\\' => {
                    self.flush();
                    self.refuse(Construct::Syntax, k);
                    return Flow::LineDone;
                }
                _ if ident_start(b) => {
                    let mut e = k + 1;
                    while e < end && ident_cont(src[e]) {
                        e += 1;
                    }
                    self.token(Tok::Word(k..e));
                    k = e;
                }
                b'0'..=b'9' => k = self.number(k, end),
                b'.' if k + 1 < end && src[k + 1].is_ascii_digit() => k = self.number(k, end),
                _ => {
                    match b {
                        b'(' => self.depth += 1,
                        b')' => self.depth -= 1,
                        b';' if self.depth <= 0 => {
                            self.token(Tok::Punct(b, k));
                            return Flow::End(k);
                        }
                        _ => {}
                    }
                    self.token(Tok::Punct(b, k));
                    k += 1;
                }
            }
        }
        Flow::Continue
    }

    /// A number from `k`, `scan.l`'s `decinteger`, `numeric` and `real`:
    /// its end, the token handed on, or the statement refused where the
    /// server's lexer would refuse it or this reader does not read it.
    fn number(&mut self, k: usize, end: usize) -> usize {
        let src = self.src;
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
        // integers PG16 reads among them.
        let token = &src[k..e];
        let separated = token.iter().enumerate().all(|(j, &b)| {
            b != b'_'
                || (j > 0
                    && token[j - 1].is_ascii_digit()
                    && token.get(j + 1).is_some_and(u8::is_ascii_digit))
        });
        if !separated || (e < end && ident_cont(src[e])) {
            self.flush();
            self.refuse(Construct::Literal, k);
        } else {
            self.token(Tok::Number(k..e));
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
        self.src[range.clone()].eq_ignore_ascii_case(keyword.as_bytes())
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
        match self.src[piece.clone()] {
            [b] if !b.is_ascii_hexdigit() && !matches!(b, b'+' | b'\'' | b'"') && !sql_space(b) => {
                Some(b)
            }
            _ => None,
        }
    }

    /// The header, at `VALUES` or `DEFAULT VALUES`.
    fn header(&mut self, at: usize) {
        let ident = |r: &Range<usize>| Cursor::new(&self.src[r.clone()]).parse_ident();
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
        self.out.tuple(&Tuple { start, end, fields: &self.fields[..], pieces: &self.pieces[..] });
        self.fields.clear();
        self.pieces.clear();
        self.state = State::AfterTuple;
    }
}
