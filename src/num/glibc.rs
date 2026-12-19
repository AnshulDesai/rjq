// NOTICE: ported from glibc 2.34 (dbl-64 s_cbrt.c and e_gamma_r.c, ldbl-96 gamma_product.c, mul_split.h);
// Copyright (C) 1997-2021 Free Software Foundation, Inc. GNU LGPL 2.1 or later; see NOTICE.

// glibc's cbrt and tgamma are not correctly rounded, so matching jq means taking glibc's steps.

use super::gamma::lgamma;
use super::math::{frexp, hi_word, lo_word, scalbn};

const CBRT2: f64 = 1.2599210498948731648;
const SQR_CBRT2: f64 = 1.5874010519681994748;
const CBRT_FACTOR: [f64; 5] = [1.0 / SQR_CBRT2, 1.0 / CBRT2, 1.0, CBRT2, SQR_CBRT2];

/// Cube root: a polynomial guess refined by one Halley step, as glibc computes it.
pub fn cbrt(x: f64) -> f64 {
    if x == 0.0 || !x.is_finite() {
        return x + x;
    }
    let (xm, xe) = frexp(x.abs());
    let u = 0.354895765043919860
        + ((1.50819193781584896
            + ((-2.11499494167371287
                + ((2.44693122563534430
                    + ((-1.83469277483613086 + (0.784932344976639262 - 0.145263899385486377 * xm) * xm) * xm))
                    * xm))
                * xm))
            * xm);
    let t2 = u * u * u;
    let ym = u * (t2 + 2.0 * xm) / (2.0 * t2 + xm) * CBRT_FACTOR[(2 + xe % 3) as usize];
    scalbn(if x > 0.0 { ym } else { -ym }, (xe / 3) as i64)
}

/// x*y as an exact sum hi + lo, by Dekker's splitting (glibc's build has no fused multiply-add).
fn mul_split(x: f64, y: f64) -> (f64, f64) {
    let hi = x * y;
    let c = 134217729.0;
    let mut x1 = x * c;
    let mut y1 = y * c;
    x1 = (x - x1) + x1;
    y1 = (y - y1) + y1;
    let x2 = x - x1;
    let y2 = y - y1;
    (hi, (((x1 * y1 - hi) + x1 * y2) + x2 * y1) + x2 * y2)
}

fn fast_two_sum(a: f64, b: f64) -> (f64, f64) {
    let hi = a + b;
    let e = hi - a;
    (hi, b - e)
}

fn mul_expansion(h1: f64, l1: f64, h2: f64, l2: f64) -> (f64, f64) {
    let (hi, lo) = mul_split(h1, h2);
    let r = h1 * l2 + h2 * l1;
    let (hi, e) = fast_two_sum(hi, r);
    (hi, lo - e)
}

fn div_expansion(h1: f64, l1: f64, h2: f64, l2: f64) -> (f64, f64) {
    let hi = h1 / h2;
    let (a, b) = mul_split(hi, h2);
    let lo = ((h1 - a) - b) / h2;
    let r = (l1 * h2 - l2 * h1) / (h2 * h2);
    let (hi, e) = fast_two_sum(hi, r);
    fast_two_sum(hi, lo + e)
}

/// An x87 extended-precision value, `m * 2^e` with a 64-bit significand (top bit set unless zero).
/// glibc on x86-64 takes gamma_product.c from ldbl-96, which multiplies in this format.
#[derive(Clone, Copy)]
struct Ext {
    neg: bool,
    m: u64,
    e: i32,
}

impl Ext {
    fn from_f64(x: f64) -> Ext {
        let bits = x.to_bits();
        let neg = bits >> 63 != 0;
        let be = ((bits >> 52) & 0x7ff) as i32;
        let frac = bits & 0x000f_ffff_ffff_ffff;
        let (m, e) = if be == 0 { (frac, -1074) } else { (frac | 1 << 52, be - 1075) };
        Ext::round(neg, m as u128, e, false, 64)
    }

    /// Rounds `v * 2^e` (plus a sticky bit for anything below v) to `bits` bits, ties to even.
    fn round(neg: bool, v: u128, e: i32, sticky: bool, bits: u32) -> Ext {
        if v == 0 {
            return Ext { neg, m: 0, e: 0 };
        }
        let width = 128 - v.leading_zeros();
        if width <= bits {
            let s = 64 - width;
            return Ext { neg, m: (v as u64) << s, e: e - s as i32 };
        }
        let drop = width - bits;
        let mut kept = v >> drop;
        let rest = v & ((1u128 << drop) - 1);
        let half = 1u128 << (drop - 1);
        if rest > half || (rest == half && (sticky || kept & 1 == 1)) {
            kept += 1;
        }
        let mut e = e + drop as i32;
        if kept >> bits != 0 {
            kept >>= 1;
            e += 1;
        }
        let s = 64 - bits;
        Ext { neg, m: (kept as u64) << s, e: e - s as i32 }
    }

    fn add(a: Ext, b: Ext) -> Ext {
        if b.m == 0 {
            return a;
        }
        if a.m == 0 {
            return b;
        }
        let (a, b) = if a.e >= b.e { (a, b) } else { (b, a) };
        // Line both up with 62 guard bits below a; anything shifted past them is sticky.
        let av = (a.m as u128) << 62;
        let shift = (a.e - b.e) as u32;
        let (bv, sticky) = if shift >= 126 {
            (0, true)
        } else {
            let full = (b.m as u128) << 62;
            (full >> shift, full & ((1u128 << shift) - 1) != 0)
        };
        let e = a.e - 62;
        if a.neg == b.neg {
            return Ext::round(a.neg, av + bv, e, sticky, 64);
        }
        if av > bv {
            // A sticky borrow: subtract one more unit and keep the sticky flag.
            let d = av - bv - sticky as u128;
            Ext::round(a.neg, d, e, sticky, 64)
        } else if av == bv {
            Ext { neg: false, m: 0, e: 0 }
        } else {
            Ext::round(b.neg, bv - av, e, sticky, 64)
        }
    }

    fn mul(a: Ext, b: Ext) -> Ext {
        Ext::round(a.neg != b.neg, a.m as u128 * b.m as u128, a.e + b.e, false, 64)
    }

    fn div(a: Ext, b: Ext) -> Ext {
        if a.m == 0 || b.m == 0 {
            return a;
        }
        // Two more quotient bits so rounding always has a guard bit.
        let d = b.m as u128;
        let num = (a.m as u128) << 64;
        let (q, r) = (num / d, num % d);
        let q = q * 4 + 4 * r / d;
        let r = 4 * r % d;
        Ext::round(a.neg != b.neg, q, a.e - b.e - 66, r != 0, 64)
    }

    /// Rounds to the nearest double; the values here stay in the normal range.
    fn to_f64(self) -> f64 {
        if self.m == 0 {
            return if self.neg { -0.0 } else { 0.0 };
        }
        let r = Ext::round(self.neg, self.m as u128, self.e, false, 53);
        let v = scalbn((r.m >> 11) as f64, (r.e + 11) as i64);
        if r.neg { -v } else { v }
    }
}

/// The product (x + x_eps)(x + x_eps + 1)...(x + x_eps + n - 1) as r * (1 + eps), worked in
/// extended precision as glibc does on x86-64.
fn gamma_product(x: f64, x_eps: f64, n: i32) -> (f64, f64) {
    let x_full = Ext::add(Ext::from_f64(x), Ext::from_f64(x_eps));
    let mut ret = x_full;
    for i in 1..n {
        ret = Ext::mul(ret, Ext::add(x_full, Ext::from_f64(i as f64)));
    }
    let fret = ret.to_f64();
    let f = Ext::from_f64(fret);
    let diff = Ext::add(ret, Ext { neg: !f.neg, ..f });
    (fret, Ext::div(diff, f).to_f64())
}

// B_2k / 2k(2k-1), the Stirling series coefficients.
const GAMMA_COEFF: [f64; 6] = [
    0.08333333333333333,
    -0.002777777777777778,
    0.0007936507936507937,
    -0.0005952380952380953,
    0.0008417508417508417,
    -0.0019175269175269176,
];

/// Gamma(x) for 0 < x < 184, as r * 2^exp2_adj.
fn gamma_positive(x: f64) -> (f64, i32) {
    if x < 0.5 {
        return (lgamma(x + 1.0).exp() / x, 0);
    }
    if x <= 1.5 {
        return (lgamma(x).exp(), 0);
    }
    if x < 6.5 {
        let n = (x - 1.5).ceil();
        let x_adj = x - n;
        let (prod, eps) = gamma_product(x_adj, 0.0, n as i32);
        return (lgamma(x_adj).exp() * prod * (1.0 + eps), 0);
    }
    let mut eps = 0.0;
    let mut x_eps = 0.0;
    let mut x_adj = x;
    let mut prod = 1.0;
    if x < 12.0 {
        let n = (12.0 - x).ceil();
        x_adj = x + n;
        x_eps = x - (x_adj - n);
        let (p, e) = gamma_product(x_adj - n, x_eps, n as i32);
        prod = p;
        eps = e;
    }
    let x_adj_int = x_adj.round();
    let x_adj_frac = x_adj - x_adj_int;
    let (mut x_adj_mant, mut x_adj_log2) = frexp(x_adj);
    if x_adj_mant < std::f64::consts::FRAC_1_SQRT_2 {
        x_adj_log2 -= 1;
        x_adj_mant *= 2.0;
    }
    let exp2_adj = x_adj_log2 * x_adj_int as i32;
    let (h1, l1) = mul_split(x_adj_mant.powf(x_adj), (x_adj_log2 as f64 * x_adj_frac).exp2());
    let (h2, l2) = mul_split((-x_adj).exp(), (2.0 * std::f64::consts::PI / x_adj).sqrt());
    let (h1, l1) = mul_expansion(h1, l1, h2, l2);
    let (h1, mut l1) = div_expansion(h1, l1, prod, prod * eps);
    let mut exp_adj = x_eps * x_adj.ln();
    let mut bsum = GAMMA_COEFF[5];
    let x_adj2 = x_adj * x_adj;
    for i in 1..6 {
        bsum = bsum / x_adj2 + GAMMA_COEFF[5 - i];
    }
    exp_adj += bsum / x_adj;
    l1 += h1 * exp_adj.exp_m1();
    (h1 + l1, exp2_adj)
}

/// Gamma(x), as glibc's `tgamma` computes it, including its SVID wrapper's pole and overflow values.
pub fn tgamma(x: f64) -> f64 {
    let hx = hi_word(x);
    if (hx & 0x7fff_ffff) | lo_word(x) == 0 {
        return 1.0 / x;
    }
    if x.is_nan() || x == f64::INFINITY {
        return x + x;
    }
    if x < 0.0 && x.round_ties_even() == x {
        // Negative integers and -inf.
        return f64::NAN;
    }
    if x >= 172.0 {
        return f64::INFINITY;
    }
    let mut negate = false;
    let ret = if x > 0.0 {
        let (r, e) = gamma_positive(x);
        scalbn(r, e as i64)
    } else if x >= -f64::EPSILON / 4.0 {
        1.0 / x
    } else {
        let tx = x.trunc();
        negate = tx == 2.0 * (tx / 2.0).trunc();
        if x <= -184.0 {
            0.0
        } else {
            let mut frac = tx - x;
            if frac > 0.5 {
                frac = 1.0 - frac;
            }
            let sinpix = if frac <= 0.25 {
                (std::f64::consts::PI * frac).sin()
            } else {
                (std::f64::consts::PI * (0.5 - frac)).cos()
            };
            let (h2, exp2_adj) = gamma_positive(-x);
            let (h1, l1) = mul_split(sinpix, h2);
            let (h2, mut l2) = mul_split(h1, x);
            l2 += l1 * x;
            let pi_lo = 1.2246467991473532e-16;
            let (h1, _) = div_expansion(std::f64::consts::PI, pi_lo, h2, l2);
            scalbn(-h1, -exp2_adj as i64)
        }
    };
    // On overflow the wrapper returns infinity with the sign of x; otherwise it applies the sign.
    if ret.is_infinite() {
        return f64::INFINITY.copysign(x);
    }
    if negate { -ret } else { ret }
}
