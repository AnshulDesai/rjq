// NOTICE: ported from glibc 2.34 (dbl-64 e_log10.c, s_expm1.c, s_log1p.c, e_hypot.c);
// Copyright (C) 1993-2021 Free Software Foundation, Inc. GNU LGPL 2.1 or later; see NOTICE.

// glibc's log10, expm1, log1p and hypot are fdlibm's, built without FMA on x86-64, so plain IEEE
// steps in the same order give its answers.

use super::math::{hi_word, lo_word};

const TWO54: f64 = 1.80143985094819840000e+16;
const LN2_HI: f64 = 6.93147180369123816490e-01;
const LN2_LO: f64 = 1.90821492927058770002e-10;

fn with_hi(x: f64, hi: u32) -> f64 {
    f64::from_bits((hi as u64) << 32 | lo_word(x) as u64)
}

fn from_hi(hi: u32) -> f64 {
    f64::from_bits((hi as u64) << 32)
}

/// Adds `k` to the exponent through the high word, as fdlibm's SET_HIGH_WORD does.
fn add_exp(y: f64, k: i32) -> f64 {
    with_hi(y, hi_word(y).wrapping_add((k << 20) as u32))
}

/// log10(x) = k*log10(2) + log(m)/ln(10), with x = 2^k * m.
pub(crate) fn log10(x: f64) -> f64 {
    const IVLN10: f64 = 4.34294481903251816668e-01;
    const LOG10_2HI: f64 = 3.01029995663611771306e-01;
    const LOG10_2LO: f64 = 3.69423907715893078616e-13;
    let mut x = x;
    let mut hx = x.to_bits() as i64;
    let mut k: i64 = 0;
    if hx < 0x0010_0000_0000_0000 {
        if hx & 0x7fff_ffff_ffff_ffff == 0 {
            return -TWO54 / x.abs();
        }
        if hx < 0 {
            return (x - x) / (x - x);
        }
        k -= 54;
        x *= TWO54;
        hx = x.to_bits() as i64;
    }
    if hx as u64 >= 0x7ff0_0000_0000_0000 {
        return x + x;
    }
    k += (hx >> 52) - 1023;
    let i: i64 = if k < 0 { 1 } else { 0 };
    let m = f64::from_bits((hx as u64 & 0x000f_ffff_ffff_ffff) | (((0x3ff - i) as u64) << 52));
    let y = (k + i) as f64;
    let z = y * LOG10_2LO + IVLN10 * super::libm::ln(m);
    z + y * LOG10_2HI
}

/// exp(x) - 1: reduce by k*ln2, then fdlibm's rational approximation on the remainder.
pub(crate) fn expm1(x: f64) -> f64 {
    const HUGE: f64 = 1.0e+300;
    const TINY: f64 = 1.0e-300;
    const O_THRESHOLD: f64 = 7.09782712893383973096e+02;
    const INVLN2: f64 = 1.44269504088896338700e+00;
    const Q: [f64; 6] = [
        1.0,
        -3.33333333333331316428e-02,
        1.58730158725481460165e-03,
        -7.93650757867487942473e-05,
        4.00821782732936239552e-06,
        -2.01099218183624371326e-07,
    ];
    let mut x = x;
    let neg = hi_word(x) & 0x8000_0000 != 0;
    let hx = hi_word(x) & 0x7fff_ffff;
    if hx >= 0x4043_687a {
        if hx >= 0x4086_2e42 {
            if hx >= 0x7ff0_0000 {
                if (hx & 0xfffff) | lo_word(x) != 0 {
                    return x + x;
                }
                return if neg { -1.0 } else { x };
            }
            if x > O_THRESHOLD {
                return HUGE * HUGE;
            }
        }
        if neg {
            return TINY - 1.0;
        }
    }
    let k: i32;
    let mut c = 0.0;
    if hx > 0x3fd6_2e42 {
        let hi: f64;
        let lo: f64;
        if hx < 0x3ff0_a2b2 {
            if neg {
                hi = x + LN2_HI;
                lo = -LN2_LO;
                k = -1;
            } else {
                hi = x - LN2_HI;
                lo = LN2_LO;
                k = 1;
            }
        } else {
            k = (INVLN2 * x + if neg { -0.5 } else { 0.5 }) as i32;
            let t = k as f64;
            hi = x - t * LN2_HI;
            lo = t * LN2_LO;
        }
        x = hi - lo;
        c = (hi - x) - lo;
    } else if hx < 0x3c90_0000 {
        let t = HUGE + x;
        return x - (t - (HUGE + x));
    } else {
        k = 0;
    }
    let hfx = 0.5 * x;
    let hxs = x * hfx;
    let r1 = Q[0] + hxs * Q[1];
    let h2 = hxs * hxs;
    let r2 = Q[2] + hxs * Q[3];
    let h4 = h2 * h2;
    let r3 = Q[4] + hxs * Q[5];
    let r1 = r1 + h2 * r2 + h4 * r3;
    let t = 3.0 - r1 * hfx;
    let mut e = hxs * ((r1 - t) / (6.0 - x * t));
    if k == 0 {
        return x - (x * e - hxs);
    }
    e = x * (e - c) - c;
    e -= hxs;
    if k == -1 {
        return 0.5 * (x - e) - 0.5;
    }
    if k == 1 {
        return if x < -0.25 { -2.0 * (e - (x + 0.5)) } else { 1.0 + 2.0 * (x - e) };
    }
    if k <= -2 || k > 56 {
        return add_exp(1.0 - (e - x), k) - 1.0;
    }
    if k < 20 {
        let t = from_hi(0x3ff0_0000 - (0x0020_0000 >> k));
        add_exp(t - (e - x), k)
    } else {
        let t = from_hi(((0x3ff - k) << 20) as u32);
        add_exp(x - (e + t) + 1.0, k)
    }
}

/// log(1 + x), keeping the rounding error of 1 + x as a correction term.
pub(crate) fn log1p(x: f64) -> f64 {
    const LP: [f64; 8] = [
        0.0,
        6.666666666666735130e-01,
        3.999999999940941908e-01,
        2.857142874366239149e-01,
        2.222219843214978396e-01,
        1.818357216161805012e-01,
        1.531383769920937332e-01,
        1.479819860511658591e-01,
    ];
    let hx = hi_word(x) as i32;
    let ax = hx & 0x7fff_ffff;
    let mut k = 1;
    let mut f = 0.0;
    let mut c = 0.0;
    let mut hu = 0;
    if hx < 0x3fda_827a {
        if ax >= 0x3ff0_0000 {
            return if x == -1.0 { -TWO54 / 0.0 } else { (x - x) / (x - x) };
        }
        if ax < 0x3e20_0000 {
            return if ax < 0x3c90_0000 { x } else { x - x * x * 0.5 };
        }
        if hx > 0 || hx <= 0xbfd2_bec3_u32 as i32 {
            k = 0;
            f = x;
            hu = 1;
        }
    } else if hx >= 0x7ff0_0000 {
        return x + x;
    }
    if k != 0 {
        let mut u;
        if hx < 0x4340_0000 {
            u = 1.0 + x;
            hu = hi_word(u) as i32;
            k = (hu >> 20) - 1023;
            c = if k > 0 { 1.0 - (u - x) } else { x - (u - 1.0) };
            c /= u;
        } else {
            u = x;
            hu = hi_word(u) as i32;
            k = (hu >> 20) - 1023;
        }
        hu &= 0x000f_ffff;
        if hu < 0x6a09e {
            u = with_hi(u, (hu | 0x3ff0_0000) as u32);
        } else {
            k += 1;
            u = with_hi(u, (hu | 0x3fe0_0000) as u32);
            hu = (0x0010_0000 - hu) >> 2;
        }
        f = u - 1.0;
    }
    let hfsq = 0.5 * f * f;
    let kf = k as f64;
    if hu == 0 {
        if f == 0.0 {
            if k == 0 {
                return 0.0;
            }
            c += kf * LN2_LO;
            return kf * LN2_HI + c;
        }
        let r = hfsq * (1.0 - 0.66666666666666666 * f);
        if k == 0 {
            return f - r;
        }
        return kf * LN2_HI - ((r - (kf * LN2_LO + c)) - f);
    }
    let s = f / (2.0 + f);
    let z = s * s;
    let r1 = z * LP[1];
    let z2 = z * z;
    let r2 = LP[2] + z * LP[3];
    let z4 = z2 * z2;
    let r3 = LP[4] + z * LP[5];
    let z6 = z4 * z2;
    let r4 = LP[6] + z * LP[7];
    let r = r1 + z2 * r2 + z4 * r3 + z6 * r4;
    if k == 0 {
        return f - (hfsq - s * (hfsq + r));
    }
    kf * LN2_HI - ((hfsq - (s * (hfsq + r) + (kf * LN2_LO + c))) - f)
}

fn is_signaling(x: f64) -> bool {
    let b = x.to_bits() & 0x7fff_ffff_ffff_ffff;
    b > 0x7ff0_0000_0000_0000 && b & 0x0008_0000_0000_0000 == 0
}

/// sqrt(x*x + y*y) without overflow: scale into range, then sum the squares in split halves.
pub(crate) fn hypot(x: f64, y: f64) -> f64 {
    let mut ha = (hi_word(x) & 0x7fff_ffff) as i32;
    let mut hb = (hi_word(y) & 0x7fff_ffff) as i32;
    let mut a = x;
    let mut b = y;
    if hb > ha {
        a = y;
        b = x;
        let j = ha;
        ha = hb;
        hb = j;
    }
    a = with_hi(a, ha as u32);
    b = with_hi(b, hb as u32);
    if ha - hb > 0x3c0_0000 {
        return a + b;
    }
    let mut k: i32 = 0;
    if ha > 0x5f30_0000 {
        if ha >= 0x7ff0_0000 {
            let mut w = a + b;
            if is_signaling(a) || is_signaling(b) {
                return w;
            }
            if ((ha & 0xfffff) as u32 | lo_word(a)) == 0 {
                w = a;
            }
            if ((hb ^ 0x7ff0_0000) as u32 | lo_word(b)) == 0 {
                w = b;
            }
            return w;
        }
        ha -= 0x2580_0000;
        hb -= 0x2580_0000;
        k += 600;
        a = with_hi(a, ha as u32);
        b = with_hi(b, hb as u32);
    }
    if hb < 0x23d0_0000 {
        if hb <= 0x000f_ffff {
            if (hb as u32 | lo_word(b)) == 0 {
                return a;
            }
            let t1 = from_hi(0x7fd0_0000);
            b *= t1;
            a *= t1;
            k -= 1022;
            ha = hi_word(a) as i32;
            hb = hi_word(b) as i32;
            if hb > ha {
                let t = a;
                a = b;
                b = t;
                let j = ha;
                ha = hb;
                hb = j;
            }
        } else {
            ha += 0x2580_0000;
            hb += 0x2580_0000;
            k -= 600;
            a = with_hi(a, ha as u32);
            b = with_hi(b, hb as u32);
        }
    }
    let mut w = a - b;
    if w > b {
        let t1 = from_hi(ha as u32);
        let t2 = a - t1;
        w = (t1 * t1 - (b * (-b) - t2 * (a + t1))).sqrt();
    } else {
        a = a + a;
        let y1 = from_hi(hb as u32);
        let y2 = b - y1;
        let t1 = from_hi((ha + 0x0010_0000) as u32);
        let t2 = a - t1;
        w = (t1 * y1 - (w * (-w) - (t1 * y2 + t2 * b))).sqrt();
    }
    if k != 0 {
        w *= from_hi(0x3ff0_0000_u32.wrapping_add((k << 20) as u32));
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;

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

    const SPECIALS: [f64; 14] = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
        f64::MAX,
        -f64::MAX,
        f64::MIN_POSITIVE,
        -f64::MIN_POSITIVE,
        5e-324,
        -5e-324,
        0.5,
    ];

    /// A test input: random bits, a subnormal, an integer, a special, a value in [0.5, 2), or one
    /// up to 2^40 ulps from one of `edges`.
    fn sample(rng: &mut Rng, edges: &[f64]) -> f64 {
        let r = rng.next();
        let sign = if r & 1 == 0 { 1.0 } else { -1.0 };
        match rng.below(10) {
            0..=2 => f64::from_bits(rng.next()),
            3 => sign * f64::from_bits(rng.below(0x0010_0000_0000_0000)),
            4 => sign * (rng.below(2000) as f64 - 1000.0),
            5 => SPECIALS[rng.below(SPECIALS.len() as u64) as usize],
            6 => sign * f64::from_bits(0x3fe0_0000_0000_0000 + rng.below(0x0020_0000_0000_0000)),
            _ => {
                let e = edges[rng.below(edges.len() as u64) as usize];
                let span = 1u64 << (rng.below(40) + 1);
                let d = rng.below(span) as i64 - (span / 2) as i64;
                let v = f64::from_bits((e.to_bits() as i64).wrapping_add(d) as u64);
                if r & 2 == 0 {
                    v
                } else {
                    -v
                }
            }
        }
    }

    fn same(a: f64, b: f64) -> bool {
        a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
    }

    /// The host libm through std (not `libm::`, which will route to these ports): glibc 2.34's here.
    fn oracle(name: &str, x: f64, y: f64) -> f64 {
        match name {
            "log10" => x.log10(),
            "expm1" => x.exp_m1(),
            "log1p" => x.ln_1p(),
            _ => x.hypot(y),
        }
    }

    fn port(name: &str, x: f64, y: f64) -> f64 {
        match name {
            "log10" => log10(x),
            "expm1" => expm1(x),
            "log1p" => log1p(x),
            _ => hypot(x, y),
        }
    }

    fn edges(name: &str) -> Vec<f64> {
        let e: &[u64] = match name {
            "log10" => &[0x3ff0_0000_0000_0000, 0x0010_0000_0000_0000, 0x7ff0_0000_0000_0000, 0x4024_0000_0000_0000],
            "expm1" => &[
                0x4043_687a_0000_0000,
                0x4086_2e42_fefa_39ef,
                0x3fd6_2e42_0000_0000,
                0x3ff0_a2b2_0000_0000,
                0x3c90_0000_0000_0000,
                0x3fd0_0000_0000_0000,
                0x3fe6_2e42_fefa_39ef,
                0x4033_7f7d_1cf7_9abc,
                0x4043_8000_0000_0000,
            ],
            "log1p" => &[
                0x3fda_827a_0000_0000,
                0xbfd2_bec3_0000_0000,
                0x3e20_0000_0000_0000,
                0x3c90_0000_0000_0000,
                0x4340_0000_0000_0000,
                0x3ff0_0000_0000_0000,
                0x3ff6_a09e_0000_0000,
                0x3fe6_a09e_0000_0000,
                0x3eb0_0000_0000_0000,
            ],
            _ => &[
                0x5f30_0000_0000_0000,
                0x23d0_0000_0000_0000,
                0x0010_0000_0000_0000,
                0x3ff0_0000_0000_0000,
                0x7fe0_0000_0000_0000,
                0x43b0_0000_0000_0000,
            ],
        };
        e.iter().map(|b| f64::from_bits(*b)).collect()
    }

    /// The second hypot argument: a sample, a near-equal value, or one about 2^-d times x.
    fn hypot_y(rng: &mut Rng, x: f64) -> f64 {
        match rng.below(4) {
            0 => sample(rng, &edges("hypot")),
            1 => x * f64::from_bits(rng.next() & 0x800f_ffff_ffff_ffff | 0x3ff0_0000_0000_0000),
            _ => {
                let d = rng.below(66);
                let m = rng.next() & 0x800f_ffff_ffff_ffff;
                let ex = (x.to_bits() >> 52 & 0x7ff).saturating_sub(d);
                f64::from_bits(m | ex << 52)
            }
        }
    }

    fn oracle_run(name: &str) {
        if std::env::var("RJQ_GLIBC_ORACLE").map(|v| v == "1").unwrap_or(false) {
            let mut rng = Rng(0x9e37_79b9_7f4a_7c15 ^ (name.as_bytes()[3] as u64) << 32);
            let edges = edges(name);
            let mut bad = 0;
            let n = 4_000_000;
            for _ in 0..n {
                let x = sample(&mut rng, &edges);
                let y = if name == "hypot" { hypot_y(&mut rng, x) } else { 0.0 };
                let want = oracle(name, x, y);
                let got = port(name, x, y);
                if !same(want, got) {
                    bad += 1;
                    if bad <= 20 {
                        println!("{} {:016x} {:016x} want {:016x} got {:016x}", name, x.to_bits(), y.to_bits(), want.to_bits(), got.to_bits());
                    }
                }
            }
            println!("{}: {} inputs, {} mismatches", name, n, bad);
            assert_eq!(bad, 0);
        }
    }

    #[test]
    fn oracle_log10() {
        oracle_run("log10");
    }

    #[test]
    fn oracle_expm1() {
        oracle_run("expm1");
    }

    #[test]
    fn oracle_log1p() {
        oracle_run("log1p");
    }

    #[test]
    fn oracle_hypot() {
        oracle_run("hypot");
    }

    fn check_vectors(name: &str, text: &str) {
        let mut lines = 0;
        for line in text.lines() {
            let v: Vec<f64> = line.split(' ').map(|h| f64::from_bits(u64::from_str_radix(h, 16).unwrap())).collect();
            let (x, y, want) = if v.len() == 3 { (v[0], v[1], v[2]) } else { (v[0], 0.0, v[1]) };
            let got = port(name, x, y);
            assert!(same(got, want), "{} {}: got {:016x}", name, line, got.to_bits());
            lines += 1;
        }
        assert!(lines > 1000);
    }

    #[test]
    fn vectors_log10() {
        check_vectors("log10", include_str!("vectors/log10.txt"));
    }

    #[test]
    fn vectors_expm1() {
        check_vectors("expm1", include_str!("vectors/expm1.txt"));
    }

    #[test]
    fn vectors_log1p() {
        check_vectors("log1p", include_str!("vectors/log1p.txt"));
    }

    // Rattle proves no string over 64 KiB, so hypot's 2,500 vectors are in two files.
    #[test]
    fn vectors_hypot() {
        check_vectors("hypot", include_str!("vectors/hypot.txt"));
        check_vectors("hypot", include_str!("vectors/hypot_2.txt"));
    }
}
