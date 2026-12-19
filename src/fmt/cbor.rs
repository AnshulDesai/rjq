//! CBOR (RFC 8949) values, read and written as jaq does, with explicit stacks for deep nesting.

use crate::json;
use crate::value::{Map, Value};
use std::rc::Rc;

const EOF: &str = "failed to fill whole buffer";

fn syntax(at: usize) -> String {
    format!("lexing failed at byte {}", at)
}

enum Head {
    Pos(u64),
    Neg(u64),
    // Byte and text strings, arrays and maps: the length, or `None` for indefinite.
    Bytes(Option<u64>),
    Text(Option<u64>),
    Array(Option<u64>),
    Map(Option<u64>),
    Tag(u64),
    Simple(u8),
    Float(f64),
    Break,
}

fn head(d: &[u8], pos: &mut usize) -> Result<Head, String> {
    let start = *pos;
    if start >= d.len() {
        return Err(EOF.to_string());
    }
    let b = d[start];
    let major = b >> 5;
    let minor = b & 31;
    *pos += 1;
    let width = match minor {
        0..=23 => 0,
        24 => 1,
        25 => 2,
        26 => 4,
        27 => 8,
        31 => 0,
        _ => return Err(syntax(start)),
    };
    if d.len() - *pos < width {
        *pos = d.len();
        return Err(EOF.to_string());
    }
    let mut arg: u64 = if minor < 24 { minor as u64 } else { 0 };
    let mut k = 0;
    while k < width {
        arg = (arg << 8) | d[*pos + k] as u64;
        k += 1;
    }
    *pos += width;
    let len = if minor == 31 { None } else { Some(arg) };
    Ok(match major {
        0 | 1 | 6 if minor == 31 => return Err(syntax(start)),
        0 => Head::Pos(arg),
        1 => Head::Neg(arg),
        2 => Head::Bytes(len),
        3 => Head::Text(len),
        4 => Head::Array(len),
        5 => Head::Map(len),
        6 => Head::Tag(arg),
        _ => match minor {
            31 => Head::Break,
            25 => Head::Float(half(arg as u16)),
            26 => Head::Float(f32::from_bits(arg as u32) as f64),
            27 => Head::Float(f64::from_bits(arg)),
            _ => Head::Simple(arg as u8),
        },
    })
}

fn half(h: u16) -> f64 {
    let sign = if h >> 15 == 1 { -1.0 } else { 1.0 };
    let exp = ((h >> 10) & 31) as i32;
    let man = (h & 1023) as f64;
    if exp == 31 {
        if man == 0.0 {
            return sign * f64::INFINITY;
        }
        let bits = ((h as u64 >> 15) << 63) | (0x7ff << 52) | (((h & 1023) as u64) << 42);
        return f64::from_bits(bits);
    }
    if exp == 0 {
        return sign * man * (2.0f64).powi(-24);
    }
    sign * (1.0 + man / 1024.0) * (2.0f64).powi(exp - 15)
}

// A byte or text string's contents; each piece of a text string must be valid UTF-8 on its own.
fn string(d: &[u8], pos: &mut usize, text: bool, len: Option<u64>, at: usize) -> Result<Vec<u8>, String> {
    if let Some(n) = len {
        let mut out = Vec::new();
        piece(d, pos, text, n, at, &mut out)?;
        return Ok(out);
    }
    let mut out = Vec::new();
    let mut nested = 1;
    loop {
        let off = *pos;
        match head(d, pos)? {
            Head::Break if nested == 1 => return Ok(out),
            Head::Break => nested -= 1,
            Head::Bytes(None) if !text => nested += 1,
            Head::Text(None) if text => nested += 1,
            Head::Bytes(Some(n)) if !text => piece(d, pos, false, n, off, &mut out)?,
            Head::Text(Some(n)) if text => piece(d, pos, true, n, off, &mut out)?,
            _ => return Err(syntax(off)),
        }
    }
}

// One definite piece, read in 4096-byte blocks as jaq's decoder does, so errors come in the same order.
fn piece(d: &[u8], pos: &mut usize, text: bool, n: u64, at: usize, out: &mut Vec<u8>) -> Result<(), String> {
    let left = (d.len() - *pos) as u64;
    if !text {
        if n > left {
            *pos = d.len();
            return Err(EOF.to_string());
        }
        out.extend_from_slice(&d[*pos..*pos + n as usize]);
        *pos += n as usize;
        return Ok(());
    }
    let mut unread = n;
    // Bytes of a character cut off at the end of a block.
    let mut carry: Vec<u8> = Vec::new();
    while unread > 0 {
        let take = (4096 - carry.len() as u64).min(unread);
        if take > (d.len() - *pos) as u64 {
            *pos = d.len();
            return Err(EOF.to_string());
        }
        let mut block = std::mem::take(&mut carry);
        block.extend_from_slice(&d[*pos..*pos + take as usize]);
        *pos += take as usize;
        unread -= take;
        match std::str::from_utf8(&block) {
            Ok(_) => out.extend_from_slice(&block),
            Err(e) => {
                let ok = e.valid_up_to();
                if block.len() - ok > 3 {
                    return Err(syntax(at));
                }
                out.extend_from_slice(&block[..ok]);
                carry = block[ok..].to_vec();
            }
        }
    }
    if !carry.is_empty() {
        return Err(syntax(at));
    }
    Ok(())
}

// An integer: exact numbers stay plain, bigger ones keep their digits as jq keeps long literals.
fn integer(digits: &str, neg: bool) -> Value {
    if digits.len() <= 15 {
        let x: f64 = digits.parse().unwrap_or(0.0);
        return Value::num(if neg { -x } else { x });
    }
    let text = if neg { format!("-{}", digits) } else { digits.to_string() };
    match json::parse_one(&text) {
        Ok(v) => v,
        Err(_) => Value::Null,
    }
}

// The decimal digits of a big-endian unsigned integer, plus one if `succ`.
fn decimal(bytes: &[u8], succ: bool) -> String {
    let mut n: Vec<u8> = bytes.to_vec();
    if succ {
        let mut k = n.len();
        loop {
            if k == 0 {
                n.insert(0, 1);
                break;
            }
            k -= 1;
            if n[k] == 255 {
                n[k] = 0;
            } else {
                n[k] += 1;
                break;
            }
        }
    }
    let mut digits = Vec::new();
    let mut start = 0;
    while start < n.len() && n[start] == 0 {
        start += 1;
    }
    while start < n.len() {
        let mut rem: u32 = 0;
        let mut k = start;
        while k < n.len() {
            let cur = (rem << 8) | n[k] as u32;
            n[k] = (cur / 10) as u8;
            rem = cur % 10;
            k += 1;
        }
        digits.push(b'0' + rem as u8);
        while start < n.len() && n[start] == 0 {
            start += 1;
        }
    }
    if digits.is_empty() {
        digits.push(b'0');
    }
    digits.reverse();
    String::from_utf8(digits).unwrap_or_default()
}

enum Frame {
    Arr(Vec<Value>, Option<u64>),
    // The map, its pending key, and how many entries are left.
    Obj(Map, Option<Rc<String>>, Option<u64>),
}

fn cap(n: u64) -> usize {
    n.min(1024) as usize
}

/// The next value at `pos`, or `None` at the end of input.
pub fn next(d: &[u8], pos: &mut usize) -> Option<Result<Value, String>> {
    if *pos >= d.len() {
        return None;
    }
    Some(item(d, pos))
}

fn item(d: &[u8], pos: &mut usize) -> Result<Value, String> {
    let mut stack: Vec<Frame> = Vec::new();
    loop {
        let at = *pos;
        let mut v = match head(d, pos)? {
            Head::Pos(n) => integer(&n.to_string(), false),
            Head::Neg(n) => integer(&(n as u128 + 1).to_string(), true),
            Head::Bytes(len) => Value::bytes(string(d, pos, false, len, at)?),
            Head::Text(len) => Value::string(json::utf8_lossy(string(d, pos, true, len, at)?)),
            Head::Array(Some(0)) => Value::arr(Vec::new()),
            Head::Map(Some(0)) => Value::obj(Map::new()),
            Head::Array(len) => {
                stack.push(Frame::Arr(Vec::with_capacity(cap(len.unwrap_or(0))), len));
                continue;
            }
            Head::Map(len) => {
                stack.push(Frame::Obj(Map::with_capacity(cap(len.unwrap_or(0))), None, len));
                continue;
            }
            Head::Tag(t @ (2 | 3)) => {
                let bytes = match head(d, pos)? {
                    Head::Bytes(len) => string(d, pos, false, len, *pos)?,
                    _ => return Err(syntax(*pos)),
                };
                integer(&decimal(&bytes, t == 3), t == 3)
            }
            // Other tags only annotate the item after them.
            Head::Tag(_) => {
                if *pos >= d.len() {
                    return Err(EOF.to_string());
                }
                if d[*pos] == 0xff {
                    return Err("unexpected break".to_string());
                }
                continue;
            }
            Head::Simple(20) => Value::False,
            Head::Simple(21) => Value::True,
            Head::Simple(22) | Head::Simple(23) => Value::Null,
            Head::Simple(s) => return Err(format!("unsupported simple value: {}", s)),
            Head::Float(x) => Value::num(x),
            Head::Break => match stack.pop() {
                Some(Frame::Arr(items, None)) => Value::arr(items),
                Some(Frame::Obj(m, None, None)) => Value::obj(m),
                _ => return Err("unexpected break".to_string()),
            },
        };
        // Hands the finished value to its container, closing every container it fills.
        loop {
            match stack.last_mut() {
                None => return Ok(v),
                Some(Frame::Arr(items, left)) => {
                    items.push(v);
                    if let Some(n) = left {
                        *n -= 1;
                        if *n == 0 {
                            if let Some(Frame::Arr(items, _)) = stack.pop() {
                                v = Value::arr(items);
                                continue;
                            }
                        }
                    }
                    break;
                }
                Some(Frame::Obj(m, key, left)) => {
                    match key.take() {
                        None => {
                            *key = Some(super::key_of(v));
                            break;
                        }
                        Some(k) => m.insert(k, v),
                    }
                    if let Some(n) = left {
                        *n -= 1;
                        if *n == 0 {
                            if let Some(Frame::Obj(m, _, _)) = stack.pop() {
                                v = Value::obj(m);
                                continue;
                            }
                        }
                    }
                    break;
                }
            }
        }
    }
}

fn put_head(major: u8, n: u64, out: &mut Vec<u8>) {
    let m = major << 5;
    if n < 24 {
        out.push(m | n as u8);
    } else if n <= 0xff {
        out.push(m | 24);
        out.push(n as u8);
    } else if n <= 0xffff {
        out.push(m | 25);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else if n <= 0xffff_ffff {
        out.push(m | 26);
        out.extend_from_slice(&(n as u32).to_be_bytes());
    } else {
        out.push(m | 27);
        out.extend_from_slice(&n.to_be_bytes());
    }
}

// The f16 bits of `x`, if f16 holds it exactly.
fn to_half(x: f64) -> Option<u16> {
    let bits = x.to_bits();
    let sign = ((bits >> 63) as u16) << 15;
    if x.is_nan() {
        let man = bits & ((1 << 52) - 1);
        if man & ((1 << 42) - 1) != 0 {
            return None;
        }
        return Some(sign | 0x7c00 | (man >> 42) as u16);
    }
    if x.is_infinite() {
        return Some(sign | 0x7c00);
    }
    if x == 0.0 {
        return Some(sign);
    }
    let a = x.abs();
    let e = ((bits >> 52) & 0x7ff) as i32 - 1023;
    if (-14..=15).contains(&e) {
        let man = bits & ((1 << 52) - 1);
        if man & ((1 << 42) - 1) != 0 {
            return None;
        }
        return Some(sign | (((e + 15) as u16) << 10) | (man >> 42) as u16);
    }
    // Subnormal halves are multiples of 2^-24 below 2^-14.
    let m = a * (2.0f64).powi(24);
    if e < -14 && m.fract() == 0.0 && m < 1024.0 {
        return Some(sign | m as u16);
    }
    None
}

fn put_float(x: f64, out: &mut Vec<u8>) {
    if let Some(h) = to_half(x) {
        out.push(0xf9);
        out.extend_from_slice(&h.to_be_bytes());
        return;
    }
    let f = x as f32;
    if !x.is_nan() && (f as f64).to_bits() == x.to_bits() {
        out.push(0xfa);
        out.extend_from_slice(&f.to_bits().to_be_bytes());
        return;
    }
    out.push(0xfb);
    out.extend_from_slice(&x.to_bits().to_be_bytes());
}

// Big-endian bytes of a decimal digit string, minus one if `pred` (the string is above zero).
fn be_bytes(digits: &str, pred: bool) -> Vec<u8> {
    let mut d: Vec<u8> = Vec::with_capacity(digits.len());
    for c in digits.bytes() {
        d.push(c - b'0');
    }
    if pred {
        let mut k = d.len();
        while k > 0 {
            k -= 1;
            if d[k] == 0 {
                d[k] = 9;
            } else {
                d[k] -= 1;
                break;
            }
        }
    }
    let mut out = Vec::new();
    let mut start = 0;
    while start < d.len() && d[start] == 0 {
        start += 1;
    }
    while start < d.len() {
        let mut rem: u32 = 0;
        let mut k = start;
        while k < d.len() {
            let cur = rem * 10 + d[k] as u32;
            d[k] = (cur / 256) as u8;
            rem = cur % 256;
            k += 1;
        }
        out.push(rem as u8);
        while start < d.len() && d[start] == 0 {
            start += 1;
        }
    }
    out.reverse();
    out
}

// A number is an integer when rjq would print it without a point or exponent, as jaq treats literals.
fn put_number(v: &Value, out: &mut Vec<u8>) {
    let x = v.as_f64().unwrap_or(0.0);
    if !x.is_finite() || (x == 0.0 && x.is_sign_negative()) {
        put_float(x, out);
        return;
    }
    let mut s = String::new();
    json::dump_number(v, &mut s);
    if s.contains(['.', 'e', 'E']) {
        put_float(x, out);
        return;
    }
    let neg = s.starts_with('-');
    let digits = if neg { &s[1..] } else { &s[..] };
    // Like jaq, integers outside i64 become bignums.
    match digits.parse::<u64>() {
        Ok(n) if !neg && n <= i64::MAX as u64 => put_head(0, n, out),
        Ok(0) => put_head(0, 0, out),
        Ok(n) if neg && n <= 1 << 63 => put_head(1, n - 1, out),
        _ => {
            let b = be_bytes(digits, neg);
            out.push(if neg { 0xc3 } else { 0xc2 });
            put_head(2, b.len() as u64, out);
            out.extend_from_slice(&b);
        }
    }
}

fn put_text(s: &str, out: &mut Vec<u8>) {
    put_head(3, s.len() as u64, out);
    out.extend_from_slice(s.as_bytes());
}

/// Appends `v` as one CBOR item, with definite lengths.
pub fn write(v: &Value, out: &mut Vec<u8>) {
    // Containers being written, with the index of their next member.
    let mut stack: Vec<(&Value, usize)> = Vec::new();
    let mut cur = Some(v);
    loop {
        if let Some(x) = cur.take() {
            match x {
                Value::Null => out.push(0xf6),
                Value::False => out.push(0xf4),
                Value::True => out.push(0xf5),
                Value::Arr(a) => {
                    put_head(4, a.len() as u64, out);
                    stack.push((x, 0));
                }
                Value::Obj(m) => {
                    put_head(5, m.len() as u64, out);
                    stack.push((x, 0));
                }
                Value::Bytes(b) => {
                    put_head(2, b.len() as u64, out);
                    out.extend_from_slice(b);
                }
                _ => match x.as_str() {
                    Some(s) => put_text(s, out),
                    None => put_number(x, out),
                },
            }
        }
        let top = match stack.last_mut() {
            Some(t) => t,
            None => return,
        };
        match top.0 {
            Value::Arr(a) if top.1 < a.len() => {
                cur = Some(&a[top.1]);
                top.1 += 1;
            }
            Value::Obj(m) if top.1 < m.len() => {
                let (k, val) = &m.entries()[top.1];
                put_text(k, out);
                cur = Some(val);
                top.1 += 1;
            }
            _ => {
                stack.pop();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(b: &[u8]) -> String {
        let mut pos = 0;
        let mut out = String::new();
        while let Some(r) = next(b, &mut pos) {
            match r {
                Ok(v) => out.push_str(&json::to_json(&v)),
                Err(e) => {
                    out.push_str(&e);
                    break;
                }
            }
            out.push(' ');
        }
        out
    }

    fn enc(s: &str) -> Vec<u8> {
        let mut out = Vec::new();
        write(&json::parse_one(s).unwrap(), &mut out);
        out
    }

    #[test]
    fn reads_rfc_examples() {
        assert_eq!(read(b"\x82\x61\x61\xa1\x61\x62\x61\x63"), "[\"a\",{\"b\":\"c\"}] ");
        assert_eq!(read(b"\x1b\xff\xff\xff\xff\xff\xff\xff\xff"), "18446744073709551615 ");
        assert_eq!(read(b"\x3b\xff\xff\xff\xff\xff\xff\xff\xff"), "-18446744073709551616 ");
        assert_eq!(read(b"\xc2\x49\x01\x00\x00\x00\x00\x00\x00\x00\x00"), "18446744073709551616 ");
        assert_eq!(read(b"\xf9\x3e\x00\xf9\x00\x01\xfa\x47\xc3\x50\x00"), "1.5 5.960464477539063e-08 100000 ");
        assert_eq!(read(b"\x9f\x01\x82\x02\x03\xff\xbf\x61\x61\x01\xff"), "[1,[2,3]] {\"a\":1} ");
        assert_eq!(read(b"\x7f\x62\x73\x74\x61\x72\xff"), "\"str\" ");
        assert_eq!(read(b"\xa1\x01\x02"), "{\"1\":2} ");
    }

    #[test]
    fn reports_errors() {
        assert_eq!(read(b"\x19\x01"), EOF);
        assert_eq!(read(b"\x1c"), "lexing failed at byte 0");
        assert_eq!(read(b"\x01\xff"), "1 unexpected break");
        assert_eq!(read(b"\x63\xff\xfe\xfd"), "lexing failed at byte 0");
        assert_eq!(read(b"\xf8\x10"), "unsupported simple value: 16");
    }

    #[test]
    fn writes_like_jaq() {
        assert_eq!(enc("[1, 1.0, 1.5, 100000000000000000000, -1]"), b"\x85\x01\xf9\x3c\x00\xf9\x3e\x00\xc2\x49\x05\x6b\xc7\x5e\x2d\x63\x10\x00\x00\x20");
        assert_eq!(enc("{\"a\":[null,true,false]}"), b"\xa1\x61\x61\x83\xf6\xf5\xf4");
        assert_eq!(enc("-100000000000000000000"), b"\xc3\x49\x05\x6b\xc7\x5e\x2d\x63\x0f\xff\xff");
        assert_eq!(enc("0.1"), b"\xfb\x3f\xb9\x99\x99\x99\x99\x99\x9a");
    }
}
