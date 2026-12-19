// Generated from src/lib.rt by tools/strip_contracts.py, without its contracts. Do not edit.
//! Percent-encoding, as jq's `@uri` and `@urid` do it.


/// The text that jq's `@uri` makes of `s`.
#[inline]
pub fn encode(s: &str) -> String
{
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        push_escaped(&mut out, b);
    }
    out
}

#[inline]
fn is_unreserved(b: u8) -> bool
{
    (b >= b'0' && b <= b'9') || (b >= b'A' && b <= b'Z') || (b >= b'a' && b <= b'z')
        || b == b'-' || b == b'_' || b == b'.' || b == b'~'
}

#[inline]
fn hex_digit(n: u8) -> char
{
    let d = n % 16;
    if d < 10 { (b'0' + d) as char } else { (b'7' + d) as char }
}

#[inline]
fn push_escaped(out: &mut String, b: u8)
{
    if is_unreserved(b) {
        out.push(b as char);
    } else {
        out.push('%');
        out.push(hex_digit(b / 16));
        out.push(hex_digit(b));
    }
}

/// The value of a hex digit of either case.
#[inline]
fn hex_value(c: u8) -> Option<u8>
{
    if c >= b'0' && c <= b'9' {
        Some(c - b'0')
    } else if c >= b'A' && c <= b'F' {
        Some(c - b'7')
    } else if c >= b'a' && c <= b'f' {
        Some(c - b'W')
    } else {
        None
    }
}

/// The text that jq's `@urid` makes of `s`, or `None` where jq raises an error.
#[inline]
pub fn decode(s: &str) -> Option<String>
{
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c != b'%' {
            out.push(c);
            i += 1;
            continue;
        }
        if b.len() - i < 3 {
            return None;
        }
        let high = match hex_value(b[i + 1]) {
            Some(v) => v,
            None => return None,
        };
        let low = match hex_value(b[i + 2]) {
            Some(v) => v,
            None => return None,
        };
        out.push(high * 16 + low);
        i += 3;
    }
    match String::from_utf8(out) {
        Ok(text) => Some(text),
        Err(_) => None,
    }
}
