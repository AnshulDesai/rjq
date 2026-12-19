// Generated from src/lib.rt by tools/strip_contracts.py, without its contracts. Do not edit.
//! JSON strings as jq writes and reads them.


/// The digit of `\u%04x` for the low four bits of `n`.
#[inline]
fn hex_digit(n: u32) -> char
{
    let d = (n % 0x10) as u8;
    if d < 10 { (b'0' + d) as char } else { (b'a' - 10 + d) as char }
}

#[inline]
fn push_u_escape(n: u32, out: &mut String)
{
    out.push('\\');
    out.push('u');
    out.push(hex_digit(n / 0x1000));
    out.push(hex_digit(n / 0x100));
    out.push(hex_digit(n / 0x10));
    out.push(hex_digit(n));
}

#[inline(never)]
fn push_wide(c: u32, out: &mut String)
{
    if c < 0x1_0000 {
        push_u_escape(c, out);
    } else {
        push_u_escape(0xd800 + (c - 0x1_0000) / 0x400, out);
        push_u_escape(0xdc00 + (c - 0x1_0000) % 0x400, out);
    }
}

#[inline]
fn push_ascii(c: u8, ascii: bool, out: &mut String)
{
    match c {
        b'"' => out.push_str("\\\""),
        b'\\' => out.push_str("\\\\"),
        0x08 => out.push_str("\\b"),
        b'\t' => out.push_str("\\t"),
        b'\n' => out.push_str("\\n"),
        0x0c => out.push_str("\\f"),
        b'\r' => out.push_str("\\r"),
        _ => {
            if c < 0x20 || c == 0x7f {
                push_u_escape(c as u32, out);
            } else {
                out.push(c as char);
            }
        }
    }
}

/// The byte at `k`, or 0xff past the end.
#[inline]
fn byte_at(bytes: &[u8], k: usize) -> u32
{
    if k < bytes.len() { bytes[k] as u32 } else { 0xff }
}

#[inline]
fn tail_bits(bytes: &[u8], k: usize) -> u32
{
    let b = byte_at(bytes, k);
    if b < 0x80 { 0 } else { b - 0x80 }
}

/// The character that starts with the lead byte at `i`.
#[inline]
fn lead_character(bytes: &[u8], i: usize) -> u32
{
    let rest = bytes.split_at(i).1;
    let first = byte_at(rest, 0);
    if first < 0x80 {
        first
    } else if first < 0xe0 {
        (if first < 0xc0 { 0 } else { first - 0xc0 }) * 0x40 + tail_bits(rest, 1)
    } else if first < 0xf0 {
        (first - 0xe0) * 0x1000 + tail_bits(rest, 1) * 0x40 + tail_bits(rest, 2)
    } else {
        (first - 0xf0) * 0x4_0000 + tail_bits(rest, 1) * 0x1000 + tail_bits(rest, 2) * 0x40 + tail_bits(rest, 3)
    }
}

#[inline]
fn is_plain(c: u8, ascii: bool) -> bool
{
    if ascii {
        c >= 0x20 && c < 0x7f && c != b'"' && c != b'\\'
    } else {
        // `&` not `&&`: in mixed text a branch on whether a byte is ASCII is a coin toss.
        (c >= 0x20) & (c != b'"') & (c != b'\\') & (c != 0x7f)
    }
}

/// Appends the escape of the byte at `i`, which isn't plain.
#[inline]
fn push_byte(bytes: &[u8], i: usize, ascii: bool, out: &mut String)
{
    let c = bytes[i];
    if c < 0x80 {
        push_ascii(c, ascii, out);
    } else if c >= 0xc0 {
        push_wide(lead_character(bytes, i), out);
    }
}

/// Appends what jq prints between the quotes of `s`, with `-a` if `ascii`.
#[inline]
pub fn escape(s: &str, ascii: bool, out: &mut String)
{
    // A loop for each mode keeps `ascii` out of the test for a plain byte.
    if ascii { escape_in(s, true, out) } else { escape_in(s, false, out) }
}

#[inline(always)]
fn escape_in(s: &str, ascii: bool, out: &mut String)
{
    let bytes = s.as_bytes();
    let mut start = 0;
    let mut i = 0;
    'bytes: while i < bytes.len() {
        if is_plain(bytes[i], ascii) {
            i += 1;
        } else {
            if start < i {
                out.push_str(&s[start..i]);
            }
            push_byte(bytes, i, ascii, out);
            i += 1;
            start = i;
        }
    }
    if start < bytes.len() {
        out.push_str(&s[start..]);
    }
}
