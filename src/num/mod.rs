mod bessel;
mod dd;
mod erf;
mod gamma;
mod math;
mod ryu;
mod ryu_table;
#[cfg(test)]
mod tests;
mod tgamma;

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

/// `-?(0|[1-9][0-9]*)(\.[0-9]+)?` with at most 17 significant digits and no exponent, whose
/// canonical decNumber text is the token itself: parsed without building a Decimal.
fn simple_number(t: &[u8]) -> Option<Number> {
    let mut i = 0;
    if t.first() == Some(&b'-') {
        i = 1;
    }
    let int_start = i;
    while i < t.len() && t[i].is_ascii_digit() {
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
            i += 1;
        }
        frac_len = i - f;
        if frac_len == 0 || i != t.len() {
            return None;
        }
    }
    // Significant digits, and the adjusted exponent decNumber uses to choose plain notation.
    let digits = &t[int_start..];
    let first = digits.iter().position(|c| *c != b'0' && *c != b'.');
    let (sig, ae) = match first {
        Some(k) => {
            let sig = digits[k..].iter().filter(|c| c.is_ascii_digit()).count();
            (sig, sig as i64 - frac_len as i64 - 1)
        }
        None => (1, -(frac_len as i64)),
    };
    if sig > 17 || ae < -6 {
        return None;
    }
    let text = std::str::from_utf8(t).ok()?;
    let value = text.parse::<f64>().ok()?;
    Some(Number { value, literal: Some(LitText::new(text)) })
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
    if let Some(n) = simple_number(text.as_bytes()) {
        return Some(n);
    }
    match parse_decimal(text.as_bytes(), true) {
        Some(p) => Some(number_from(p)),
        None => None,
    }
}

/// Parses a string the way jq's `tonumber` and program literals do (decNumber's full grammar).
pub fn tonumber(text: &str) -> Option<Number> {
    if let Some(n) = simple_number(text.as_bytes()) {
        return Some(n);
    }
    match parse_decimal(text.as_bytes(), false) {
        Some(p) => Some(number_from(p)),
        None => None,
    }
}

/// A computed number, which never keeps a literal.
pub fn from_f64(x: f64) -> Number {
    Number { value: x, literal: None }
}

/// What jq prints for this number.
pub fn format_number(n: &Number) -> String {
    match &n.literal {
        Some(lit) => {
            if n.value.is_infinite() && lit.ends_with("Infinity") {
                format_f64(n.value)
            } else {
                lit.to_string()
            }
        }
        None => format_f64(n.value),
    }
}

/// What jq prints for a computed double, as jvp_dtoa_fmt does after clamping infinities.
pub fn format_f64(x: f64) -> String {
    if x.is_nan() {
        return "null".to_string();
    }
    let x = x.clamp(-f64::MAX, f64::MAX);
    let mut out = String::new();
    if x.is_sign_negative() {
        out.push('-');
    }
    if x == 0.0 {
        out.push('0');
        return out;
    }
    let (mut m, mut e) = ryu::shortest(x.abs());
    while m % 10 == 0 {
        m /= 10;
        e += 1;
    }
    let s = m.to_string();
    let n = s.len() as i32;
    let decpt = e + n;
    if decpt <= -4 || decpt > n + 15 {
        out.push_str(&s[..1]);
        if n > 1 {
            out.push('.');
            out.push_str(&s[1..]);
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
        out.push_str(&s);
    } else if decpt >= n {
        out.push_str(&s);
        for _ in 0..(decpt - n) {
            out.push('0');
        }
    } else {
        out.push_str(&s[..decpt as usize]);
        out.push('.');
        out.push_str(&s[decpt as usize..]);
    }
    out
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
