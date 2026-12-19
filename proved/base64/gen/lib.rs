// Generated from src/lib.rt by tools/strip_contracts.py, without its contracts. Do not edit.
//! Base64, as jq's `@base64` and `@base64d` read and write it.

#![allow(unused_labels)]

/// Why jq's `@base64d` refuses its input.
#[derive(Clone, Copy)]
pub enum Error {
    /// A byte before the first `=` is not in the alphabet.
    Invalid,
    /// A lone sextet is left over at the end.
    Trailing,
}

const ALPHABET: [u8; 64] = *b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[inline]
fn push_symbol(out: &mut String, v: u8)
{
    out.push(ALPHABET[(v % 64) as usize] as char);
}

/// The padded base64 of `data`.
#[inline]
pub fn encode(data: &[u8]) -> String
{
    let mut out = String::with_capacity((data.len() / 3 * 4).saturating_add(4));
    let mut rest = data;
    'groups: while let [a, b, c, tail @ ..] = rest {
        push_symbol(&mut out, *a / 4);
        push_symbol(&mut out, *a % 4 * 16 + *b / 16);
        push_symbol(&mut out, *b % 16 * 4 + *c / 64);
        push_symbol(&mut out, *c);
        rest = tail;
    }
    match rest {
        [a] => {
            push_symbol(&mut out, *a / 4);
            push_symbol(&mut out, *a % 4 * 16);
            out.push('=');
            out.push('=');
        }
        [a, b] => {
            push_symbol(&mut out, *a / 4);
            push_symbol(&mut out, *a % 4 * 16 + *b / 16);
            push_symbol(&mut out, *b % 16 * 4);
            out.push('=');
        }
        _ => {}
    }
    out
}

#[inline]
fn value(c: u8) -> Option<u32>
{
    match c {
        b'A'..=b'Z' => Some((c - b'A') as u32),
        b'a'..=b'z' => Some((c - b'a' + 26) as u32),
        b'0'..=b'9' => Some((c - b'0' + 52) as u32),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

const SEXTETS: [u8; 256] = [
    64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64,
    64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64,
    64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 62, 64, 64, 64, 63,
    52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 64, 64, 64, 64, 64, 64,
    64, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14,
    15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 64, 64, 64, 64, 64,
    64, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40,
    41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 64, 64, 64, 64, 64,
    64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64,
    64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64,
    64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64,
    64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64,
    64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64,
    64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64,
    64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64,
    64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64,
];

/// The sextet that `c` stands for, or 64 for a byte outside the alphabet.
#[inline]
fn sextet(c: u8) -> u32
{
    SEXTETS[c as usize] as u32
}

/// The bytes that jq's `@base64d` decodes from `data`.
#[inline]
pub fn decode(data: &[u8]) -> Result<Vec<u8>, Error>
{
    let mut out = Vec::with_capacity((data.len() / 4 * 3).saturating_add(3));
    let mut rest = data;
    // A table, not `value`'s ranges, since which range a symbol is in is a coin toss.
    'quads: while let [a, b, c, d, tail @ ..] = rest {
        let (va, vb, vc, vd) = (sextet(*a), sextet(*b), sextet(*c), sextet(*d));
        if va >= 64 || vb >= 64 || vc >= 64 || vd >= 64 {
            break;
        }
        let code = va * 262144 + vb * 4096 + vc * 64 + vd;
        out.push((code / 65536) as u8);
        out.push((code / 256 % 256) as u8);
        out.push((code % 256) as u8);
        rest = tail;
    }
    let mut code: u32 = 0;
    let mut n: usize = 0;
    'sextets: while let [c, tail @ ..] = rest {
        if *c == b'=' {
            break;
        }
        let Some(v) = value(*c) else { return Err(Error::Invalid) };
        code = code * 64 + v;
        n += 1;
        if n == 4 {
            out.push((code / 65536) as u8);
            out.push((code / 256 % 256) as u8);
            out.push((code % 256) as u8);
            n = 0;
            code = 0;
        }
        rest = tail;
    }
    match n {
        3 => {
            out.push((code / 1024) as u8);
            out.push((code / 4 % 256) as u8);
        }
        2 => out.push((code / 16) as u8),
        1 => return Err(Error::Trailing),
        _ => {}
    }
    Ok(out)
}
