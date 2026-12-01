//! The SQL lexer for everything outside a `COPY` block: which bytes of a line
//! are code, and which are inside a string, a quoted identifier, a comment or
//! a dollar-quoted body, carried from one line to the next.
//!
//! A plain-format dump is a psql script, so the rules are psql's
//! (`src/fe_utils/psqlscan.l`, which copies `scan.l`'s token rules and adds
//! meta-commands), as far as they decide where a quoted region begins and
//! ends: standard, `E''`, `U&''` and bit-string literals, a literal continued
//! across a newline, `"…"` identifiers, `--` and nested `/* */` comments,
//! `$tag$` bodies, an identifier that holds a `$`, and a backslash
//! meta-command running to the end of its line. A plain literal's backslash
//! escapes under `standard_conforming_strings = off`, which the dump states
//! itself (`docs/design/postgres-invariants.md`, I50). What it does not
//! model, no region boundary depends on: psql variables (`:name`, `:'name'`),
//! which `pg_dump` never writes, and what an escape *means*. Departures that
//! move a boundary are on text `pg_dump` never writes either: a `$` opening no
//! tag takes the identifier after it, so `$e'…'` opens a plain literal where
//! psql gives the `e` back and reads an escape string; a CR inside a line is
//! no newline here (`KD103`); any space before a continued literal's newline
//! is taken, where psql's is horizontal (and lacks `\v` before v17); an
//! identifier run beginning with a digit (`1a$$`) lets `$$` open a body; and
//! a meta-command's arguments run to the line's end past a `\\`.
//!
//! [`crate::scan::Scanner`] lexes every line outside a block and the
//! large-object region, so a `$$`
//! inside any of these opens no body (`docs/design/decisions.md`, "D23"),
//! through the `crate::insert::StatementScan` that finds where each statement
//! ends, so a statement's end agrees with the scanner's regions.
//! [`crate::insert`]'s reader reads an `INSERT`'s values off the
//! [`Boundary`]s [`Lexer::line_observed`] reports, so a value is a region
//! the scanner sees too.
//!
//! **Line at a time.** Every caller holds whole lines, and nothing in a
//! region boundary straddles a newline but the regions themselves, which is
//! what [`Lexer`] carries: a `''`, a `--`, a `/*` or a `$tag$` is always
//! inside one line. So a piece of an `INSERT` run cut at a line's start is
//! entered in one of three states ([`Entry`]).

/// Which kind of quoted literal is open, by what ends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Quote {
    /// `'…'` with `''` as the only escape: a standard string under
    /// `standard_conforming_strings = on`, and `U&'…'` always.
    Plain,
    /// `'…'` in which a backslash escapes the next byte: `E'…'` always, and
    /// a standard string under `standard_conforming_strings = off`.
    Escape,
    /// `B'…'` and `X'…'`, which have no escape at all.
    Bits,
}

/// Where the lexer stands between two bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Region {
    /// Between tokens, or inside an unquoted one.
    Code,
    Quoted(Quote),
    /// A `"…"` identifier, `U&"…"` included.
    Identifier,
    /// A `/* */` comment, at this nesting depth.
    Comment(u32),
    /// A dollar-quoted body, closed by exactly this delimiter, both `$`s
    /// included.
    Dollar(Box<[u8]>),
}

/// What a literal's prefix makes it, read off the bytes before its `'`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Prefix {
    /// None: a standard string, read by [`Quote::Plain`] or [`Quote::Escape`]
    /// as `standard_conforming_strings` says.
    None,
    /// `E'…'`.
    Escape,
    /// `B'…'`.
    Bits,
    /// `X'…'`.
    Hex,
    /// `U&'…'`.
    Unicode,
}

/// Where a region opens or closes inside a line, each offset into the line —
/// what a caller reading what the regions hold is told, beside the code runs
/// every caller is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Boundary {
    /// A literal opens: its prefix from `start`, its `'` at `quote`.
    /// `continued` where it continues the literal before it across a newline
    /// (`scan.l`'s `quotecontinue`), being then of that one's kind and
    /// unprefixed.
    Literal { start: usize, quote: usize, prefix: Prefix, continued: bool },
    /// A `"…"` identifier opens at its `"`.
    Identifier(usize),
    /// A `/* */` comment opens at its `/`; its nested comments open nothing.
    Comment(usize),
    /// A dollar-quoted body opens, its delimiter at `start..end`.
    Dollar { start: usize, end: usize },
    /// The open region closes, `end` just past what closes it.
    Close(usize),
}

/// What is told of a line's [`Boundary`]s.
pub(crate) trait Boundaries {
    fn boundary(&mut self, boundary: Boundary);
}

/// Nothing is: the scanner, which wants the regions' extents alone.
impl Boundaries for () {
    #[inline]
    fn boundary(&mut self, _: Boundary) {}
}

impl Boundaries for Vec<Boundary> {
    fn boundary(&mut self, boundary: Boundary) {
        self.push(boundary);
    }
}

/// What lexing one line found, beyond where it left the [`Lexer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LineLex {
    /// The line began inside a dollar-quoted body, or opened one.
    pub dollar: bool,
    /// The line ends in a `--` comment, which the newline closes.
    pub line_comment: bool,
}

/// The lexer's state across lines. See the module docs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lexer {
    region: Region,
    /// `standard_conforming_strings`, `on` until the dump says otherwise.
    standard_strings: bool,
    /// A literal just closed with nothing since but whitespace and `--`
    /// comments, so a `'` after a newline continues it as the same kind
    /// (`scan.l`'s `quotecontinue`); `.1` is whether a newline has passed.
    continuation: Option<(Quote, bool)>,
}

impl Default for Lexer {
    fn default() -> Self {
        Self::new()
    }
}

/// The bytes that can end a run of code: they open a region, or start a
/// token that might.
const STOP: [bool; 256] = {
    let mut table = [false; 256];
    let mut i = 0;
    let stops = b"'\"-/$\\";
    while i < stops.len() {
        table[stops[i] as usize] = true;
        i += 1;
    }
    table
};

/// **A state a line's start inside an `INSERT` run can be in**, which a piece
/// of the run cut there is entered in (`crate::scan::RunEntry`;
/// `docs/design/roadmap-P8-inserts.md`, "A run is held to the device-bound
/// target"): between tokens, inside a plain literal, or inside an escape
/// literal. A backslash ending a line inside an escape literal escapes its
/// newline and ends the line (`Lexer::line_observed`), so a line's start is
/// never mid-escape and needs no state of its own. A line starting anywhere
/// else — inside a quoted identifier, a bit string, a `/* */` comment or a
/// dollar-quoted body, or after a literal a newline may continue — is
/// outside the set, which a `pg_dump` run reaches only where a name it quotes
/// holds an LF (`fmtId`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    /// Between tokens, no literal before it a newline may continue.
    Code,
    /// Inside a literal `''` alone escapes in (`Quote::Plain`).
    Plain,
    /// Inside a literal a backslash escapes in (`Quote::Escape`).
    Escape,
}

impl Entry {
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

/// `scan.l`'s `ident_start`, which is also `dolq_start`.
pub(crate) const fn ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}

/// `scan.l`'s `dolq_cont`: an identifier byte other than `$`.
const fn dolq_cont(b: u8) -> bool {
    ident_start(b) || b.is_ascii_digit()
}

/// `scan.l`'s `ident_cont`, which [`strip_kw`] and the DDL grammar's word
/// boundaries read too.
pub(crate) const fn ident_cont(b: u8) -> bool {
    dolq_cont(b) || b == b'$'
}

/// `scan.l`'s `space`, less the newline a line never holds.
pub(crate) const fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | 0x0b | 0x0c)
}

impl Lexer {
    pub const fn new() -> Self {
        Self { region: Region::Code, standard_strings: true, continuation: None }
    }

    /// A lexer at the start of a statement, under the dump's setting.
    pub const fn with_standard_strings(standard_strings: bool) -> Self {
        Self { region: Region::Code, standard_strings, continuation: None }
    }

    pub fn region(&self) -> &Region {
        &self.region
    }

    pub fn standard_strings(&self) -> bool {
        self.standard_strings
    }

    /// A `SET standard_conforming_strings` took effect.
    pub fn set_standard_strings(&mut self, on: bool) {
        self.standard_strings = on;
    }

    /// Lex one line, its newline stripped. `code` is handed every run of
    /// bytes outside a quoted region but the stops the lexer steps over — a
    /// lone `-` or `/`, a `$` token or an identifier's `$`, a `\;` or `\:`,
    /// and a meta-command from its backslash on — with its offset into the
    /// line, which is what a caller counting parentheses and finding a
    /// statement's `;` wants, neither ever being a stop, though not
    /// necessarily as one maximal run; `found` is told where each region
    /// opens and closes in it.
    pub fn line_observed(
        &mut self,
        line: &[u8],
        mut code: impl FnMut(&[u8], usize),
        found: &mut impl Boundaries,
    ) -> LineLex {
        let mut dollar = matches!(self.region, Region::Dollar(_));
        if let Some((_, newline)) = &mut self.continuation {
            *newline = true;
        }
        // Where the current run of code began: a byte before it belongs to a
        // region already closed, never to a token this one continues.
        let mut boundary = 0;
        let mut i = 0;
        while i < line.len() {
            match &mut self.region {
                Region::Code => {
                    let stop = line[i..]
                        .iter()
                        .position(|&b| STOP[b as usize])
                        .map_or(line.len(), |k| i + k);
                    if stop > i {
                        let run = &line[i..stop];
                        code(run, i);
                        if self.continuation.is_some() && run.iter().any(|&b| !is_space(b)) {
                            self.continuation = None;
                        }
                    }
                    if stop == line.len() {
                        break;
                    }
                    match line[stop] {
                        b'\'' => {
                            let (quote, prefix, start, continued) = match self.continuation.take() {
                                Some((quote, true)) => (quote, Prefix::None, stop, true),
                                _ => {
                                    let (quote, prefix, start) =
                                        self.quote_at(line, boundary, stop);
                                    (quote, prefix, start, false)
                                }
                            };
                            found.boundary(Boundary::Literal {
                                start,
                                quote: stop,
                                prefix,
                                continued,
                            });
                            self.region = Region::Quoted(quote);
                            i = stop + 1;
                        }
                        b'"' => {
                            self.continuation = None;
                            found.boundary(Boundary::Identifier(stop));
                            self.region = Region::Identifier;
                            i = stop + 1;
                        }
                        b'-' if line.get(stop + 1) == Some(&b'-') => {
                            // deficiency: KD103 — psql's `newline` is `[\n\r]`,
                            // so a CR inside the line ends this comment, the
                            // code after it running as a statement, and counts
                            // as the newline a literal's continuation needs
                            // (`quotecontinue`); here only the line's end does.
                            // `pg_dump` writes no CR outside a literal (I90).
                            return LineLex { dollar, line_comment: true };
                        }
                        b'/' if line.get(stop + 1) == Some(&b'*') => {
                            self.continuation = None;
                            found.boundary(Boundary::Comment(stop));
                            self.region = Region::Comment(1);
                            i = stop + 2;
                        }
                        b'\\' => {
                            self.continuation = None;
                            // psql: `\;` and `\:` are the character itself;
                            // any other backslash starts a meta-command, whose
                            // arguments are the rest of the line.
                            match line.get(stop + 1) {
                                Some(b';' | b':') => i = stop + 2,
                                _ => break,
                            }
                        }
                        b'$' => {
                            self.continuation = None;
                            match dollar_token(line, boundary, stop) {
                                DollarToken::Continues => i = stop + 1,
                                DollarToken::Other(end) => {
                                    i = end;
                                    boundary = end;
                                }
                                DollarToken::Delimiter(end) => {
                                    found.boundary(Boundary::Dollar { start: stop, end });
                                    self.region = Region::Dollar(line[stop..end].into());
                                    dollar = true;
                                    i = end;
                                }
                            }
                        }
                        // A lone `-` or `/`, an operator.
                        _ => {
                            self.continuation = None;
                            i = stop + 1;
                        }
                    }
                }
                Region::Quoted(quote) => {
                    let quote = *quote;
                    let next = match quote {
                        Quote::Escape => memchr::memchr2(b'\'', b'\\', &line[i..]),
                        Quote::Plain | Quote::Bits => memchr::memchr(b'\'', &line[i..]),
                    };
                    let Some(k) = next else { break };
                    let p = i + k;
                    if line[p] == b'\\' {
                        // Escapes the next byte, or the newline itself.
                        i = p + 2;
                    } else if quote != Quote::Bits && line.get(p + 1) == Some(&b'\'') {
                        i = p + 2;
                    } else {
                        self.region = Region::Code;
                        self.continuation = Some((quote, false));
                        i = p + 1;
                        boundary = i;
                        found.boundary(Boundary::Close(i));
                    }
                }
                Region::Identifier => {
                    let Some(k) = memchr::memchr(b'"', &line[i..]) else { break };
                    let p = i + k;
                    if line.get(p + 1) == Some(&b'"') {
                        i = p + 2;
                    } else {
                        self.region = Region::Code;
                        i = p + 1;
                        boundary = i;
                        found.boundary(Boundary::Close(i));
                    }
                }
                Region::Comment(depth) => {
                    let Some(k) = memchr::memchr2(b'/', b'*', &line[i..]) else { break };
                    let p = i + k;
                    match (line[p], line.get(p + 1)) {
                        (b'/', Some(b'*')) => {
                            *depth += 1;
                            i = p + 2;
                        }
                        (b'*', Some(b'/')) => {
                            *depth -= 1;
                            i = p + 2;
                            if *depth == 0 {
                                self.region = Region::Code;
                                boundary = i;
                                found.boundary(Boundary::Close(i));
                            }
                        }
                        _ => i = p + 1,
                    }
                }
                Region::Dollar(tag) => {
                    let Some(k) = memchr::memmem::find(&line[i..], tag) else { break };
                    i += k + tag.len();
                    self.region = Region::Code;
                    boundary = i;
                    found.boundary(Boundary::Close(i));
                }
            }
        }
        LineLex { dollar, line_comment: false }
    }

    /// The kind of literal a `'` at `at` opens, read off the prefix before
    /// it — `E`, `B`, `X` or `U&` when that prefix starts its token — and
    /// where its prefix starts.
    fn quote_at(&self, line: &[u8], boundary: usize, at: usize) -> (Quote, Prefix, usize) {
        // Whether `line[k]` is a byte of the token running into the quote.
        let token = |k: Option<usize>| k.is_some_and(|k| k >= boundary && ident_cont(line[k]));
        let before = |n: usize| at.checked_sub(n).filter(|&k| k >= boundary);
        match before(1).map(|k| line[k]) {
            Some(b'e' | b'E') if !token(at.checked_sub(2)) => {
                (Quote::Escape, Prefix::Escape, at - 1)
            }
            Some(b'b' | b'B') if !token(at.checked_sub(2)) => (Quote::Bits, Prefix::Bits, at - 1),
            Some(b'x' | b'X') if !token(at.checked_sub(2)) => (Quote::Bits, Prefix::Hex, at - 1),
            Some(b'&')
                if before(2).is_some_and(|k| matches!(line[k], b'u' | b'U'))
                    && !token(at.checked_sub(3)) =>
            {
                (Quote::Plain, Prefix::Unicode, at - 2)
            }
            _ if self.standard_strings => (Quote::Plain, Prefix::None, at),
            _ => (Quote::Escape, Prefix::None, at),
        }
    }
}

/// What a `$` in code is.
enum DollarToken {
    /// A byte of the identifier before it (`ident_cont` holds `$`).
    Continues,
    /// A parameter (`$1`), or a `$` that opens nothing; the token ends here.
    Other(usize),
    /// A `$tag$` delimiter, ending here.
    Delimiter(usize),
}

fn dollar_token(line: &[u8], boundary: usize, at: usize) -> DollarToken {
    // Inside an identifier only where the run of identifier bytes before it
    // starts as one does, rather than as a number.
    let mut start = at;
    while start > boundary && ident_cont(line[start - 1]) {
        start -= 1;
    }
    if start < at && ident_start(line[start]) {
        return DollarToken::Continues;
    }
    let mut end = at + 1;
    match line.get(end) {
        Some(b'$') => DollarToken::Delimiter(end + 1),
        Some(&b) if ident_start(b) => {
            while line.get(end).is_some_and(|&b| dolq_cont(b)) {
                end += 1;
            }
            if line.get(end) == Some(&b'$') {
                DollarToken::Delimiter(end + 1)
            } else {
                DollarToken::Other(end)
            }
        }
        _ => {
            while line.get(end).is_some_and(u8::is_ascii_digit) {
                end += 1;
            }
            DollarToken::Other(end)
        }
    }
}

/// `SET standard_conforming_strings = on|off;`, the line `pg_dump` and
/// `pg_dumpall` write to state the literal syntax that follows (I50), as
/// `on`. Keywords in any case, `=` or `TO`, the value bare or quoted; any
/// other line is `None`.
pub(crate) fn standard_conforming_strings(line: &[u8]) -> Option<bool> {
    let line = std::str::from_utf8(line).ok()?.trim();
    let rest = strip_kw(line, "SET")?;
    let rest = strip_kw(rest, "standard_conforming_strings")?;
    let rest = rest
        .strip_prefix('=')
        .or_else(|| strip_kw(rest, "TO").map(|r| r.trim_start()))?
        .trim_start();
    let value = rest.strip_suffix(';')?.trim_end();
    let value = value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')).unwrap_or(value);
    match value.to_ascii_lowercase().as_str() {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

/// Whether `line` opens with `--` once its leading whitespace is trimmed as
/// `str::trim_start` trims its lossy conversion: the line
/// [`crate::map::Builder`] closes a statement in flight at, where it begins
/// between tokens.
pub(crate) fn opens_with_line_comment(line: &[u8]) -> bool {
    let start = line.iter().position(|&b| !matches!(b, b'\t'..=b'\r' | b' '));
    match start.map(|k| &line[k..]) {
        Some(rest @ [first, ..]) if first.is_ascii() => rest.starts_with(b"--"),
        Some(rest) => String::from_utf8_lossy(rest).trim_start().starts_with("--"),
        None => false,
    }
}

/// Case-insensitively strip a leading keyword ending at a word boundary,
/// returning the (whitespace stripped) remainder: the byte after it may not
/// continue an identifier ([`ident_cont`]), so `CREATE TABLE` is no prefix of
/// `CREATE TABLESPACE`. Read by the `standard_conforming_strings` setting
/// above and throughout the DDL grammar.
pub(crate) fn strip_kw<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
    let bytes = s.as_bytes();
    if bytes.len() < kw.len()
        || !bytes[..kw.len()].eq_ignore_ascii_case(kw.as_bytes())
        || bytes.get(kw.len()).is_some_and(|&b| ident_cont(b))
    {
        return None;
    }
    Some(s[kw.len()..].trim_start())
}

#[cfg(test)]
mod tests;
