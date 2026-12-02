//! A tuple written as one `COPY`-text row: each constant's value as the
//! server's lexer reads it (`scan.l`, and `str_udeescape` for `U&''`), then
//! escaped as `COPY TO` escapes a field (I15).

use pgdt_core::internal::{BareNumber, BitString, hex_val};

use super::number::{Assigned, assign};
use super::{Construct, Refusal, RowOut, Text, Tuple, Value};

/// Append the fields of `tuple` that `columns` names, each by its position
/// and its column's class, to `out` as one `COPY`-text row in that order:
/// tab-separated, no newline, each bare number assigned as its class says. A
/// kept `DEFAULT`, a literal the server's lexer refuses or this build does
/// not read, and a bare number whose value is the restoring server's, refuse
/// the row at the field's offset, `out` then holding part of it. An escape
/// string's `\v` refuses it as [`Construct::VerticalTab`] at its field's
/// offset, but only once every field after it is read, so a construct
/// refusing the row under every major is never hidden behind one that a
/// floor on the restoring major reads (`docs/design/decisions.md`, "D177"),
/// `out` then holding the whole row as v17 reads it.
/// A bare number or a bit-string constant the server refuses to assign is a
/// refused field, its index in the row pushed to `refused`, which the caller
/// clears, its spelling written in its place. A sink keeping no row
/// ([`RowOut::KEEPS`]) is handed no standard string, dollar-quoted one or bit
/// string's digits, values whose every spelling is read, so it is told what
/// refuses the row, and holds no more than a tuple's tail.
pub(crate) fn transcode<O: RowOut>(
    tuple: &Tuple<'_>,
    columns: impl IntoIterator<Item = (usize, BareNumber, BitString)>,
    out: &mut O,
    refused: &mut Vec<usize>,
) -> Result<(), Refusal> {
    // The first field holding a `\v`.
    let mut vertical_tab = None;
    for (column, (position, class, bits)) in columns.into_iter().enumerate() {
        let field = &tuple.fields[position];
        if column > 0 {
            out.push(b'\t');
        }
        let at = field.span.start;
        let refusal = |construct| Refusal { construct, at };
        match &field.value {
            Value::Null => out.extend_from_slice(b"\\N"),
            Value::Default => return Err(refusal(Construct::Default)),
            Value::Bool(b) => out.push(if *b { b't' } else { b'f' }),
            Value::Number => match assign(tuple.bytes(field.span.clone()), class, out) {
                Assigned::Written => {}
                Assigned::Refused => refused.push(column),
                Assigned::Unread => return Err(refusal(Construct::Assignment)),
            },
            Value::Text { kind: kind @ (Text::Bits | Text::Hex), pieces, .. } => {
                let pieces = || tuple.pieces[pieces.clone()].iter().map(|p| tuple.bytes(p.clone()));
                match assign_bits(*kind, pieces, tuple.bytes(field.span.clone()), bits, out) {
                    Assigned::Written => {}
                    Assigned::Refused => refused.push(column),
                    Assigned::Unread => return Err(refusal(Construct::Assignment)),
                }
            }
            // No spelling of these refuses a row.
            Value::Text { kind: Text::Standard | Text::Dollar, .. } if !O::KEEPS => {}
            Value::Text { kind, pieces, escape } => {
                let mut pieces =
                    tuple.pieces[pieces.clone()].iter().map(|p| tuple.bytes(p.clone()));
                let read = match kind {
                    Text::Standard => {
                        pieces.for_each(|p| standard(p, out));
                        Some(())
                    }
                    Text::Escape => {
                        let mut holds = false;
                        let read = escape_string(&mut pieces, out, &mut holds);
                        if holds {
                            vertical_tab.get_or_insert(at);
                        }
                        read
                    }
                    Text::Unicode => unicode(&mut pieces, *escape, out),
                    Text::Dollar => {
                        pieces.for_each(|p| push_copy(out, p));
                        Some(())
                    }
                    Text::Bits | Text::Hex => unreachable!("a bit string is assigned above"),
                };
                read.ok_or_else(|| refusal(Construct::Literal))?;
            }
        }
    }
    match vertical_tab {
        Some(at) => Err(Refusal { construct: Construct::VerticalTab, at }),
        None => Ok(()),
    }
}

/// The bytes `COPY TO` escapes in a text field, and how (I15).
const fn copy_escape(b: u8) -> Option<u8> {
    match b {
        0x08 => Some(b'b'),
        0x0c => Some(b'f'),
        b'\n' => Some(b'n'),
        b'\r' => Some(b'r'),
        b'\t' => Some(b't'),
        0x0b => Some(b'v'),
        b'\\' => Some(b'\\'),
        _ => None,
    }
}

/// Append a value's bytes escaped as `COPY TO` escapes them.
fn push_copy(out: &mut impl RowOut, bytes: &[u8]) {
    let mut from = 0;
    for (k, &b) in bytes.iter().enumerate() {
        if let Some(escaped) = copy_escape(b) {
            out.extend_from_slice(&bytes[from..k]);
            out.extend_from_slice(&[b'\\', escaped]);
            from = k + 1;
        }
    }
    out.extend_from_slice(&bytes[from..]);
}

/// A standard string's content: `''` is a quote, and nothing else escapes.
fn standard(content: &[u8], out: &mut impl RowOut) {
    let mut rest = content;
    while let Some(k) = memchr::memchr(b'\'', rest) {
        push_copy(out, &rest[..=k]);
        rest = &rest[(k + 2).min(rest.len())..];
    }
    push_copy(out, rest);
}

/// `n` hex digits at `bytes[at..]`, as a number.
fn hex_digits(bytes: &[u8], at: usize, n: usize) -> Option<u32> {
    let digits = bytes.get(at..at + n)?;
    digits.iter().try_fold(0, |v, &b| Some(v << 4 | hex_val(b)?))
}

/// A code point appended as UTF-8, where the server takes one
/// (`is_valid_unicode_codepoint`, surrogates paired before).
fn push_code_point(out: &mut impl RowOut, c: u32) -> Option<()> {
    let c = char::from_u32(c).filter(|&c| c != '\0')?;
    push_copy(out, c.encode_utf8(&mut [0; 4]).as_bytes());
    Some(())
}

/// UTF-16 surrogates, which must pair.
const fn high_surrogate(c: u32) -> bool {
    matches!(c, 0xD800..=0xDBFF)
}

const fn low_surrogate(c: u32) -> bool {
    matches!(c, 0xDC00..=0xDFFF)
}

/// An escape string's content (`scan.l`'s `xe` state): a backslash escapes
/// the byte after it, `\b \f \n \r \t`, octal and hex bytes and `\u`/`\U`
/// code points meaning what the server says. A value an escape leaves no
/// valid UTF-8, or holding a zero byte, the server refuses
/// (`pg_verifymbstr`), and so does this. A `\v` is read as v17 reads it,
/// `vertical_tab` saying it was met.
fn escape_string<'a>(
    pieces: impl Iterator<Item = &'a [u8]>,
    out: &mut impl RowOut,
    vertical_tab: &mut bool,
) -> Option<()> {
    let mark = out.mark();
    // An escape produced a byte past ASCII or a zero, so the value is
    // verified as the server verifies it (`saw_non_ascii`).
    let mut verify = false;
    for s in pieces {
        let mut k = 0;
        while k < s.len() {
            let Some(j) = memchr::memchr2(b'\\', b'\'', &s[k..]) else {
                push_copy(out, &s[k..]);
                break;
            };
            push_copy(out, &s[k..k + j]);
            k += j;
            if s[k] == b'\'' {
                out.push(b'\'');
                k += 2;
                continue;
            }
            let c = *s.get(k + 1)?;
            let byte = match c {
                b'b' => 0x08,
                b'f' => 0x0c,
                b'n' => b'\n',
                b'r' => b'\r',
                b't' => b'\t',
                // `\v` is a vertical tab from v17 and a `v` before, so its
                // value is the restoring server's major's (I97): read on as
                // v17 reads it, and said, either reading as valid as the
                // other.
                b'v' => {
                    *vertical_tab = true;
                    0x0b
                }
                b'0'..=b'7' => {
                    let n =
                        s[k + 1..].iter().take(3).take_while(|b| matches!(b, b'0'..=b'7')).count();
                    let value =
                        s[k + 1..k + 1 + n].iter().fold(0u32, |v, &b| v * 8 + u32::from(b - b'0'));
                    k += n - 1;
                    // `strtoul` into an `unsigned char`: the low byte.
                    value.to_le_bytes()[0]
                }
                b'x' if s.get(k + 2).is_some_and(u8::is_ascii_hexdigit) => {
                    let n = 1 + usize::from(s.get(k + 3).is_some_and(u8::is_ascii_hexdigit));
                    let value = hex_digits(s, k + 2, n)?;
                    k += n;
                    u8::try_from(value).ok()?
                }
                b'u' | b'U' => {
                    let n = if c == b'u' { 4 } else { 8 };
                    let mut code = hex_digits(s, k + 2, n)?;
                    k += 2 + n;
                    if high_surrogate(code) {
                        let m = match s.get(k..k + 2)? {
                            b"\\u" => 4,
                            b"\\U" => 8,
                            _ => return None,
                        };
                        let low = hex_digits(s, k + 2, m).filter(|&c| low_surrogate(c))?;
                        code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                        k += 2 + m;
                    } else if low_surrogate(code) {
                        return None;
                    }
                    push_code_point(out, code)?;
                    continue;
                }
                other => other,
            };
            verify |= byte == 0 || byte >= 0x80;
            push_copy(out, &[byte]);
            k += 2;
        }
    }
    if verify
        && let Some(value) = out.since(mark)
        && (value.contains(&0) || std::str::from_utf8(value).is_err())
    {
        return None;
    }
    Some(())
}

/// A `U&''` string's content (`str_udeescape`): the escape character
/// doubled is itself, and before four hex digits, or `+` and six, a code
/// point; `''` a quote.
fn unicode<'a>(
    pieces: impl Iterator<Item = &'a [u8]>,
    escape: u8,
    out: &mut impl RowOut,
) -> Option<()> {
    let mut high: Option<u32> = None;
    for s in pieces {
        let mut k = 0;
        while k < s.len() {
            let b = s[k];
            if b == escape {
                let code = if s.get(k + 1) == Some(&escape) {
                    k += 2;
                    None
                } else if let Some(code) = hex_digits(s, k + 1, 4) {
                    k += 5;
                    Some(code)
                } else if s.get(k + 1) == Some(&b'+') {
                    let code = hex_digits(s, k + 2, 6)?;
                    k += 8;
                    Some(code)
                } else {
                    return None;
                };
                match (high.take(), code) {
                    (None, None) => push_copy(out, &[escape]),
                    (None, Some(c)) if high_surrogate(c) => high = Some(c),
                    (None, Some(c)) if !low_surrogate(c) => push_code_point(out, c)?,
                    (Some(h), Some(c)) if low_surrogate(c) => {
                        push_code_point(out, 0x10000 + ((h - 0xD800) << 10) + (c - 0xDC00))?;
                    }
                    _ => return None,
                }
                continue;
            }
            if high.is_some() {
                return None;
            }
            if b == b'\'' {
                out.push(b'\'');
                k += 2;
            } else {
                push_copy(out, &[b]);
                k += 1;
            }
        }
    }
    high.is_none().then_some(())
}

/// `VARBITMAXLEN / 4`: the most hex digits `bit_in` reads (I73).
pub(super) const BIT_HEX_DIGITS_MAX: usize = (i32::MAX as usize - 8 + 1) / 4;

/// **Whether `bit_in` reads a bit string's content**, as `make_const` hands
/// it: a `B''` string's every character `0` or `1`, an `X''` string's a hex
/// digit and no more than [`BIT_HEX_DIGITS_MAX`] of them (I73). The server
/// refuses any other, and its statement. Not a [`Construct::Literal`]: the
/// server's lexer takes any content between the quotes, so it is a refused field.
// pg-refuses: I73 — a digit `bit_in` does not read, or a hex spelling past its length.
pub(super) fn bit_in<'a>(kind: Text, pieces: impl Iterator<Item = &'a [u8]>) -> bool {
    let mut digits = 0usize;
    for piece in pieces {
        let read = match kind {
            Text::Hex => piece.iter().all(u8::is_ascii_hexdigit),
            _ => piece.iter().all(|b| matches!(b, b'0' | b'1')),
        };
        digits += piece.len();
        if !read {
            return false;
        }
    }
    kind != Text::Hex || digits <= BIT_HEX_DIGITS_MAX
}

/// **Write a bit-string constant as its column of class `bits` holds it**:
/// `token` its spelling, `pieces` its content. Where its class takes it and
/// `bit_in` reads it, `bit_out`'s digits, which a sink keeping no row is not
/// handed; where the server refuses it, its spelling in its place.
fn assign_bits<'a, O: RowOut, I: Iterator<Item = &'a [u8]>>(
    kind: Text,
    pieces: impl Fn() -> I,
    token: &[u8],
    bits: BitString,
    out: &mut O,
) -> Assigned {
    match bits {
        BitString::Unread => Assigned::Unread,
        BitString::Digits if bit_in(kind, pieces()) => {
            if O::KEEPS {
                bit_out(kind, pieces(), out);
            }
            Assigned::Written
        }
        BitString::Digits | BitString::Refused => {
            push_copy(out, token);
            Assigned::Refused
        }
    }
}

/// What `COPY` writes of the bit string the server makes of a bit string
/// `bit_in` reads ([`bit_in`]): a `B''` string's digits, and an `X''`
/// string's each hex digit as four binary ones.
fn bit_out<'a>(kind: Text, pieces: impl Iterator<Item = &'a [u8]>, out: &mut impl RowOut) {
    for piece in pieces {
        if kind != Text::Hex {
            out.extend_from_slice(piece);
            continue;
        }
        for &b in piece {
            let v = hex_val(b).unwrap_or_default();
            out.extend_bytes((0..4).rev().map(|bit| if v >> bit & 1 == 1 { b'1' } else { b'0' }));
        }
    }
}
