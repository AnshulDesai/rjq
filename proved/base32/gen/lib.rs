// Generated from src/lib.rt by tools/strip_contracts.py, without its contracts. Do not edit.
//! Base32, as rjq's `@base32` and `@base32d` write and read it.


/// Five bytes as one 40-bit number, the first byte highest.
#[inline]
fn group(a: u8, b: u8, c: u8, d: u8, e: u8) -> u64
{
    a as u64 * (1 << 32) + b as u64 * (1 << 24) + c as u64 * (1 << 16) + d as u64 * (1 << 8) + e as u64
}

#[inline]
fn push_symbol(out: &mut String, v: u64)
{
    let w = v % 32;
    out.push((if w < 26 { w + 65 } else { w + 24 }) as u8 as char);
}

#[inline]
fn push_symbols(out: &mut String, n: u64)
{
    push_symbol(out, n >> 35);
    push_symbol(out, n >> 30);
    push_symbol(out, n >> 25);
    push_symbol(out, n >> 20);
    push_symbol(out, n >> 15);
    push_symbol(out, n >> 10);
    push_symbol(out, n >> 5);
    push_symbol(out, n);
}

#[inline]
fn push_last1(out: &mut String, a: u8)
{
    let n = group(a, 0, 0, 0, 0);
    push_symbol(out, n >> 35);
    push_symbol(out, n >> 30);
    out.push('=');
    out.push('=');
    out.push('=');
    out.push('=');
    out.push('=');
    out.push('=');
}

#[inline]
fn push_last2(out: &mut String, a: u8, b: u8)
{
    let n = group(a, b, 0, 0, 0);
    push_symbol(out, n >> 35);
    push_symbol(out, n >> 30);
    push_symbol(out, n >> 25);
    push_symbol(out, n >> 20);
    out.push('=');
    out.push('=');
    out.push('=');
    out.push('=');
}

#[inline]
fn push_last3(out: &mut String, a: u8, b: u8, c: u8)
{
    let n = group(a, b, c, 0, 0);
    push_symbol(out, n >> 35);
    push_symbol(out, n >> 30);
    push_symbol(out, n >> 25);
    push_symbol(out, n >> 20);
    push_symbol(out, n >> 15);
    out.push('=');
    out.push('=');
    out.push('=');
}

#[inline]
fn push_last4(out: &mut String, a: u8, b: u8, c: u8, d: u8)
{
    let n = group(a, b, c, d, 0);
    push_symbol(out, n >> 35);
    push_symbol(out, n >> 30);
    push_symbol(out, n >> 25);
    push_symbol(out, n >> 20);
    push_symbol(out, n >> 15);
    push_symbol(out, n >> 10);
    push_symbol(out, n >> 5);
    out.push('=');
}

/// The padded base32 of `data`.
#[inline]
pub fn encode(data: &[u8]) -> String
{
    let mut out = String::with_capacity(data.len() / 5 * 8 + 8);
    let mut rest = data;
    while let [a, b, c, d, e, tail @ ..] = rest {
        push_symbols(&mut out, group(*a, *b, *c, *d, *e));
        rest = tail;
    }
    match rest {
        [a] => push_last1(&mut out, *a),
        [a, b] => push_last2(&mut out, *a, *b),
        [a, b, c] => push_last3(&mut out, *a, *b, *c),
        [a, b, c, d] => push_last4(&mut out, *a, *b, *c, *d),
        _ => {}
    }
    out
}

#[inline]
fn value(c: u8) -> Option<u8>
{
    if c >= b'A' && c <= b'Z' {
        Some(c - 65)
    } else if c >= b'2' && c <= b'7' {
        Some(c - 24)
    } else {
        None
    }
}

#[inline]
fn quintets(data: &[u8]) -> Option<Vec<u8>>
{
    let mut out = Vec::with_capacity(data.len());
    for &c in data {
        if c == b'=' {
            break;
        }
        out.push(value(c)?);
    }
    Some(out)
}

/// Eight 5-bit values as one 40-bit number, the first highest.
#[inline]
fn join(q0: u8, q1: u8, q2: u8, q3: u8, q4: u8, q5: u8, q6: u8, q7: u8) -> u64
{
    q0 as u64 * (1 << 35) + q1 as u64 * (1 << 30) + q2 as u64 * (1 << 25) + q3 as u64 * (1 << 20)
        + q4 as u64 * (1 << 15) + q5 as u64 * (1 << 10) + q6 as u64 * (1 << 5) + q7 as u64
}

#[inline]
fn push_byte(out: &mut Vec<u8>, n: u64)
{
    out.push((n % 256) as u8);
}

#[inline]
fn push_split(out: &mut Vec<u8>, n: u64)
{
    push_byte(out, n >> 32);
    push_byte(out, n >> 24);
    push_byte(out, n >> 16);
    push_byte(out, n >> 8);
    push_byte(out, n);
}

#[inline]
fn push_last2q(out: &mut Vec<u8>, q0: u8, q1: u8)
{
    let n = join(q0, q1, 0, 0, 0, 0, 0, 0);
    push_byte(out, n >> 32);
}

#[inline]
fn push_last3q(out: &mut Vec<u8>, q0: u8, q1: u8, q2: u8)
{
    let n = join(q0, q1, q2, 0, 0, 0, 0, 0);
    push_byte(out, n >> 32);
}

#[inline]
fn push_last4q(out: &mut Vec<u8>, q0: u8, q1: u8, q2: u8, q3: u8)
{
    let n = join(q0, q1, q2, q3, 0, 0, 0, 0);
    push_byte(out, n >> 32);
    push_byte(out, n >> 24);
}

#[inline]
fn push_last5q(out: &mut Vec<u8>, q0: u8, q1: u8, q2: u8, q3: u8, q4: u8)
{
    let n = join(q0, q1, q2, q3, q4, 0, 0, 0);
    push_byte(out, n >> 32);
    push_byte(out, n >> 24);
    push_byte(out, n >> 16);
}

#[inline]
fn push_last6q(out: &mut Vec<u8>, q0: u8, q1: u8, q2: u8, q3: u8, q4: u8, q5: u8)
{
    let n = join(q0, q1, q2, q3, q4, q5, 0, 0);
    push_byte(out, n >> 32);
    push_byte(out, n >> 24);
    push_byte(out, n >> 16);
}

#[inline]
fn push_last7q(out: &mut Vec<u8>, q0: u8, q1: u8, q2: u8, q3: u8, q4: u8, q5: u8, q6: u8)
{
    let n = join(q0, q1, q2, q3, q4, q5, q6, 0);
    push_byte(out, n >> 32);
    push_byte(out, n >> 24);
    push_byte(out, n >> 16);
    push_byte(out, n >> 8);
}

#[inline]
fn unpack(out: &mut Vec<u8>, qs: &[u8])
{
    let mut rest = qs;
    while let [q0, q1, q2, q3, q4, q5, q6, q7, tail @ ..] = rest {
        push_split(out, join(*q0, *q1, *q2, *q3, *q4, *q5, *q6, *q7));
        rest = tail;
    }
    match rest {
        [q0, q1] => push_last2q(out, *q0, *q1),
        [q0, q1, q2] => push_last3q(out, *q0, *q1, *q2),
        [q0, q1, q2, q3] => push_last4q(out, *q0, *q1, *q2, *q3),
        [q0, q1, q2, q3, q4] => push_last5q(out, *q0, *q1, *q2, *q3, *q4),
        [q0, q1, q2, q3, q4, q5] => push_last6q(out, *q0, *q1, *q2, *q3, *q4, *q5),
        [q0, q1, q2, q3, q4, q5, q6] => push_last7q(out, *q0, *q1, *q2, *q3, *q4, *q5, *q6),
        _ => {}
    }
}

/// Whether `c` is in the alphabet, without a branch.
#[inline]
fn valid(c: u8) -> bool
{
    (c >= b'A') & (c <= b'Z') | (c >= b'2') & (c <= b'7')
}

/// The 5-bit value of `c`, if `c` is in the alphabet, without a branch.
#[inline]
fn quintet(c: u8) -> u8
{
    let c = c as u64;
    (if c >= 65 { c - 65 } else { (c + 232) % 256 }) as u8
}

#[inline]
fn symbols8(c0: u8, c1: u8, c2: u8, c3: u8, c4: u8, c5: u8, c6: u8, c7: u8) -> Option<u64>
{
    if valid(c0) & valid(c1) & valid(c2) & valid(c3) & valid(c4) & valid(c5) & valid(c6) & valid(c7) {
        Some(join(quintet(c0), quintet(c1), quintet(c2), quintet(c3), quintet(c4), quintet(c5), quintet(c6), quintet(c7)))
    } else {
        None
    }
}

/// The bytes that rjq's `@base32d` decodes from `data`, or `None` if a byte before the first `=` is outside the alphabet.
#[inline]
pub fn decode(data: &[u8]) -> Option<Vec<u8>>
{
    let mut out = Vec::with_capacity(data.len() / 8 * 5);
    let mut rest = data;
    while let [c0, c1, c2, c3, c4, c5, c6, c7, tail @ ..] = rest {
        let Some(n) = symbols8(*c0, *c1, *c2, *c3, *c4, *c5, *c6, *c7) else { break };
        push_split(&mut out, n);
        rest = tail;
    }
    let qs = quintets(rest)?;
    unpack(&mut out, &qs);
    Some(out)
}
