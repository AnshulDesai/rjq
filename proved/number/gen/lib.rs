// Generated from src/lib.rt by tools/strip_contracts.py, without its contracts. Do not edit.
//! Number tokens, as jq's JSON parser and `tonumber` read them.


/// How many bytes of `text` from `at` on form the longest number there: RFC 8259's, with jq 1.8.1's extensions unless `strict`.
#[inline]
pub fn number_len(text: &[u8], at: usize, strict: bool) -> usize
{
    signed(text, at, strict)
}

#[inline]
fn signed(text: &[u8], at: usize, strict: bool) -> usize
{
    if at >= text.len() {
        return 0;
    }
    let c = text[at];
    if c == b'-' || (!strict && c == b'+') {
        let n = unsigned(text, at + 1, strict);
        if n == 0 { 0 } else { n + 1 }
    } else {
        unsigned(text, at, strict)
    }
}

#[inline]
fn unsigned(xs: &[u8], i: usize, strict: bool) -> usize
{
    if i >= xs.len() {
        return 0;
    }
    let c = xs[i];
    if (c >= b'0' && c <= b'9') || c == b'.' {
        decimal(xs, i, strict)
    } else {
        special(xs, i)
    }
}

#[inline]
fn decimal(xs: &[u8], i: usize, strict: bool) -> usize
{
    let m = if strict { rfc_mantissa(xs, i) } else { jq_mantissa(xs, i) };
    if m == 0 {
        return 0;
    }
    m + exp(xs, i + m)
}

#[inline]
fn rfc_mantissa(xs: &[u8], i: usize) -> usize
{
    let n = rfc_int(xs, i);
    if n == 0 {
        return 0;
    }
    n + frac(xs, i + n, false)
}

#[inline]
fn rfc_int(xs: &[u8], i: usize) -> usize
{
    if i >= xs.len() {
        return 0;
    }
    if xs[i] == b'0' {
        return 1;
    }
    digits(xs, i)
}

#[inline]
fn jq_mantissa(xs: &[u8], i: usize) -> usize
{
    let n = digits(xs, i);
    n + frac(xs, i + n, n > 0)
}

#[inline]
fn frac(xs: &[u8], i: usize, bare: bool) -> usize
{
    if i >= xs.len() || xs[i] != b'.' {
        return 0;
    }
    let d = digits(xs, i + 1);
    if bare || d > 0 { d + 1 } else { 0 }
}

#[inline]
fn exp(xs: &[u8], i: usize) -> usize
{
    if i >= xs.len() || (xs[i] != b'e' && xs[i] != b'E') {
        return 0;
    }
    let n = exp_digits(xs, i + 1);
    if n == 0 { 0 } else { n + 1 }
}

#[inline]
fn exp_digits(xs: &[u8], i: usize) -> usize
{
    if i >= xs.len() {
        return 0;
    }
    let c = xs[i];
    if c == b'+' || c == b'-' {
        let d = digits(xs, i + 1);
        if d == 0 { 0 } else { d + 1 }
    } else {
        digits(xs, i)
    }
}

#[inline]
fn digits(xs: &[u8], i: usize) -> usize
{
    run(xs, i, b'0', b'9')
}

#[inline]
fn run(xs: &[u8], i: usize, lo: u8, hi: u8) -> usize
{
    let mut j = i;
    while j < xs.len() && xs[j] >= lo && xs[j] <= hi {
        j += 1;
    }
    j - i
}

#[inline]
fn special(xs: &[u8], i: usize) -> usize
{
    if starts(xs, i, b"infinity") {
        return 8;
    }
    if starts(xs, i, b"inf") {
        return 3;
    }
    if i >= xs.len() {
        return 0;
    }
    let k = if lower(xs[i]) == b's' { 1 } else { 0 };
    if !starts(xs, i + k, b"nan") {
        return 0;
    }
    k + 3 + run(xs, i + k + 3, b'0', b'0')
}

#[inline]
fn lower(c: u8) -> u8
{
    if c >= b'A' && c <= b'Z' { c + 32 } else { c }
}

/// Whether `xs` at `i` starts with `word`, which is lower case, ignoring ASCII case.
#[inline]
fn starts(xs: &[u8], i: usize, word: &[u8]) -> bool
{
    let mut k = 0;
    while k < word.len() {
        if xs.len() - i <= k || lower(xs[i + k]) != word[k] {
            return false;
        }
        k += 1;
    }
    true
}
