// Generated from src/lib.rt by tools/strip_contracts.py, without its contracts. Do not edit.
//! Array and string indices, as jq's jv_aux.c and jv.c resolve them once they are integers.


const MAX_INDEX: usize = 536870911;

/// Why jq refuses to set an array element.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SetError {
    /// The index is before the first element, even counting from the end.
    Negative,
    /// The index is past jq's limit on array size.
    TooLarge,
}

/// The `(start, end)` of jq's slice of `len` items, from bounds already offset by `len` if negative and cast toward zero, where `end_has_fraction` says the end was above its cast.
#[inline]
pub fn slice(len: usize, start: i64, end: i64, end_has_fraction: bool) -> (usize, usize)
{
    let s = if start <= 0 {
        0
    } else if (start as u64) < (len as u64) {
        start as usize
    } else {
        len
    };
    let e = if end < 0 {
        s
    } else if (end as u64) < (len as u64) {
        if end_has_fraction { end as usize + 1 } else { end as usize }
    } else {
        len
    };
    if e < s { (s, s) } else { (s, e) }
}

/// The element that index `idx` picks from `len` items, counting from the end if negative, as jq's `.[i]` does.
#[inline]
pub fn index(len: usize, idx: i64) -> Option<usize>
{
    if idx >= 0 {
        if (idx as u64) < (len as u64) { Some(idx as usize) } else { None }
    } else {
        let back = (-(idx + 1)) as u64;
        if back < (len as u64) { Some(len - 1 - back as usize) } else { None }
    }
}

/// The element that jq's setpath writes for index `idx` of `len` items, counting from the end if negative.
#[inline]
pub fn set_index(len: usize, idx: i64) -> Result<usize, SetError>
{
    let i = if idx >= 0 {
        if (idx as u64) > (MAX_INDEX as u64) {
            return Err(SetError::TooLarge);
        }
        idx as usize
    } else {
        let back = (-(idx + 1)) as u64;
        if back >= (len as u64) {
            return Err(SetError::Negative);
        }
        len - 1 - back as usize
    };
    if i > MAX_INDEX { Err(SetError::TooLarge) } else { Ok(i) }
}
