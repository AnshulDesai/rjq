// Generated from src/lib.rt by tools/strip_contracts.py, without its contracts. Do not edit.
//! Bytes as text, with U+FFFD where they aren't UTF-8, as jq makes every string it reads.


/// The bytes as text, with jq's U+FFFD for each bad sequence.
#[inline]
pub fn utf8_lossy(bytes: Vec<u8>) -> String
{
    match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => replace_bad(e.as_bytes()),
    }
}

/// `utf8_lossy` of bytes it borrows.
#[inline]
pub fn replace_bad(b: &[u8]) -> String
{
    let mut out = String::with_capacity(b.len() + 2);
    let mut need: u32 = 0;
    let mut cp: u32 = 0;
    let mut least: u32 = 0;
    let mut left = b.len();
    for &c in b {
        left -= 1;
        if need > 0 && c >= 0x80 && c < 0xc0 {
            let v = cp * 64 + (c - 0x80) as u32;
            if need == 1 {
                out.push(spelled(v, least));
                need = 0;
                cp = 0;
                least = 0;
            } else {
                need -= 1;
                cp = v;
            }
            continue;
        }
        if need > 0 {
            out.push('\u{fffd}');
        }
        if c < 0x80 {
            out.push(c as char);
            need = 0;
            cp = 0;
            least = 0;
        } else if c < 0xc2 || c >= 0xf5 {
            out.push('\u{fffd}');
            need = 0;
            cp = 0;
            least = 0;
        } else {
            need = if c < 0xe0 { 1 } else if c < 0xf0 { 2 } else { 3 };
            if left < need as usize {
                out.push('\u{fffd}');
                break;
            }
            if c < 0xe0 {
                cp = (c - 0xc0) as u32;
                least = 0x80;
            } else if c < 0xf0 {
                cp = (c - 0xe0) as u32;
                least = 0x800;
            } else {
                cp = (c - 0xf0) as u32;
                least = 0x10000;
            }
        }
    }
    out
}

/// The character `cp` if it is a scalar value of at least `least`, which rules out overlong forms, else U+FFFD.
#[inline]
fn spelled(cp: u32, least: u32) -> char
{
    if cp < least || (cp >= 0xd800 && cp < 0xe000) || cp >= 0x110000 {
        return '\u{fffd}';
    }
    match char::from_u32(cp) {
        Some(c) => c,
        None => '\u{fffd}',
    }
}
