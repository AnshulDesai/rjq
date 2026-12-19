// Generated from src/lib.rt by tools/strip_contracts.py, without its contracts. Do not edit.
//! Codepoints, as jq's `implode` takes them.


/// The character that jq's `implode` makes of a codepoint: itself if it is a Unicode scalar value, else U+FFFD.
#[inline]
pub fn implode_char(cp: i64) -> char
{
    if cp < 0 || cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff) {
        return '\u{fffd}';
    }
    match char::from_u32(cp as u32) {
        Some(c) => c,
        None => '\u{fffd}',
    }
}
