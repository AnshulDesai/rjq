// NOTICE: ported from glibc 2.34 (dbl-64 s_cbrt.c, e_gamma_r.c, lgamma_neg.c; ldbl-96 gamma_product.c, lgamma_product.c; mul_split.h);
// Copyright (C) 1997-2021 Free Software Foundation, Inc. GNU LGPL 2.1 or later; see NOTICE.

use super::libm;

// glibc's cbrt, tgamma and lgamma are not correctly rounded, so matching jq means taking glibc's steps.

use super::gamma::lgamma;
use super::math::{frexp, hi_word, lo_word, scalbn};
use std::f64::consts::PI;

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
        return (libm::exp(lgamma(x + 1.0)) / x, 0);
    }
    if x <= 1.5 {
        return (libm::exp(lgamma(x)), 0);
    }
    if x < 6.5 {
        let n = (x - 1.5).ceil();
        let x_adj = x - n;
        let (prod, eps) = gamma_product(x_adj, 0.0, n as i32);
        return (libm::exp(lgamma(x_adj)) * prod * (1.0 + eps), 0);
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
    let (h1, l1) = mul_split(libm::powf(x_adj_mant, x_adj), libm::exp2(x_adj_log2 as f64 * x_adj_frac));
    let (h2, l2) = mul_split(libm::exp(-x_adj), (2.0 * std::f64::consts::PI / x_adj).sqrt());
    let (h1, l1) = mul_expansion(h1, l1, h2, l2);
    let (h1, mut l1) = div_expansion(h1, l1, prod, prod * eps);
    let mut exp_adj = x_eps * libm::ln(x_adj);
    let mut bsum = GAMMA_COEFF[5];
    let x_adj2 = x_adj * x_adj;
    for i in 1..6 {
        bsum = bsum / x_adj2 + GAMMA_COEFF[5 - i];
    }
    exp_adj += bsum / x_adj;
    l1 += h1 * libm::exp_m1(exp_adj);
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
                libm::sin(std::f64::consts::PI * frac)
            } else {
                libm::cos(std::f64::consts::PI * (0.5 - frac))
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

/// The product of 1 + t/(x + x_eps + i) for i in 0..n, minus 1, in extended precision as
/// glibc's ldbl-96 lgamma_product.c works it on x86-64.
fn lgamma_product(t: f64, x: f64, x_eps: f64, n: i32) -> f64 {
    let x_full = Ext::add(Ext::from_f64(x), Ext::from_f64(x_eps));
    let t = Ext::from_f64(t);
    let one = Ext::from_f64(1.0);
    let mut ret = Ext::from_f64(0.0);
    for i in 0..n {
        let q = Ext::div(t, Ext::add(x_full, Ext::from_f64(i as f64)));
        ret = Ext::add(ret, Ext::mul(q, Ext::add(one, ret)));
    }
    ret.to_f64()
}

// glibc calls sin and cos separately here. Kept out of line so LLVM can't merge a pair with
// the same argument into `sincos`, which can differ in the last bit.

/// sin(pi*x) for -0.25 <= x <= 0.5.
#[inline(never)]
fn lg_sinpi(x: f64) -> f64 {
    if x <= 0.25 { libm::sin(PI * x) } else { libm::cos(PI * (0.5 - x)) }
}

/// cos(pi*x) for -0.25 <= x <= 0.5.
#[inline(never)]
fn lg_cospi(x: f64) -> f64 {
    if x <= 0.25 { libm::cos(PI * x) } else { libm::sin(PI * (0.5 - x)) }
}

/// log|Gamma(x)| and the sign of Gamma(x) for -28 < x < -2, as glibc's lgamma_neg.c computes them.
pub fn lgamma_neg(x: f64) -> (f64, f64) {
    let mut i = (-2.0 * x).floor() as i32;
    if i & 1 == 0 && i as f64 == -2.0 * x {
        return (f64::INFINITY, 1.0);
    }
    let xn = (if i & 1 == 0 { -i / 2 } else { (-i - 1) / 2 }) as f64;
    i -= 4;
    let sign = if i & 2 == 0 { -1.0 } else { 1.0 };
    let (x0_hi, x0_lo) = LGAMMA_ZEROS[i as usize];
    let xdiff = x - x0_hi - x0_lo;

    // Between -3 and -2, a polynomial around the zero.
    if i < 2 {
        let j = (-8.0 * x).floor() as i32 - 16;
        let xm = (-33 - 2 * j) as f64 * 0.0625;
        let x_adj = x - xm;
        let end = POLY_END[j as usize];
        let mut g = POLY_COEFF[end];
        for k in 1..=POLY_DEG[j as usize] {
            g = g * x_adj + POLY_COEFF[end - k];
        }
        return (libm::ln_1p(g * xdiff / (x - xn)), sign);
    }

    // log(sinpi(x0) / sinpi(x)) + log(Gamma(1 - x0) / Gamma(1 - x)).
    let x_idiff = (xn - x).abs();
    let x0_idiff = (xn - x0_hi - x0_lo).abs();
    let log_sinpi_ratio = if x0_idiff < x_idiff * 0.5 {
        libm::ln(lg_sinpi(x0_idiff) / lg_sinpi(x_idiff))
    } else {
        let x0diff2 = (if i & 1 == 0 { xdiff } else { -xdiff }) * 0.5;
        let sx0d2 = lg_sinpi(x0diff2);
        let cx0d2 = lg_cospi(x0diff2);
        let cot = lg_cospi(x_idiff) / lg_sinpi(x_idiff);
        libm::ln_1p(2.0 * sx0d2 * (-sx0d2 + cx0d2 * cot))
    };

    let mut y0 = 1.0 - x0_hi;
    let mut y0_eps = -x0_hi + (1.0 - y0) - x0_lo;
    let mut y = 1.0 - x;
    let mut y_eps = -x + (1.0 - y);
    // Move up to where Stirling's series is accurate enough.
    let mut log_gamma_adj = 0.0;
    if i < 6 {
        let n_up = (7 - i) / 2;
        let n = n_up as f64;
        let ny0 = y0 + n;
        y0_eps = y0 - (ny0 - n) + y0_eps;
        y0 = ny0;
        let ny = y + n;
        y_eps = y - (ny - n) + y_eps;
        y = ny;
        log_gamma_adj = -libm::ln_1p(lgamma_product(xdiff, y - n, y_eps, n_up));
    }
    let log_gamma_high = xdiff * libm::ln_1p((y0 - E_HI - E_LO + y0_eps) / E_HI)
        + (y - 0.5 + y_eps) * libm::ln_1p(xdiff / y)
        + log_gamma_adj;
    // The sum of (B_2k / 2k(2k-1))(y0^-(2k-1) - y^-(2k-1)), smallest terms first.
    let y0r = 1.0 / y0;
    let yr = 1.0 / y;
    let y0r2 = y0r * y0r;
    let yr2 = yr * yr;
    let rdiff = -xdiff / (y * y0);
    let mut bterm = [0.0; LGAMMA_COEFF.len()];
    let mut dlast = rdiff;
    let mut elast = rdiff * yr * (yr + y0r);
    bterm[0] = dlast * LGAMMA_COEFF[0];
    for j in 1..bterm.len() {
        let dnext = dlast * y0r2 + elast;
        elast *= yr2;
        bterm[j] = dnext * LGAMMA_COEFF[j];
        dlast = dnext;
    }
    let mut log_gamma_low = 0.0;
    for b in bterm.iter().rev() {
        log_gamma_low += b;
    }
    (log_sinpi_ratio + (log_gamma_high + log_gamma_low), sign)
}

const POLY_DEG: [usize; 8] = [10, 11, 12, 13, 13, 12, 11, 11];
const POLY_END: [usize; 8] = [10, 22, 35, 49, 63, 76, 88, 100];

// The zeros of lgamma below -2, each as a high and low part.
const LGAMMA_ZEROS: [(f64, f64); 52] = [
    (-2.4570247382208006, -3.7075610815513266e-17),
    (-2.7476826467274127, 9.055340329338315e-17),
    (-3.14358088834998, -2.1818179852331714e-16),
    (-3.955294284858598, -1.999428391746348e-17),
    (-4.039361839740537, 2.1143995503980602e-16),
    (-4.991544640560048, 1.5174411760571722e-16),
    (-5.0082181683225935, -4.3926353491015815e-17),
    (-5.998607480080875, -3.311862478893795e-16),
    (-6.001385294453155, 6.415847287933042e-17),
    (-6.999801507890638, 1.0550130037400023e-17),
    (-7.000198333407325, 2.504354173632409e-16),
    (-7.999975197095821, -5.261737128572354e-17),
    (-8.000024800270682, -4.354586297860107e-16),
    (-8.999997244250977, -2.2185620509727132e-16),
    (-9.000002755714823, -9.491348611623208e-17),
    (-9.99999972442663, 4.883037618642443e-16),
    (-10.000000275573013, -3.4909708332642057e-16),
    (-10.99999997494789, 1.9843998306985407e-16),
    (-11.000000025052106, -6.850849812286175e-16),
    (-11.999999997912324, -1.0020693920103036e-16),
    (-12.000000002087676, 1.2222548112048185e-16),
    (-12.99999999983941, 6.747262033096337e-16),
    (-13.00000000016059, -6.745919484964342e-16),
    (-13.99999999998853, 8.094860741926607e-16),
    (-14.00000000001147, -8.094853704222662e-16),
    (-14.999999999999236, 8.82932241476868e-16),
    (-15.000000000000764, -8.829322382710274e-16),
    (-15.999999999999952, -1.668613399265054e-16),
    (-16.000000000000046, -1.6094954994609367e-15),
    (-16.999999999999996, -7.412564244549576e-16),
    (-17.000000000000004, 7.412564244550028e-16),
    (-18.0, 1.5619206968586233e-16),
    (-18.0, -1.561920696858622e-16),
    (-19.0, 8.22063524662433e-18),
    (-19.0, -8.22063524662433e-18),
    (-20.0, 4.110317623312165e-19),
    (-20.0, -4.110317623312165e-19),
    (-21.0, 1.9572941063391263e-20),
    (-21.0, -1.9572941063391263e-20),
    (-22.0, 8.896791392450574e-22),
    (-22.0, -8.896791392450574e-22),
    (-23.0, 3.868170170630684e-23),
    (-23.0, -3.868170170630684e-23),
    (-24.0, 1.6117375710961184e-24),
    (-24.0, -1.6117375710961184e-24),
    (-25.0, 6.446950284384474e-26),
    (-25.0, -6.446950284384474e-26),
    (-26.0, 2.4795962632247976e-27),
    (-26.0, -2.4795962632247976e-27),
    (-27.0, 9.183689863795546e-29),
    (-27.0, -9.183689863795546e-29),
    (-28.0, 3.279889237069838e-30),
];

// B_2k / 2k(2k-1), the Stirling series coefficients for lgamma.
const LGAMMA_COEFF: [f64; 12] = [
    0.08333333333333333,
    -0.002777777777777778,
    0.0007936507936507937,
    -0.0005952380952380953,
    0.0008417508417508417,
    -0.0019175269175269176,
    0.00641025641025641,
    -0.029550653594771242,
    0.17964437236883057,
    -1.3924322169059011,
    13.402864044168393,
    -156.84828462600203,
];

// Polynomials for (|Gamma(x)| - 1)(x - n)/(x - x0) on eighths of (-3, -2), lowest degree first.
const POLY_COEFF: [f64; 101] = [
    -1.044704781216989,
    -0.7782305330904057,
    -0.12024314713662344,
    -0.8886202355427312,
    -0.0634284310181484,
    -0.9176282204872979,
    0.03785861085708515,
    -0.9341733618747365,
    0.1520007117912068,
    -0.9697252578163962,
    0.2788205613765887,
    -0.9475560525532617,
    -0.7904814408001736,
    0.2257366771626494,
    -1.0103405242276635,
    0.5895033531088183,
    -1.3027831864606605,
    1.1095669683297373,
    -1.7877052471853463,
    1.8431672522093314,
    -2.5702507974153646,
    2.96272465324091,
    -3.881766977228748,
    -0.8430565186694192,
    -0.9007307074535097,
    0.6907850597415766,
    -1.5714574536637218,
    1.830491229184273,
    -3.033580501343015,
    4.126868004210013,
    -6.226302470384837,
    8.886294054752328,
    -13.053005331565737,
    18.88301757578076,
    -28.307470864453226,
    41.414460300822604,
    -0.7160435758996516,
    -1.1660574285890255,
    1.5312814420426584,
    -3.1959170708555393,
    5.342476029602517,
    -9.760480704063543,
    17.17216724690779,
    -30.661346099348908,
    54.41945910419376,
    -96.81174791840648,
    171.93252618616302,
    -305.5345717488169,
    567.9666269469928,
    -1021.9400375390136,
    -0.23852637693191414,
    1.8020856790170219,
    3.506275674054837,
    6.5196196839645,
    11.75663604365609,
    21.040338743111032,
    37.47998021215248,
    66.69270764646357,
    118.5969214540074,
    210.87032902786933,
    374.60019140329274,
    664.9256300730046,
    1237.1418040297096,
    2281.3857338180756,
    -0.41939003261259933,
    1.1595155903726009,
    1.8570110606166135,
    2.8831644988756584,
    4.2695476278469915,
    6.292870578714175,
    9.178552045830783,
    13.385745422880152,
    19.476442300735183,
    28.33631449884831,
    41.203812298055986,
    61.61278288501628,
    90.72645743800207,
    -0.5400649246179795,
    0.8033521909763831,
    1.079905352604728,
    1.4614073971249786,
    1.8221702551313768,
    2.306106582214321,
    2.8338217338082505,
    3.5198542506181716,
    4.3206153590673,
    5.335365175493835,
    6.675528681738811,
    8.282177097586464,
    -0.626080894817651,
    0.5900197543087655,
    0.6661716257481942,
    0.8240481145327041,
    0.861963874099599,
    0.988046418719251,
    1.0183290454104954,
    1.1355790463453328,
    1.1731378031024609,
    1.291562533161419,
    1.3603386607285806,
    1.4923120245250903,
];

const E_HI: f64 = 2.718281828459045;
const E_LO: f64 = 1.4456468917292502e-16;
