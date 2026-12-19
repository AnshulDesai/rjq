mod bessel;
#[cfg(test)]
mod dec_tests;
mod erf;
mod gamma;
mod glibc;
mod glibc_atrig;
mod glibc_exp;
mod glibc_hyp;
mod glibc_log;
mod glibc_trig;
pub(crate) mod libm;
mod math;
mod ryu;
mod ryu_table;
#[cfg(test)]
mod tests;

pub use math::*;

use std::cmp::Ordering;

/// A JSON number: its double value, plus the source literal when jq 1.8.1 would keep it.
/// `literal` is decNumber's canonical text (`1.000`, `1E+2`, `Infinity`); print it with `format_number`.
#[derive(Clone, Debug, PartialEq)]
pub struct Number {
    pub value: f64,
    pub literal: Option<LitText>,
}

/// A literal's text, kept inline when short so a parsed number costs one allocation.
#[derive(Clone)]
pub enum LitText {
    Inline(u8, [u8; 22]),
    Heap(Box<str>),
}

impl LitText {
    pub fn new(s: &str) -> LitText {
        if s.len() <= 22 {
            let mut b = [0u8; 22];
            b[..s.len()].copy_from_slice(s.as_bytes());
            LitText::Inline(s.len() as u8, b)
        } else {
            LitText::Heap(s.into())
        }
    }
}

impl From<String> for LitText {
    fn from(s: String) -> LitText {
        LitText::new(&s)
    }
}

impl std::ops::Deref for LitText {
    type Target = str;
    fn deref(&self) -> &str {
        match self {
            // Built only from &str, so the bytes are UTF-8.
            LitText::Inline(n, b) => std::str::from_utf8(&b[..*n as usize]).unwrap_or(""),
            LitText::Heap(s) => s,
        }
    }
}

impl PartialEq for LitText {
    fn eq(&self, other: &LitText) -> bool {
        **self == **other
    }
}

impl std::fmt::Debug for LitText {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{:?}", &**self)
    }
}

/// A parsed number token: `Short` when its kept literal is exactly what `format_f64` prints.
pub enum Token {
    Short(f64, Shape),
    Kept(Number),
}

/// How a `Short` number prints: `digits` significant digits (0 when unknown) with the decimal
/// point `point` places after the first one, as format_f64's decpt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub digits: u8,
    pub point: i8,
}

/// A shape that leaves printing to the general shortest-digits path.
pub const ANY_SHAPE: Shape = Shape { digits: 0, point: 0 };

const POW10: [f64; 23] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18, 1e19, 1e20,
    1e21, 1e22,
];

/// `-?(0|[1-9][0-9]*)(\.[0-9]+)?` with at most 17 significant digits and no exponent, whose
/// canonical decNumber text is the token itself: parsed without building a Decimal.
fn simple_number(t: &[u8]) -> Option<Token> {
    let mut i = 0;
    let neg = t.first() == Some(&b'-');
    if neg {
        i = 1;
    }
    let int_start = i;
    // m holds the digits from the first nonzero one; sig counts them.
    let mut m: u64 = 0;
    let mut sig = 0usize;
    while i < t.len() && t[i].is_ascii_digit() {
        add_digit(t[i], &mut m, &mut sig);
        i += 1;
    }
    let int_len = i - int_start;
    if int_len == 0 || (int_len > 1 && t[int_start] == b'0') {
        return None;
    }
    let mut frac_len = 0;
    if i < t.len() {
        if t[i] != b'.' {
            return None;
        }
        i += 1;
        let f = i;
        while i < t.len() && t[i].is_ascii_digit() {
            add_digit(t[i], &mut m, &mut sig);
            i += 1;
        }
        frac_len = i - f;
        if frac_len == 0 || i != t.len() {
            return None;
        }
    }
    // The adjusted exponent decNumber uses to choose plain notation.
    let ae = sig.max(1) as i64 - frac_len as i64 - 1;
    if sig > 17 || ae < -6 {
        return None;
    }
    if sig == 0 {
        let value = if neg { -0.0 } else { 0.0 };
        if frac_len == 0 {
            return Some(Token::Short(value, ANY_SHAPE));
        }
        return Some(Token::Kept(Number { value, literal: Some(LitText::new(std::str::from_utf8(t).ok()?)) }));
    }
    // Exact operands, so the one division rounds correctly.
    let mag = if m <= 1 << 53 && frac_len < POW10.len() {
        m as f64 / POW10[frac_len]
    } else if frac_len == 0 {
        m as f64
    } else if frac_len < 20 {
        div_pow10(m, frac_len)
    } else {
        std::str::from_utf8(t).ok()?.parse::<f64>().ok()?.abs()
    };
    let value = if neg { -mag } else { mag };
    if prints_as_double(m, frac_len, sig, mag, t[t.len() - 1]) {
        // A fraction ends in a nonzero digit, so all sig digits print; integers take push_f64's own path.
        let shape = if frac_len == 0 { ANY_SHAPE } else { Shape { digits: sig as u8, point: (sig as i64 - frac_len as i64) as i8 } };
        return Some(Token::Short(value, shape));
    }
    Some(Token::Kept(Number { value, literal: Some(LitText::new(std::str::from_utf8(t).ok()?)) }))
}

/// A token `simple_number` takes, as digits `m` with the last `frac` after the point (zero-padded).
/// jq prints each such token as itself, so it needs no double until arithmetic asks for one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dec {
    pub m: u64,
    pub frac: u8,
    pub neg: bool,
}

/// The `Dec` for a token `simple_number` takes, or None for anything else.
pub fn scan_dec(t: &[u8]) -> Option<Dec> {
    match scan_dec_at(t, 0) {
        Some((d, end)) if end == t.len() => Some(d),
        _ => None,
    }
}

/// The longest `-?digits(.digits)?` at `b[s..]` as a `Dec` and where it ends, when simple_number
/// would take it as a whole token.
pub fn scan_dec_at(b: &[u8], s: usize) -> Option<(Dec, usize)> {
    let n = b.len();
    let neg = s < n && b[s] == b'-';
    let start = s + neg as usize;
    // Past 19 significant digits m wraps, but those are refused below.
    let (mut m, mut i) = digit_run(b, start, 0);
    let int_len = i - start;
    if int_len == 0 || (int_len > 1 && b[start] == b'0') {
        return None;
    }
    let zero_int = b[start] == b'0';
    // Zero digits before the first nonzero one.
    let mut lz = zero_int as usize;
    let mut frac = 0;
    if i < n && b[i] == b'.' {
        let f = i + 1;
        let (m2, j) = digit_run(b, f, m);
        if j == f {
            return None;
        }
        if zero_int {
            let mut k = f;
            while k < j && b[k] == b'0' {
                k += 1;
            }
            lz += k - f;
        }
        frac = j - f;
        m = m2;
        i = j;
    }
    let sig = int_len + frac - lz;
    // The same limits as simple_number: 17 significant digits, adjusted exponent -6 or more.
    if sig > 17 || (sig.max(1) as i64 - frac as i64 - 1) < -6 {
        return None;
    }
    Some((Dec { m, frac: frac as u8, neg }, i))
}

// Adds the digits from b[i] on to m, eight at a time while it can; returns m and where they end.
fn digit_run(b: &[u8], mut i: usize, mut m: u64) -> (u64, usize) {
    while i + 8 <= b.len() {
        let mut w = [0u8; 8];
        w.copy_from_slice(&b[i..i + 8]);
        let v = u64::from_le_bytes(w);
        // Every byte in '0'..='9'.
        if (v.wrapping_add(0x4646_4646_4646_4646) | v.wrapping_sub(0x3030_3030_3030_3030)) & 0x8080_8080_8080_8080 != 0 {
            break;
        }
        m = m.wrapping_mul(100_000_000).wrapping_add(eight_digits(v));
        i += 8;
    }
    while i < b.len() {
        let d = b[i].wrapping_sub(b'0');
        if d > 9 {
            break;
        }
        m = m.wrapping_mul(10).wrapping_add(d as u64);
        i += 1;
    }
    (m, i)
}

// The value of eight ASCII digits, first digit in the low byte.
fn eight_digits(v: u64) -> u64 {
    let v = v - 0x3030_3030_3030_3030;
    let v = v * 10 + (v >> 8);
    let a = (v & 0x0000_00ff_0000_00ff).wrapping_mul(100 + (1_000_000 << 32));
    let b = ((v >> 16) & 0x0000_00ff_0000_00ff).wrapping_mul(1 + (10_000 << 32));
    (a.wrapping_add(b) >> 32) as u32 as u64
}

/// The double jq reads for a `Dec`, computed as `simple_number` does.
pub fn dec_f64(d: Dec) -> f64 {
    let frac = d.frac as usize;
    let mag = if d.m <= 1 << 53 && frac < POW10.len() {
        d.m as f64 / POW10[frac]
    } else if frac == 0 {
        d.m as f64
    } else if frac < 20 {
        div_pow10(d.m, frac)
    } else {
        let mut buf = [0u8; 48];
        let t = dec_text(Dec { neg: false, ..d }, &mut buf);
        std::str::from_utf8(t).ok().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0)
    };
    if d.neg { -mag } else { mag }
}

/// The token text of a `Dec`, which is also what jq prints for it.
pub fn dec_text(d: Dec, buf: &mut [u8; 48]) -> &[u8] {
    let mut ds = [0u8; 24];
    let s = digits(d.m, &mut ds);
    let frac = d.frac as usize;
    let mut k = 0;
    if d.neg {
        buf[0] = b'-';
        k = 1;
    }
    if frac == 0 {
        buf[k..k + s.len()].copy_from_slice(s);
        return &buf[..k + s.len()];
    }
    if s.len() > frac {
        let int = s.len() - frac;
        buf[k..k + int].copy_from_slice(&s[..int]);
        buf[k + int] = b'.';
        buf[k + int + 1..k + s.len() + 1].copy_from_slice(&s[int..]);
        return &buf[..k + s.len() + 1];
    }
    // "0." then zeros up to the digits.
    buf[k] = b'0';
    buf[k + 1] = b'.';
    k += 2;
    let z = frac - s.len();
    for b in &mut buf[k..k + z] {
        *b = b'0';
    }
    k += z;
    buf[k..k + s.len()].copy_from_slice(s);
    &buf[..k + s.len()]
}

/// Appends what jq prints for a `Dec`: its token.
pub fn push_dec(d: Dec, out: &mut String) {
    let mut buf = [0u8; 48];
    out.push_str(std::str::from_utf8(dec_text(d, &mut buf)).unwrap_or(""));
}

/// A `Dec` as a kept literal, for comparison with other literals.
pub fn dec_number(d: Dec) -> Number {
    let mut buf = [0u8; 48];
    let lit = LitText::new(std::str::from_utf8(dec_text(d, &mut buf)).unwrap_or("0"));
    Number { value: dec_f64(d), literal: Some(lit) }
}

/// Whether a `Dec`'s digits are, as a decimal, its double's shortest form: an exact integer, or a
/// fraction of at most 15 digits ending in a nonzero one. Equal doubles of such numbers are equal in jq's order.
pub fn dec_plain_order(d: Dec) -> bool {
    if d.frac == 0 {
        d.m <= 1 << 53
    } else {
        d.m < POW10_U64[15] && d.m % 10 != 0
    }
}

/// Unary minus on a `Dec`, as jq does it on the literal: zero loses its sign.
pub fn dec_negate(d: Dec) -> Dec {
    Dec { neg: !d.neg && d.m != 0, ..d }
}

/// The exact order of two `Dec`s, which is jq's order on these literals: their doubles first
/// and, when those tie, their decimals, and rounding to double never swaps two decimals.
pub fn cmp_dec(a: Dec, b: Dec) -> Ordering {
    let na = a.neg && a.m != 0;
    let nb = b.neg && b.m != 0;
    match (na, nb) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => cmp_dec_mag(a, b),
        (true, true) => cmp_dec_mag(b, a),
    }
}

fn cmp_dec_mag(a: Dec, b: Dec) -> Ordering {
    if a.m == 0 || b.m == 0 {
        return (a.m != 0).cmp(&(b.m != 0));
    }
    let la = a.m.ilog10() + 1;
    let lb = b.m.ilog10() + 1;
    // Digits before the point, counting from the first nonzero one.
    let ea = la as i32 - a.frac as i32;
    let eb = lb as i32 - b.frac as i32;
    if ea != eb {
        return ea.cmp(&eb);
    }
    // At most 17 digits each, so both scale to 17 digits within a u64.
    (a.m * POW10_U64[17 - la as usize]).cmp(&(b.m * POW10_U64[17 - lb as usize]))
}

/// `m / 10^f` rounded to nearest even, for `2^53 < m < 2^57` and `f < 20`, by exact integer division.
fn div_pow10(m: u64, f: usize) -> f64 {
    let p = 10u64.pow(f as u32);
    let bits = |x: u128| 128 - x.leading_zeros() as i32;
    // Scaled so the quotient has 56 or 57 bits: 53 to keep, a rounding bit and more.
    let s = 56 + bits(p as u128) - bits(m as u128);
    let num = (m as u128) << s;
    let q = num / p as u128;
    let rem = num % p as u128;
    let qb = bits(q);
    let drop = qb - 53;
    let mut mant = (q >> drop) as u64;
    let half = 1u128 << (drop - 1);
    let low = q & ((1u128 << drop) - 1);
    if low > half || (low == half && (rem != 0 || mant & 1 == 1)) {
        mant += 1;
    }
    // A carry to 2^53 is still exact as a double.
    let e = qb - 53 - s;
    mant as f64 * f64::from_bits(((1023 + e) as u64) << 52)
}

fn add_digit(c: u8, m: &mut u64, sig: &mut usize) {
    let d = (c - b'0') as u64;
    if *sig > 0 || d != 0 {
        *sig += 1;
        if *sig <= 19 {
            *m = *m * 10 + d;
        }
    }
}

/// Whether `format_f64` of a nonzero simple token's value (`m` scaled by `frac_len`) gives the token back.
fn prints_as_double(m: u64, frac_len: usize, sig: usize, mag: f64, last: u8) -> bool {
    if frac_len > 0 && last == b'0' {
        return false;
    }
    // format_f64's decimal point place is sig - frac_len, trailing zeros or not; below -3 it uses an exponent.
    if (sig as i64) - (frac_len as i64) <= -4 {
        return false;
    }
    // Up to 15 digits always survive a round trip through a double, so they are the shortest form.
    if sig <= 15 {
        return true;
    }
    let mut mt = m;
    let mut e = -(frac_len as i32);
    while mt % 10 == 0 {
        mt /= 10;
        e += 1;
    }
    // More than 15 trailing zeros also print with an exponent.
    if e > 15 {
        return false;
    }
    if frac_len > 0 {
        if let Some(b) = shortest_is(mag, m, sig as i32, sig as i32 - frac_len as i32) {
            return b;
        }
    }
    let (mut m2, mut e2) = ryu::shortest(mag);
    while m2 % 10 == 0 {
        m2 /= 10;
        e2 += 1;
    }
    m2 == mt && e2 == e
}

// Whether the n digits t, with the decimal point `point` places after the first, are the shortest
// form of a, decided exactly from its bits; None for boundary and out-of-range cases, left to ryu.
fn shortest_is(a: f64, t: u64, n: i32, point: i32) -> Option<bool> {
    let k = n - point;
    if !(1..20).contains(&k) || !a.is_normal() {
        return None;
    }
    let bits = a.to_bits();
    let be = (bits >> 52) as i32;
    let mant = (bits & ((1u64 << 52) - 1)) | (1u64 << 52);
    let sh = 1075 - be;
    if sh <= 2 || sh > 70 {
        return None;
    }
    // t must be the n-digit decimal nearest a.
    let prod = (mant as u128) * (POW10_U64[k as usize] as u128);
    let rem = prod & ((1u128 << sh) - 1);
    let half = 1u128 << (sh - 1);
    if rem == half {
        return None;
    }
    let near = (prod >> sh) + (rem > half) as u128;
    if near != t as u128 {
        return Some(false);
    }
    // And no decimal with fewer digits may lie in a's rounding interval; all in units of 2^-(sh+2).
    let unit = POW10_U64[(k - 1) as usize] as u128;
    let p4 = ((mant as u128) * unit) << 2;
    let hi = 2 * unit;
    let lo = if mant == 1u64 << 52 && be > 1 { unit } else { 2 * unit };
    let d = p4 >> (sh + 2);
    let mut c = d;
    while c <= d + 1 {
        let c4 = c << (sh + 2);
        let (dist, bound) = if c4 >= p4 { (c4 - p4, hi) } else { (p4 - c4, lo) };
        if dist == bound {
            return None;
        }
        if dist < bound {
            return Some(false);
        }
        c += 1;
    }
    Some(true)
}

/// The kept-literal form of a `Value::Short` number, for exact comparison with other literals.
pub fn short_number(x: f64) -> Number {
    Number { value: x, literal: Some(LitText::from(format_f64(x))) }
}

// jq's decContext: DEC_INIT_BASE with digits cut so exponent arithmetic can't overflow 32 bits.
const PRECISION: i64 = 147_483_648;
const EMAX: i64 = 999_999_999;
const EMIN: i64 = -999_999_999;
const ETINY: i64 = EMIN - (PRECISION - 1);

/// A finite decimal or infinity as decNumber holds it: `digits` has no leading zeros except a lone `0`.
struct Decimal {
    neg: bool,
    inf: bool,
    digits: Vec<u8>,
    exp: i64,
}

enum Parsed {
    Nan,
    Num(Decimal),
}

fn ascii_eq_ignore_case(a: &[u8], b: &str) -> bool {
    a.len() == b.len() && a.eq_ignore_ascii_case(b.as_bytes())
}

/// decNumberFromString's grammar; `strict` narrows it to JSON's number syntax plus NaN and Infinity.
fn parse_decimal(text: &[u8], strict: bool) -> Option<Parsed> {
    let mut i = 0;
    let mut neg = false;
    if i < text.len() && (text[i] == b'-' || (!strict && text[i] == b'+')) {
        neg = text[i] == b'-';
        i += 1;
    }
    let body = &text[i..];
    if body.is_empty() {
        return None;
    }
    if !body[0].is_ascii_digit() && body[0] != b'.' {
        return parse_special(body, neg);
    }
    let mut digits: Vec<u8> = Vec::new();
    let mut frac_digits: i64 = 0;
    let mut seen_dot = false;
    let mut int_digits = 0usize;
    while i < text.len() {
        let c = text[i];
        if c.is_ascii_digit() {
            digits.push(c);
            if seen_dot {
                frac_digits += 1;
            } else {
                int_digits += 1;
            }
        } else if c == b'.' && !seen_dot {
            seen_dot = true;
        } else {
            break;
        }
        i += 1;
    }
    if digits.is_empty() {
        return None;
    }
    if strict {
        if int_digits == 0 || (seen_dot && frac_digits == 0) {
            return None;
        }
        if int_digits > 1 && digits[0] == b'0' {
            return None;
        }
    }
    let mut exp: i64 = 0;
    if i < text.len() {
        if text[i] != b'e' && text[i] != b'E' {
            return None;
        }
        i += 1;
        let mut nege = false;
        if i < text.len() && (text[i] == b'-' || text[i] == b'+') {
            nege = text[i] == b'-';
            i += 1;
        }
        if i >= text.len() {
            return None;
        }
        while i + 1 < text.len() && text[i] == b'0' {
            i += 1;
        }
        let first = i;
        let mut expa: i64 = 0;
        while i < text.len() {
            if !text[i].is_ascii_digit() {
                return None;
            }
            if i - first < 11 {
                expa = expa * 10 + (text[i] - b'0') as i64;
            }
            i += 1;
        }
        let len = i - first;
        if len > 10 || (len == 10 && text[first] > b'1') {
            expa = 2 * EMAX;
        }
        exp = if nege { -expa } else { expa };
    }
    exp -= frac_digits;
    let mut lead = 0;
    while lead + 1 < digits.len() && digits[lead] == b'0' {
        lead += 1;
    }
    digits.drain(..lead);
    let mut d = Decimal { neg, inf: false, digits, exp };
    finalize(&mut d);
    Some(Parsed::Num(d))
}

fn parse_special(body: &[u8], neg: bool) -> Option<Parsed> {
    if ascii_eq_ignore_case(body, "infinity") || ascii_eq_ignore_case(body, "inf") {
        return Some(Parsed::Num(Decimal { neg, inf: true, digits: vec![b'0'], exp: 0 }));
    }
    let mut rest = body;
    if !rest.is_empty() && (rest[0] == b's' || rest[0] == b'S') {
        rest = &rest[1..];
    }
    if rest.len() < 3 || !ascii_eq_ignore_case(&rest[..3], "nan") {
        return None;
    }
    // A payload is rejected unless it is all zeros, like jq's CVE-2024-53427 fix.
    for &c in &rest[3..] {
        if c != b'0' {
            return None;
        }
    }
    Some(Parsed::Nan)
}

fn is_zero(digits: &[u8]) -> bool {
    digits.len() == 1 && digits[0] == b'0'
}

/// Drops `drop` low digits, rounding half up as DEC_INIT_BASE does; `drop` may exceed the length.
fn round_half_up(digits: &[u8], drop: i64) -> Vec<u8> {
    let n = digits.len() as i64;
    if drop <= 0 {
        return digits.to_vec();
    }
    if drop > n {
        return vec![b'0'];
    }
    let keep = (n - drop) as usize;
    let up = digits[keep] >= b'5';
    let mut out: Vec<u8> = digits[..keep].to_vec();
    if up {
        increment(&mut out);
    }
    if out.is_empty() {
        out.push(b'0');
    }
    out
}

fn increment(out: &mut Vec<u8>) {
    let mut j = out.len();
    loop {
        if j == 0 {
            out.insert(0, b'1');
            return;
        }
        j -= 1;
        if out[j] == b'9' {
            out[j] = b'0';
        } else {
            out[j] += 1;
            return;
        }
    }
}

/// decFinalize for jq's base context: precision, subnormal clamping and overflow to infinity.
fn finalize(d: &mut Decimal) {
    let n = d.digits.len() as i64;
    if n > PRECISION {
        let drop = n - PRECISION;
        d.digits = round_half_up(&d.digits, drop);
        d.exp += drop;
        if d.digits.len() as i64 > PRECISION {
            d.digits.pop();
            d.exp += 1;
        }
    }
    let n = d.digits.len() as i64;
    if is_zero(&d.digits) {
        d.exp = d.exp.clamp(ETINY, EMAX);
        return;
    }
    if d.exp + n - 1 < EMIN && d.exp < ETINY {
        d.digits = round_half_up(&d.digits, ETINY - d.exp);
        d.exp = ETINY;
        return;
    }
    if d.exp + n - 1 > EMAX {
        d.inf = true;
        d.digits = vec![b'0'];
        d.exp = 0;
    }
}

/// decNumberToString: scientific notation unless the exponent is small.
fn decimal_to_string(d: &Decimal) -> String {
    let mut s = String::new();
    if d.neg {
        s.push('-');
    }
    if d.inf {
        s.push_str("Infinity");
        return s;
    }
    let n = d.digits.len() as i64;
    let ae = d.exp + n - 1;
    let digits = std::str::from_utf8(&d.digits).unwrap_or("0");
    if d.exp <= 0 && ae >= -6 {
        if d.exp == 0 {
            s.push_str(digits);
        } else if -d.exp < n {
            let point = (n + d.exp) as usize;
            s.push_str(&digits[..point]);
            s.push('.');
            s.push_str(&digits[point..]);
        } else {
            s.push_str("0.");
            for _ in 0..(-d.exp - n) {
                s.push('0');
            }
            s.push_str(digits);
        }
        return s;
    }
    s.push_str(&digits[..1]);
    if n > 1 {
        s.push('.');
        s.push_str(&digits[1..]);
    }
    s.push('E');
    s.push(if ae >= 0 { '+' } else { '-' });
    s.push_str(&ae.unsigned_abs().to_string());
    s
}

/// jq rounds to 17 digits (half even) before strtod, so long literals can round twice.
fn decimal_to_f64(d: &Decimal) -> f64 {
    let sign = if d.neg { -1.0 } else { 1.0 };
    if d.inf {
        return sign * f64::INFINITY;
    }
    if is_zero(&d.digits) {
        return sign * 0.0;
    }
    let mut digits: Vec<u8> = d.digits.clone();
    let mut exp = d.exp;
    if digits.len() > 17 {
        let rest = &d.digits[17..];
        let mut up = rest[0] > b'5';
        if rest[0] == b'5' {
            let mut tail_nonzero = false;
            for &c in &rest[1..] {
                if c != b'0' {
                    tail_nonzero = true;
                    break;
                }
            }
            up = tail_nonzero || (d.digits[16] - b'0') % 2 == 1;
        }
        exp += (digits.len() - 17) as i64;
        digits.truncate(17);
        if up {
            increment(&mut digits);
        }
    }
    let ae = exp + digits.len() as i64 - 1;
    if ae > 400 {
        return sign * f64::INFINITY;
    }
    if ae < -400 {
        return sign * 0.0;
    }
    let mut text = String::from_utf8(digits).unwrap_or_default();
    text.push('e');
    text.push_str(&exp.to_string());
    sign * text.parse::<f64>().unwrap_or(0.0)
}

fn number_from(p: Parsed) -> Number {
    match p {
        Parsed::Nan => Number { value: f64::NAN, literal: None },
        Parsed::Num(d) => Number { value: decimal_to_f64(&d), literal: Some(LitText::from(decimal_to_string(&d))) },
    }
}

/// Parses a JSON number token: JSON's grammar plus jq's NaN and Infinity extensions.
pub fn parse_json_number(text: &str) -> Option<Number> {
    scan_number(text.as_bytes(), true).map(token_number)
}

/// Parses a string the way jq's `tonumber` and program literals do (decNumber's full grammar).
pub fn tonumber(text: &str) -> Option<Number> {
    scan_number(text.as_bytes(), false).map(token_number)
}

/// `parse_json_number` when `strict`, else `tonumber`, without building a literal it doesn't need.
pub fn scan_number(text: &[u8], strict: bool) -> Option<Token> {
    if let Some(t) = simple_number(text) {
        return Some(t);
    }
    match parse_decimal(text, strict) {
        Some(p) => Some(Token::Kept(number_from(p))),
        None => None,
    }
}

fn token_number(t: Token) -> Number {
    match t {
        Token::Short(x, _) => short_number(x),
        Token::Kept(n) => n,
    }
}

/// A computed number, which never keeps a literal.
pub fn from_f64(x: f64) -> Number {
    Number { value: x, literal: None }
}

/// What jq prints for this number.
pub fn format_number(n: &Number) -> String {
    let mut out = String::new();
    push_number(n, &mut out);
    out
}

/// Appends `format_number(n)`.
pub fn push_number(n: &Number, out: &mut String) {
    match &n.literal {
        Some(lit) if !(n.value.is_infinite() && lit.ends_with("Infinity")) => out.push_str(lit),
        _ => push_f64(n.value, out),
    }
}

/// What jq prints for a computed double, as jvp_dtoa_fmt does after clamping infinities.
pub fn format_f64(x: f64) -> String {
    let mut out = String::new();
    push_f64(x, &mut out);
    out
}

/// Appends `format_f64(x)`.
pub fn push_f64(x: f64, out: &mut String) {
    if x.is_nan() {
        out.push_str("null");
        return;
    }
    let x = x.clamp(-f64::MAX, f64::MAX);
    if x.is_sign_negative() {
        out.push('-');
    }
    if x == 0.0 {
        out.push('0');
        return;
    }
    let a = x.abs();
    let mut buf = [0u8; 24];
    // Integers up to 2^53 have at most 16 digits, so they always print plain.
    if a <= 9007199254740992.0 && a.fract() == 0.0 {
        push_ascii(digits(a as u64, &mut buf), out);
        return;
    }
    let (mut m, mut e) = ryu::shortest(a);
    while m % 10 == 0 {
        m /= 10;
        e += 1;
    }
    let s = digits(m, &mut buf);
    let decpt = e + s.len() as i32;
    emit(s, decpt, out);
}

/// Appends `format_f64(x)` for a `Short` of this shape, finding its digits without a shortest search.
pub fn push_short(x: f64, shape: Shape, out: &mut String) {
    let t = match shape_digits(x.abs(), shape) {
        Some(t) => t,
        None => return push_f64(x, out),
    };
    if x.is_sign_negative() {
        out.push('-');
    }
    let mut buf = [0u8; 24];
    emit(digits(t, &mut buf), shape.point as i32, out);
}

const POW10_U64: [u64; 20] = [
    1, 10, 100, 1000, 10000, 100000, 1000000, 10000000, 100000000, 1000000000, 10000000000, 100000000000,
    1000000000000, 10000000000000, 100000000000000, 1000000000000000, 10000000000000000, 100000000000000000,
    1000000000000000000, 10000000000000000000,
];

// The shortest digits of `a` are its digits rounded to `shape.digits` places, computed exactly from
// the double's bits; None when out of this method's range or when the result doesn't fit the shape.
fn shape_digits(a: f64, shape: Shape) -> Option<u64> {
    let n = shape.digits as i32;
    let k = n - shape.point as i32;
    if n == 0 || n > 17 || !(0..20).contains(&k) || !a.is_normal() {
        return None;
    }
    let bits = a.to_bits();
    let mant = (bits & ((1u64 << 52) - 1)) | (1u64 << 52);
    let sh = 1075 - ((bits >> 52) as i32);
    if sh <= 0 || sh > 120 {
        return None;
    }
    let prod = (mant as u128) * (POW10_U64[k as usize] as u128);
    let mut t = prod >> sh;
    let rem = prod & ((1u128 << sh) - 1);
    let half = 1u128 << (sh - 1);
    if rem > half || (rem == half && t & 1 == 1) {
        t += 1;
    }
    let t = t as u64;
    if t < POW10_U64[(n - 1) as usize] || t >= POW10_U64[n as usize] || t % 10 == 0 {
        return None;
    }
    Some(t)
}

// format_f64's notation for digits `s` with the decimal point `decpt` places after the first.
fn emit(s: &[u8], decpt: i32, out: &mut String) {
    let n = s.len() as i32;
    if decpt <= -4 || decpt > n + 15 {
        push_ascii(&s[..1], out);
        if n > 1 {
            out.push('.');
            push_ascii(&s[1..], out);
        }
        out.push('e');
        let x = decpt - 1;
        out.push(if x < 0 { '-' } else { '+' });
        let a = x.unsigned_abs();
        if a < 10 {
            out.push('0');
        }
        out.push_str(&a.to_string());
    } else if decpt <= 0 {
        out.push_str("0.");
        for _ in 0..(-decpt) {
            out.push('0');
        }
        push_ascii(s, out);
    } else if decpt >= n {
        push_ascii(s, out);
        for _ in 0..(decpt - n) {
            out.push('0');
        }
    } else {
        push_ascii(&s[..decpt as usize], out);
        out.push('.');
        push_ascii(&s[decpt as usize..], out);
    }
}

fn push_ascii(s: &[u8], out: &mut String) {
    out.extend(s.iter().map(|c| *c as char));
}

// The decimal digits of m, eight at a time, right-aligned in buf.
fn digits(m: u64, buf: &mut [u8; 24]) -> &[u8] {
    let n = if m == 0 { 1 } else { m.ilog10() as usize + 1 };
    let lo = m % 100_000_000;
    buf[16..24].copy_from_slice(&eight_ascii(lo as u32));
    if n > 8 {
        let rest = m / 100_000_000;
        buf[8..16].copy_from_slice(&eight_ascii((rest % 100_000_000) as u32));
        if n > 16 {
            buf[0..8].copy_from_slice(&eight_ascii((rest / 100_000_000) as u32));
        }
    }
    &buf[24 - n..]
}

// The eight decimal digits of x < 10^8, zero-padded, split lane-wise in one u64.
fn eight_ascii(x: u32) -> [u8; 8] {
    let x = x as u64;
    // Four digits per 32-bit lane, the first four in the low lane.
    let v = (x / 10_000) | ((x % 10_000) << 32);
    // Then two per 16-bit lane, then one per byte; each multiply divides every lane at once.
    let q = ((v * 10_486) >> 20) & 0x0000_007f_0000_007f;
    let v = ((v - q * 100) << 16) | q;
    let q = ((v * 103) >> 10) & 0x000f_000f_000f_000f;
    let v = ((v - q * 10) << 8) | q;
    (v + 0x3030_3030_3030_3030).to_le_bytes()
}

fn literal_decimal(lit: &str) -> Option<Decimal> {
    match parse_decimal(lit.as_bytes(), false) {
        Some(Parsed::Num(d)) => Some(d),
        _ => None,
    }
}

fn cmp_magnitude(a: &Decimal, b: &Decimal) -> Ordering {
    match (a.inf, b.inf) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        _ => {}
    }
    match (is_zero(&a.digits), is_zero(&b.digits)) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Less,
        (false, true) => return Ordering::Greater,
        _ => {}
    }
    let ae = a.exp + a.digits.len() as i64;
    let be = b.exp + b.digits.len() as i64;
    if ae != be {
        return ae.cmp(&be);
    }
    let len = a.digits.len().max(b.digits.len());
    for i in 0..len {
        let x = if i < a.digits.len() { a.digits[i] } else { b'0' };
        let y = if i < b.digits.len() { b.digits[i] } else { b'0' };
        if x != y {
            return x.cmp(&y);
        }
    }
    Ordering::Equal
}

fn cmp_decimal(a: &Decimal, b: &Decimal) -> Ordering {
    let za = !a.inf && is_zero(&a.digits);
    let zb = !b.inf && is_zero(&b.digits);
    let na = a.neg && !za;
    let nb = b.neg && !zb;
    match (na, nb) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => cmp_magnitude(a, b),
        (true, true) => cmp_magnitude(b, a),
    }
}

/// jvp_number_cmp: exact decimal order when both keep literals, double order otherwise (NaN above all).
fn number_cmp(a: &Number, b: &Number) -> Ordering {
    if let (Some(x), Some(y)) = (&a.literal, &b.literal) {
        if a.value < b.value {
            return Ordering::Less;
        }
        if a.value > b.value || x == y {
            return if a.value > b.value { Ordering::Greater } else { Ordering::Equal };
        }
        if let (Some(dx), Some(dy)) = (literal_decimal(x), literal_decimal(y)) {
            return cmp_decimal(&dx, &dy);
        }
    }
    cmp_f64(a.value, b.value)
}

/// jvp_number_cmp on plain doubles: any comparison involving NaN reports Greater.
pub fn cmp_f64(a: f64, b: f64) -> Ordering {
    if a < b {
        Ordering::Less
    } else if a == b {
        Ordering::Equal
    } else {
        Ordering::Greater
    }
}

/// jv_cmp's number order, used by sort and `<`: NaN sorts below every number, itself included.
pub fn compare(a: &Number, b: &Number) -> Ordering {
    if a.value.is_nan() {
        return Ordering::Less;
    }
    if b.value.is_nan() {
        return Ordering::Greater;
    }
    number_cmp(a, b)
}

/// jv_equal on numbers, used by `==`: NaN equals nothing, literals compare exactly.
pub fn equal(a: &Number, b: &Number) -> bool {
    number_cmp(a, b) == Ordering::Equal
}

/// jv_get's array index: NaN has none, others clamp to `int` and truncate toward zero.
pub fn to_i64_for_index(x: f64) -> Option<i64> {
    if x.is_nan() {
        return None;
    }
    Some(x.clamp(i32::MIN as f64, i32::MAX as f64).trunc() as i64)
}

/// jv_is_integer: the fractional part is below DBL_EPSILON.
pub fn is_integer(x: f64) -> bool {
    let (frac, _) = modf(x);
    frac.abs() < f64::EPSILON
}

fn lit_is_zero(lit: &str) -> bool {
    for c in lit.bytes() {
        match c {
            b'-' | b'.' | b'0' => {}
            b'E' => return true,
            _ => return false,
        }
    }
    true
}

/// Unary minus as jq 1.8.1 does it: a kept literal stays exact, and zero comes out positive.
pub fn negate(n: &Number) -> Number {
    match &n.literal {
        Some(lit) => {
            if lit_is_zero(lit) {
                return Number { value: 0.0, literal: Some(LitText::new(lit.trim_start_matches('-')))};
            }
            let text = match lit.strip_prefix('-') {
                Some(rest) => rest.to_string(),
                None => format!("-{}", &**lit),
            };
            Number { value: -n.value, literal: Some(LitText::from(text)) }
        }
        None => Number { value: -n.value, literal: None },
    }
}

/// jv_number_abs, used by `length`: a kept literal stays exact without its sign.
pub fn abs(n: &Number) -> Number {
    match &n.literal {
        Some(lit) => Number { value: n.value.abs(), literal: Some(LitText::new(lit.trim_start_matches('-')))},
        None => Number { value: n.value.abs(), literal: None },
    }
}
