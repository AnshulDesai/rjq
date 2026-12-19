// Generated from src/lib.rt by tools/strip_contracts.py, without its contracts. Do not edit.
//! jq's simple string builtins, on UTF-8 bytes.


/// Whether `ascii_downcase` would change `bytes`: whether it has a byte A-Z.
#[inline]
pub fn has_ascii_upper(bytes: &[u8]) -> bool
{
    for &b in bytes {
        if b >= b'A' && b <= b'Z' {
            return true;
        }
    }
    false
}

/// Whether `ascii_upcase` would change `bytes`: whether it has a byte a-z.
#[inline]
pub fn has_ascii_lower(bytes: &[u8]) -> bool
{
    for &b in bytes {
        if b >= b'a' && b <= b'z' {
            return true;
        }
    }
    false
}

/// jq's `ascii_downcase`, in place.
#[inline]
pub fn ascii_downcase(text: &mut String)
{
    text.make_ascii_lowercase();
}

/// jq's `ascii_upcase`, in place.
#[inline]
pub fn ascii_upcase(text: &mut String)
{
    text.make_ascii_uppercase();
}

/// jq's `ascii_downcase`, in place on a string's bytes.
#[inline]
pub fn ascii_downcase_bytes(bytes: &mut [u8])
{
    bytes.make_ascii_lowercase();
}

/// jq's `ascii_upcase`, in place on a string's bytes.
#[inline]
pub fn ascii_upcase_bytes(bytes: &mut [u8])
{
    bytes.make_ascii_uppercase();
}

/// jq's `startswith(prefix)`.
#[inline]
pub fn startswith(text: &str, prefix: &str) -> bool
{
    text.starts_with(prefix)
}

/// jq's `endswith(suffix)`.
#[inline]
pub fn endswith(text: &str, suffix: &str) -> bool
{
    text.ends_with(suffix)
}

/// jq's `ltrimstr(prefix)`: the text after `prefix` if it starts with it, else the whole text.
#[inline]
pub fn ltrimstr<'a>(text: &'a str, prefix: &str) -> &'a str
{
    match text.strip_prefix(prefix) {
        Some(rest) => rest,
        None => text,
    }
}

/// jq's `rtrimstr(suffix)`: the text before `suffix` if it ends with it, else the whole text; `""` for `""`.
#[inline]
pub fn rtrimstr<'a>(text: &'a str, suffix: &str) -> &'a str
{
    if suffix.is_empty() {
        return "";
    }
    match text.strip_suffix(suffix) {
        Some(rest) => rest,
        None => text,
    }
}
