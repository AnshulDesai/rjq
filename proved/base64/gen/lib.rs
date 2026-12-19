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

/// The bytes that jq's `@base64d` decodes from `data`.
#[inline]
pub fn decode(data: &[u8]) -> Result<Vec<u8>, Error>
{
    let mut out = Vec::with_capacity((data.len() / 4 * 3).saturating_add(3));
    let mut code: u32 = 0;
    let mut n: usize = 0;
    let mut rest = data;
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
