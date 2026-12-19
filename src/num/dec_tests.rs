// Checks `Dec`, the digits-only form of parsed numbers, against simple_number's Short and Kept forms.
use super::*;
use crate::value::{compare, Value};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn digit_run(r: &mut Rng, s: &mut String, n: u64) {
    // Zeros and nines often, to reach trailing zeros, carries and round-trip edges.
    for _ in 0..n {
        let c = match r.below(4) {
            0 => b'0',
            1 => b'9',
            _ => b'0' + r.below(10) as u8,
        };
        s.push(c as char);
    }
}

// A token: mostly simple numbers, some near-misses the fast scanner must refuse.
fn token(r: &mut Rng) -> String {
    let mut s = String::new();
    match r.below(10) {
        // The shortest form of a random double, or one digit off it.
        0 | 1 => {
            let x = f64::from_bits(r.next() >> 2) * if r.below(2) == 0 { 1.0 } else { 1e-300 };
            let mut t = format_f64(if r.below(2) == 0 { x } else { x * 1e-5 });
            if r.below(2) == 0 && t.ends_with(|c: char| c.is_ascii_digit()) && !t.contains('e') {
                let last = t.pop().unwrap_or('0');
                t.push(if last == '9' { '8' } else { (last as u8 + 1) as char });
            }
            return t;
        }
        // A random double written with 17 significant digits.
        2 => {
            let x = (r.next() >> 11) as f64 / (1u64 << 53) as f64 * 10f64.powi(r.below(20) as i32 - 6);
            return format!("{:.*}", r.below(24) as usize, x);
        }
        _ => {}
    }
    if r.below(3) == 0 {
        s.push('-');
    }
    match r.below(12) {
        0 => s.push('0'),
        1 => s.push_str("00"),
        2 => {}
        _ => {
            s.push((b'1' + r.below(9) as u8) as char);
            let n = r.below(20);
            digit_run(r, &mut s, n);
        }
    }
    if r.below(3) != 0 {
        s.push('.');
        let n = r.below(26);
        if r.below(2) == 0 {
            for _ in 0..r.below(8) {
                s.push('0');
            }
        }
        digit_run(r, &mut s, n);
    }
    match r.below(30) {
        0 => s.push_str("e5"),
        1 => s.push('+'),
        2 => s.insert(0, '+'),
        _ => {}
    }
    s
}

// The value the old path makes for a token, with id `id`.
fn old_value(t: Token, id: u32) -> Value {
    match t {
        Token::Short(x, shape) => Value::Short(shape, id, x),
        Token::Kept(n) => Value::Lit(std::rc::Rc::new(n)),
    }
}

fn old_print(t: &Token) -> String {
    let mut out = String::new();
    match t {
        Token::Short(x, shape) => push_short(*x, *shape, &mut out),
        Token::Kept(n) => push_number(n, &mut out),
    }
    out
}

fn old_negate(t: &Token) -> (f64, String) {
    match t {
        Token::Short(x, shape) => {
            let y = if *x == 0.0 { 0.0 } else { -x };
            let mut out = String::new();
            push_short(y, *shape, &mut out);
            (y, out)
        }
        Token::Kept(n) => {
            let m = negate(n);
            (m.value, format_number(&m))
        }
    }
}

fn dec_print(d: Dec) -> String {
    let mut out = String::new();
    push_dec(d, &mut out);
    out
}

#[test]
fn dec_matches_simple_number() {
    let mut r = Rng(0x9e37_79b9_7f4a_7c15);
    let mut pool: Vec<String> = Vec::new();
    let mut taken = 0;
    for _ in 0..4_000_000 {
        let t = token(&mut r);
        let old = simple_number(t.as_bytes());
        let new = scan_dec(t.as_bytes());
        assert_eq!(old.is_some(), new.is_some(), "{t}");
        let (old, d) = match (old, new) {
            (Some(o), Some(d)) => (o, d),
            _ => continue,
        };
        taken += 1;
        let mut tail = t.clone().into_bytes();
        tail.extend_from_slice(b",1");
        assert_eq!(scan_dec_at(&tail, 0), Some((d, t.len())), "{t}");
        let x = match &old {
            Token::Short(x, _) => *x,
            Token::Kept(n) => n.value,
        };
        assert_eq!(dec_f64(d).to_bits(), x.to_bits(), "{t}");
        let shown = old_print(&old);
        assert_eq!(shown, t, "{t}");
        assert_eq!(dec_print(d), shown, "{t}");
        let n = dec_number(d);
        assert_eq!(n.value.to_bits(), x.to_bits(), "{t}");
        assert_eq!(n.literal.as_ref().map(|l| &**l), Some(t.as_str()), "{t}");
        let (ny, ns) = old_negate(&old);
        let nd = dec_negate(d);
        assert_eq!(dec_f64(nd).to_bits(), ny.to_bits(), "-{t}");
        assert_eq!(dec_print(nd), ns, "-{t}");
        if pool.len() < 4096 {
            pool.push(t);
        } else {
            let k = r.below(4096) as usize;
            pool[k] = t;
        }
    }
    assert!(taken > 1_000_000, "only {taken} simple tokens");
    compare_pairs(&mut r, &pool);
}

// Order and equality of Dec values against every other number form, as the old values had them.
fn compare_pairs(r: &mut Rng, pool: &[String]) {
    for _ in 0..2_000_000 {
        let a = &pool[r.below(pool.len() as u64) as usize];
        // Often a near neighbour of a: same double, other digits, or a computed copy.
        let b = match r.below(5) {
            0 => format_f64(simple_number(a.as_bytes()).map(|t| token_f64(&t)).unwrap_or(0.0)),
            1 => format!("{a}0").replace("-", ""),
            // 17 digits that may round to a's double.
            2 => {
                let mut b = if a.contains('.') { a.clone() } else { format!("{a}.") };
                while b.len() < 18 {
                    b.push('0');
                }
                b.push(if r.below(2) == 0 { '1' } else { '9' });
                b
            }
            _ => pool[r.below(pool.len() as u64) as usize].clone(),
        };
        let (Some(ta), Some(tb)) = (simple_number(a.as_bytes()), simple_number(b.as_bytes())) else { continue };
        let (Some(da), Some(db)) = (scan_dec(a.as_bytes()), scan_dec(b.as_bytes())) else {
            panic!("{a} {b}")
        };
        let (xa, xb) = (token_f64(&ta), token_f64(&tb));
        let (oa, ob) = (old_value(ta, 1), old_value(tb, 2));
        let (na, nb) = (Value::dec(da, 1), Value::dec(db, 2));
        let want = compare(&oa, &ob);
        if xa == xb && dec_plain_order(da) && dec_plain_order(db) {
            assert_eq!(want, std::cmp::Ordering::Equal, "{a} {b}");
        }
        assert_eq!(compare(&na, &nb), want, "{a} {b}");
        assert_eq!(compare(&na, &ob), want, "{a} {b}");
        assert_eq!(compare(&oa, &nb), want, "{a} {b}");
        assert_eq!(compare(&na, &Value::Num(xb)), compare(&oa, &Value::Num(xb)), "{a} {b}");
        assert_eq!(compare(&Value::Num(xa), &nb), compare(&Value::Num(xa), &ob), "{a} {b}");
    }
}

fn token_f64(t: &Token) -> f64 {
    match t {
        Token::Short(x, _) => *x,
        Token::Kept(n) => n.value,
    }
}

#[test]
fn dec_edges() {
    for t in ["0", "-0", "0.0", "-0.0", "1.50", "100", "0.000001", "0.0000001", "12345678901234567", "123456789012345678", "0.30000000000000001", "1e2", "01", "1.", ".5", "-", "+1"] {
        let old = simple_number(t.as_bytes());
        let new = scan_dec(t.as_bytes());
        assert_eq!(old.is_some(), new.is_some(), "{t}");
        if let (Some(o), Some(d)) = (old, new) {
            assert_eq!(dec_print(d), old_print(&o), "{t}");
            assert_eq!(dec_f64(d).to_bits(), token_f64(&o).to_bits(), "{t}");
        }
    }
}

#[test]
fn digits_match_display() {
    let mut r = Rng(0x2545_f491_4f6c_dd1d);
    let mut buf = [0u8; 24];
    for k in 0..3_000_000u64 {
        let m = match k % 4 {
            0 => r.next(),
            1 => r.next() >> r.below(64),
            2 => 10u64.pow(r.below(20) as u32) - r.below(2),
            _ => k,
        };
        assert_eq!(digits(m, &mut buf), m.to_string().as_bytes(), "{m}");
    }
    assert_eq!(digits(u64::MAX, &mut buf), u64::MAX.to_string().as_bytes());
    assert_eq!(digits(0, &mut buf), b"0");
}
