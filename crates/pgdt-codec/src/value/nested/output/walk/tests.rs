//! **An escaped field's token is the one its text holds, whichever of its
//! bytes an escape spells**: a stretch of plain bytes ends at each, and a
//! quote, a separator or a bracket so spelled is still the grammar's.

use super::*;

/// What a walk reads of `text`: each part, and its answer.
fn read(mut text: FieldText<'_>, array: bool) -> (Vec<Option<String>>, Option<usize>) {
    let mut parts = Vec::new();
    let part = |part: Option<&str>| {
        parts.push(part.map(str::to_string));
        Some(())
    };
    let answer = if array {
        walk_array(&mut text, part).map(|shape| shape.dims.len())
    } else {
        walk_record(&mut text, part)
    };
    (parts, answer)
}

/// `text` as `COPY` reads it back, the bytes at `spelled` each an octal
/// escape, and a backslash doubled.
fn escaped(text: &str, spelled: [usize; 2]) -> Vec<u8> {
    let mut field = Vec::new();
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            _ if spelled.contains(&at) => field.extend(format!("\\{byte:03o}").bytes()),
            b'\\' => field.extend(br"\\"),
            _ => field.push(byte),
        }
    }
    field
}

#[test]
fn a_token_is_read_alike_whichever_of_its_bytes_an_escape_spells() {
    for (text, parts) in [
        (r#"{plain,"a \"b\\",NULL,"c,}d"}"#, Some(4)),
        (r#"(plain,"a ""b\\",,"c,)d")"#, Some(4)),
        // No value: a quote that never closes, and one within a token.
        (r#"{plain,"a \"b}"#, None),
        (r#"(plain,a"b)"#, None),
    ] {
        let array = text.starts_with('{');
        let plain = read(FieldText::plain(text), array);
        assert_eq!(plain.1.map(|_| plain.0.len()), parts, "{text}");
        for (first, second) in (0..text.len()).flat_map(|a| (a..text.len()).map(move |b| (a, b))) {
            let field = escaped(text, [first, second]);
            assert_eq!(
                read(FieldText::escaped(&field), array),
                plain,
                "{text} as {}",
                String::from_utf8_lossy(&field)
            );
        }
    }
}
