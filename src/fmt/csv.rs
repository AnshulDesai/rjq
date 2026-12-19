//! CSV and TSV rows as arrays, read and written as jaq does.

use crate::json;
use crate::value::Value;

struct Field {
    bytes: Vec<u8>,
    // A quote or escape appeared, so the field is a string even if it looks like a number.
    quote: bool,
    // The byte that ended the field: a separator, a newline, or none at the end of input.
    next: Option<u8>,
}

fn byte_at(d: &[u8], i: &mut usize) -> Option<u8> {
    if *i < d.len() {
        let b = d[*i];
        *i += 1;
        Some(b)
    } else {
        None
    }
}

fn field(d: &[u8], i: &mut usize, tsv: bool) -> Field {
    let sep = if tsv { b'\t' } else { b',' };
    let quote = if tsv { b'\\' } else { b'"' };
    // Plain fields are copied once from the input.
    let start = *i;
    while *i < d.len() {
        let c = d[*i];
        if c == sep || c == b'\n' {
            *i += 1;
            return Field { bytes: d[start..*i - 1].to_vec(), quote: false, next: Some(c) };
        }
        if c == b'\r' || c == quote {
            break;
        }
        *i += 1;
    }
    let mut f = Field { bytes: d[start..*i].to_vec(), quote: false, next: None };
    // A byte read ahead that belongs to this field.
    let mut ahead: Option<u8> = None;
    loop {
        let c = match ahead.take() {
            Some(c) => Some(c),
            None => byte_at(d, i),
        };
        match c {
            None => return f,
            Some(c) if c == sep || c == b'\n' => {
                f.next = Some(c);
                return f;
            }
            Some(b'\r') => match byte_at(d, i) {
                Some(b'\n') => {
                    f.next = Some(b'\n');
                    return f;
                }
                other => {
                    f.bytes.push(b'\r');
                    ahead = other;
                }
            },
            Some(c) if c == quote => {
                f.quote = true;
                ahead = if tsv { escape(d, i, &mut f.bytes) } else { quoted(d, i, &mut f.bytes) };
            }
            Some(b) => f.bytes.push(b),
        }
    }
}

// The rest of a quoted CSV field; gives the byte after the closing quote.
fn quoted(d: &[u8], i: &mut usize, out: &mut Vec<u8>) -> Option<u8> {
    loop {
        // Copy up to the next quote in one go.
        let start = *i;
        while *i < d.len() && d[*i] != b'"' {
            *i += 1;
        }
        out.extend_from_slice(&d[start..*i]);
        match byte_at(d, i) {
            Some(b'"') => match byte_at(d, i) {
                Some(b'"') => out.push(b'"'),
                c => return c,
            },
            Some(c) => out.push(c),
            None => return None,
        }
    }
}

// A TSV escape after its backslash; an unknown one keeps the backslash and gives the byte back.
fn escape(d: &[u8], i: &mut usize, out: &mut Vec<u8>) -> Option<u8> {
    match byte_at(d, i) {
        None => {}
        Some(b'n') => out.push(b'\n'),
        Some(b't') => out.push(b'\t'),
        Some(b'r') => out.push(b'\r'),
        Some(b'0') => out.push(0),
        Some(b'\\') => out.push(b'\\'),
        c => {
            out.push(b'\\');
            return c;
        }
    }
    None
}

fn text(bytes: Vec<u8>) -> Value {
    match String::from_utf8(bytes) {
        Ok(s) => Value::string(s),
        Err(e) => Value::string(json::utf8_lossy(e.into_bytes())),
    }
}

fn value(f: Field) -> Value {
    if f.quote {
        return text(f.bytes);
    }
    match f.bytes.as_slice() {
        b"" => return Value::Null,
        b"true" => return Value::True,
        b"false" => return Value::False,
        _ => {}
    }
    match number(&f.bytes) {
        Some(v) => v,
        None => text(f.bytes),
    }
}

/// A field as jaq reads a number: a JSON number that may start with `+` or extra zeros, `Infinity` or `NaN`.
pub fn number(b: &[u8]) -> Option<Value> {
    match b {
        b"Infinity" | b"+Infinity" => return Some(Value::num(f64::INFINITY)),
        b"-Infinity" => return Some(Value::num(f64::NEG_INFINITY)),
        b"NaN" => return Some(Value::num(f64::NAN)),
        _ => {}
    }
    // jaq's number lexer: an optional sign, then digits, where only a `-0` can't take more.
    let mut i = 0;
    let neg = b.first() == Some(&b'-');
    if b.first() == Some(&b'+') || neg {
        i = 1;
    }
    let digits = i;
    let mut zero = false;
    while i < b.len() && b[i].is_ascii_digit() {
        if neg && i == digits && b[i] == b'0' {
            zero = true;
        } else if zero {
            return None;
        }
        i += 1;
    }
    if i == digits {
        return None;
    }
    let int_end = i;
    let mut int = true;
    if i < b.len() && b[i] == b'.' {
        int = false;
        i += 1;
        let s = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == s {
            return None;
        }
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        int = false;
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let s = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == s {
            return None;
        }
    }
    if i != b.len() {
        return None;
    }
    // jaq keeps integers as integers, so `-0` and `+007` print as 0 and 7.
    let mut lead = digits;
    while lead + 1 < int_end && b[lead] == b'0' {
        lead += 1;
    }
    let all_zero = b[lead..int_end].iter().all(|c| *c == b'0');
    let sign = neg && !(int && all_zero);
    // The common case is already JSON: no `+`, no extra zeros, no `-0`.
    if lead == digits && (sign || !neg) {
        return match crate::num::scan_dec(b) {
            Some(d) => Some(Value::fresh_dec(d)),
            None => crate::num::scan_number(b, false).map(json::token_value),
        };
    }
    let mut s = String::with_capacity(b.len());
    if sign {
        s.push('-');
    }
    for c in &b[lead..] {
        s.push(*c as char);
    }
    json::parse_one(&s).ok()
}

// A CSV field without quotes or `\r`, read straight from the input; None leaves `pos` alone.
fn plain(d: &[u8], t: Option<&str>, pos: &mut usize) -> Option<(Value, Option<u8>)> {
    let start = *pos;
    if d.get(start) == Some(&b'"') {
        return quoted_plain(d, t, pos);
    }
    let mut i = start;
    while i < d.len() {
        let c = d[i];
        if c == b',' || c == b'\n' {
            *pos = i + 1;
            return Some((plain_value(d, t, start, i), Some(c)));
        }
        if c == b'\r' || c == b'"' {
            return None;
        }
        i += 1;
    }
    *pos = i;
    Some((plain_value(d, t, start, i), None))
}

// A quoted field with no `""` inside, closed right before a separator, newline or the end.
fn quoted_plain(d: &[u8], t: Option<&str>, pos: &mut usize) -> Option<(Value, Option<u8>)> {
    let start = *pos + 1;
    let mut j = start;
    while j < d.len() && d[j] != b'"' {
        j += 1;
    }
    let next = match d.get(j + 1) {
        _ if j >= d.len() => return None,
        None => None,
        Some(&c) if c == b',' || c == b'\n' => Some(c),
        Some(_) => return None,
    };
    *pos = if next.is_some() { j + 2 } else { j + 1 };
    Some((text_at(d, t, start, j), next))
}

// d[s..e] as a string; `t`, the same bytes known to be UTF-8, spares checking them again.
fn text_at(d: &[u8], t: Option<&str>, s: usize, e: usize) -> Value {
    if let Some(x) = t.and_then(|t| t.get(s..e)) {
        return Value::str(x);
    }
    match std::str::from_utf8(&d[s..e]) {
        Ok(x) => Value::str(x),
        Err(_) => Value::string(json::utf8_lossy(d[s..e].to_vec())),
    }
}

fn plain_value(d: &[u8], t: Option<&str>, s: usize, e: usize) -> Value {
    let b = &d[s..e];
    match b {
        b"" => Value::Null,
        b"true" => Value::True,
        b"false" => Value::False,
        _ => match number(b) {
            Some(v) => v,
            None => text_at(d, t, s, e),
        },
    }
}

/// The next row at `pos` as an array, or `None` at the end of input.
pub fn next_row(d: &[u8], pos: &mut usize, tsv: bool) -> Option<Value> {
    let mut width = 0;
    next_row_sized(d, None, pos, tsv, &mut width)
}

/// `next_row` where `t`, if given, is `d` as text; sizes the row for `width` fields, then sets it.
pub fn next_row_sized(d: &[u8], t: Option<&str>, pos: &mut usize, tsv: bool, width: &mut usize) -> Option<Value> {
    let mut fields = Vec::with_capacity(*width);
    let row = next_fields(d, t, pos, tsv, &mut fields);
    *width = fields.len();
    row.map(|()| Value::arr(fields))
}

// Out of line: inlined into its callers, it measured slower on the JSON benchmarks too.
#[inline(never)]
fn next_fields(d: &[u8], t: Option<&str>, pos: &mut usize, tsv: bool, fields: &mut Vec<Value>) -> Option<()> {
    loop {
        let at = *pos;
        let quick = if tsv { None } else { plain(d, t, pos) };
        if let Some((v, next)) = quick {
            match next {
                None if fields.is_empty() && *pos == at => return None,
                None | Some(b'\n') => {
                    fields.push(v);
                    return Some(());
                }
                _ => {
                    fields.push(v);
                    continue;
                }
            }
        }
        let f = field(d, pos, tsv);
        match f.next {
            None if fields.is_empty() && f.bytes.is_empty() && !f.quote => return None,
            None | Some(b'\n') => {
                fields.push(value(f));
                return Some(());
            }
            _ => fields.push(value(f)),
        }
    }
}

/// Appends the array `v` as one row, without its newline.
pub fn write(v: &Value, tsv: bool, out: &mut Vec<u8>) -> Result<(), String> {
    let row = match v {
        Value::Arr(a) => a,
        _ => return Err(format!("expected table row (array), found {}", json::to_json(v))),
    };
    for x in row.iter() {
        if matches!(x, Value::Arr(_) | Value::Obj(_) | Value::Bytes(_)) {
            return Err(format!("expected table field (null, bool, number, or string), found {}", crate::jaq::show(x)));
        }
    }
    let mut first = true;
    for x in row.iter() {
        if !first {
            out.push(if tsv { b'\t' } else { b',' });
        }
        first = false;
        match x {
            Value::Null => {}
            Value::True => out.extend_from_slice(b"true"),
            Value::False => out.extend_from_slice(b"false"),
            _ => match x.as_str() {
                Some(s) if tsv => tsv_string(s.as_bytes(), out),
                Some(s) => csv_string(s.as_bytes(), out),
                None => {
                    // Written as jaq writes them, so they read back.
                    let n = x.as_f64().unwrap_or(0.0);
                    if n.is_nan() {
                        out.extend_from_slice(b"NaN");
                    } else if n.is_infinite() {
                        out.extend_from_slice(if n < 0.0 { b"-Infinity" } else { b"Infinity" });
                    } else {
                        let mut s = String::new();
                        json::dump_number(x, &mut s);
                        out.extend_from_slice(s.as_bytes());
                    }
                }
            },
        }
    }
    Ok(())
}

fn csv_string(s: &[u8], out: &mut Vec<u8>) {
    out.push(b'"');
    for c in s {
        if *c == b'"' {
            out.push(b'"');
        }
        out.push(*c);
    }
    out.push(b'"');
}

fn tsv_string(s: &[u8], out: &mut Vec<u8>) {
    for c in s {
        match *c {
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            b'\\' => out.extend_from_slice(b"\\\\"),
            0 => out.extend_from_slice(b"\\0"),
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(s: &str, tsv: bool) -> String {
        let mut pos = 0;
        let mut out = String::new();
        while let Some(v) = next_row(s.as_bytes(), &mut pos, tsv) {
            out.push_str(&json::to_json(&v));
            out.push('\n');
        }
        out
    }

    #[test]
    fn reads_csv() {
        assert_eq!(rows("a,1,,\"x\"\"y\"\n", false), "[\"a\",1,null,\"x\\\"y\"]\n");
        assert_eq!(rows("\"q\"z,\"\",x\r\n\r\nlast", false), "[\"qz\",\"\",\"x\"]\n[null]\n[\"last\"]\n");
        assert_eq!(rows("", false), "");
        assert_eq!(rows("a,\n", false), "[\"a\",null]\n");
        assert_eq!(rows("a\rb,c\r", false), "[\"a\\rb\",\"c\\r\"]\n");
        assert_eq!(rows("+1,007,-0,-01,.5,1.,true", false), "[1,7,0,\"-01\",\".5\",\"1.\",true]\n");
    }

    #[test]
    fn reads_tsv() {
        assert_eq!(rows("a\tb\\tc\\nd\\\\e\\x\t\\\n", true), "[\"a\",\"b\\tc\\nd\\\\e\\\\x\",\"\\\\\"]\n");
    }

    #[test]
    fn writes_rows() {
        let v = json::parse_one("[1,\"a\\\"b\",null,true,\"x\\ty\"]").unwrap();
        let mut out = Vec::new();
        write(&v, false, &mut out).unwrap();
        assert_eq!(out, b"1,\"a\"\"b\",,true,\"x\ty\"");
        out.clear();
        write(&v, true, &mut out).unwrap();
        assert_eq!(out, b"1\ta\"b\t\ttrue\tx\\ty");
        assert!(write(&Value::num(1.0), false, &mut out).is_err());
    }
}
