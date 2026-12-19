// NOTICE: ported from glibc 2.34 (dbl-64 e_sinh.c, e_cosh.c, s_tanh.c, s_asinh.c, e_acosh.c, e_atanh.c);
// Copyright (C) 1993-2021 Free Software Foundation, Inc. GNU LGPL 2.1 or later; see NOTICE.

// glibc 2.34's sinh, cosh, tanh, asinh, acosh, atanh, ported step for step.
// These files have no fma variant, so every a*b+c stays two roundings.

use super::libm::{exp, exp_m1, ln, ln_1p};

const LN2: f64 = 6.93147180559945286227e-01;

fn high(x: f64) -> u32 {
    (x.to_bits() >> 32) as u32
}

pub(crate) fn sinh(x: f64) -> f64 {
    let jx = high(x);
    let ix = jx & 0x7fff_ffff;
    if ix >= 0x7ff0_0000 {
        return x + x;
    }
    let h = if (jx as i32) < 0 { -0.5 } else { 0.5 };
    if ix < 0x4036_0000 {
        // |x| < 22
        if ix < 0x3e30_0000 {
            return x;
        }
        let t = exp_m1(x.abs());
        if ix < 0x3ff0_0000 {
            return h * (2.0 * t - t * t / (t + 1.0));
        }
        return h * (t + t / (t + 1.0));
    }
    if ix < 0x4086_2e42 {
        return h * exp(x.abs());
    }
    if x.abs().to_bits() <= 0x4086_33ce_8fb9_f87d {
        // exp(|x|) overflows but sinh does not: square exp(|x|/2)
        let w = exp(0.5 * x.abs());
        let t = h * w;
        return t * w;
    }
    x * 1.0e307
}

pub(crate) fn cosh(x: f64) -> f64 {
    let ix = high(x) & 0x7fff_ffff;
    if ix < 0x4036_0000 {
        if ix < 0x3fd6_2e43 {
            // |x| < ln2/2
            if ix < 0x3c80_0000 {
                return 1.0;
            }
            let t = exp_m1(x.abs());
            let w = 1.0 + t;
            return 1.0 + (t * t) / (w + w);
        }
        let t = exp(x.abs());
        return 0.5 * t + 0.5 / t;
    }
    if ix < 0x4086_2e42 {
        return 0.5 * exp(x.abs());
    }
    if x.abs().to_bits() <= 0x4086_33ce_8fb9_f87d {
        let w = exp(0.5 * x.abs());
        let t = 0.5 * w;
        return t * w;
    }
    if ix >= 0x7ff0_0000 {
        return x * x;
    }
    f64::INFINITY
}

pub(crate) fn tanh(x: f64) -> f64 {
    let jx = high(x);
    let ix = jx & 0x7fff_ffff;
    if ix >= 0x7ff0_0000 {
        return if (jx as i32) >= 0 { 1.0 / x + 1.0 } else { 1.0 / x - 1.0 };
    }
    let z = if ix < 0x4036_0000 {
        if x == 0.0 {
            return x;
        }
        if ix < 0x3c80_0000 {
            // |x| < 2^-55
            return x * (1.0 + x);
        }
        if ix >= 0x3ff0_0000 {
            let t = exp_m1(2.0 * x.abs());
            1.0 - 2.0 / (t + 2.0)
        } else {
            let t = exp_m1(-2.0 * x.abs());
            -t / (t + 2.0)
        }
    } else {
        1.0
    };
    if (jx as i32) >= 0 {
        z
    } else {
        -z
    }
}

pub(crate) fn asinh(x: f64) -> f64 {
    let ix = high(x) & 0x7fff_ffff;
    if ix < 0x3e30_0000 {
        return x;
    }
    let w = if ix > 0x41b0_0000 {
        // |x| > 2^28
        if ix >= 0x7ff0_0000 {
            return x + x;
        }
        ln(x.abs()) + LN2
    } else {
        let xa = x.abs();
        if ix > 0x4000_0000 {
            ln(2.0 * xa + 1.0 / ((xa * xa + 1.0).sqrt() + xa))
        } else {
            let t = xa * xa;
            ln_1p(xa + t / (1.0 + (1.0 + t).sqrt()))
        }
    };
    w.copysign(x)
}

pub(crate) fn acosh(x: f64) -> f64 {
    let hx = x.to_bits() as i64;
    if hx > 0x4000_0000_0000_0000 {
        if hx >= 0x41b0_0000_0000_0000 {
            // x > 2^28, inf or NaN
            if hx >= 0x7ff0_0000_0000_0000 {
                return x + x;
            }
            return ln(x) + LN2;
        }
        let t = x * x;
        ln(2.0 * x - 1.0 / (x + (t - 1.0).sqrt()))
    } else if hx > 0x3ff0_0000_0000_0000 {
        let t = x - 1.0;
        ln_1p(t + (2.0 * t + t * t).sqrt())
    } else if hx == 0x3ff0_0000_0000_0000 {
        0.0
    } else {
        (x - x) / (x - x)
    }
}

pub(crate) fn atanh(x: f64) -> f64 {
    let xa = x.abs();
    let t = if xa < 0.5 {
        if xa < f64::from_bits(0x3e30_0000_0000_0000) {
            return x;
        }
        let t = xa + xa;
        0.5 * ln_1p(t + t * xa / (1.0 - xa))
    } else if xa < 1.0 {
        0.5 * ln_1p((xa + xa) / (1.0 - xa))
    } else if xa > 1.0 {
        return (x - x) / (x - x);
    } else {
        // +-1 or NaN
        return x / 0.0;
    };
    t.copysign(x)
}

#[cfg(test)]
mod tests {
    use super::super::libm as glibc;

    type F = fn(f64) -> f64;

    const FNS: [(&str, F, F, &str); 6] = [
        ("sinh", super::sinh, glibc::sinh, include_str!("vectors/sinh.txt")),
        ("cosh", super::cosh, glibc::cosh, include_str!("vectors/cosh.txt")),
        ("tanh", super::tanh, glibc::tanh, include_str!("vectors/tanh.txt")),
        ("asinh", super::asinh, glibc::asinh, include_str!("vectors/asinh.txt")),
        ("acosh", super::acosh, glibc::acosh, include_str!("vectors/acosh.txt")),
        // libm has no atanh and Rattle links no C; num::atanh is glibc's steps over std's log1p.
        ("atanh", super::atanh, super::super::math::atanh, include_str!("vectors/atanh.txt")),
    ];

    fn same(a: f64, b: f64) -> bool {
        (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits()
    }

    fn hex(s: Option<&str>) -> f64 {
        f64::from_bits(u64::from_str_radix(s.unwrap(), 16).unwrap())
    }

    #[test]
    fn glibc_hyp_vectors() {
        for (name, port, _, text) in FNS {
            let mut n = 0;
            for line in text.lines() {
                let mut it = line.split_whitespace();
                let (x, want) = (hex(it.next()), hex(it.next()));
                let got = port(x);
                assert!(same(got, want), "{name}({:016x}) = {:016x}, want {:016x}", x.to_bits(), got.to_bits(), want.to_bits());
                n += 1;
            }
            assert!(n >= 1500, "{name}: only {n} vectors");
        }
    }

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    fn edges(name: &str) -> Vec<f64> {
        let mut e = vec![f64::from_bits(0x3e30_0000_0000_0000), f64::from_bits(0x3c80_0000_0000_0000), 0.5, 1.0, 2.0, 22.0];
        match name {
            "sinh" | "cosh" => {
                e.extend([0x3fd6_2e43_0000_0000, 0x4086_2e42_0000_0000, 0x4086_33ce_8fb9_f87d].map(f64::from_bits))
            }
            "asinh" | "acosh" => e.extend([0x41b0_0000_0000_0000, 0x4000_0000_0000_0000].map(f64::from_bits)),
            _ => {}
        }
        e
    }

    /// The special values, a few thousand neighbours of every branch threshold, integers, then random.
    fn inputs(name: &str, rng: &mut Rng, n: usize) -> (Vec<f64>, usize) {
        let mut v = vec![0.0, -0.0, f64::INFINITY, f64::NEG_INFINITY, f64::NAN, -f64::NAN, f64::MIN_POSITIVE, 5e-324, f64::MAX];
        for e in edges(name) {
            for d in -2000i64..=2000 {
                let x = f64::from_bits((e.to_bits() as i64 + d) as u64);
                v.push(x);
                v.push(-x);
            }
        }
        for i in -1000..=1000 {
            v.push(i as f64);
        }
        let fixed = v.len();
        while v.len() < n {
            let r = rng.next();
            let s = if r & 16 == 0 { 1.0 } else { -1.0 };
            let x = match r % 4 {
                0 => f64::from_bits(rng.next()),
                1 => {
                    // log-uniform over 2^-60 .. 2^30
                    let e = (rng.next() % 90) + 1023 - 60;
                    s * f64::from_bits((e << 52) | (rng.next() >> 12))
                }
                2 => {
                    let u = (rng.next() >> 11) as f64 / (1u64 << 53) as f64;
                    s * match name {
                        "sinh" | "cosh" => u * 712.0,
                        "tanh" => u * 23.0,
                        "acosh" => 1.0 + u * 4.0,
                        "atanh" => u,
                        _ => u * 8.0,
                    }
                }
                _ => f64::from_bits(rng.next() & 0x800f_ffff_ffff_ffff),
            };
            v.push(x);
        }
        (v, fixed)
    }

    /// Run with RJQ_GLIBC_ORACLE=1; RJQ_GLIBC_VECTORS=<dir> also writes the vector files, RJQ_GLIBC_BENCH=1 times both.
    #[test]
    fn glibc_hyp_oracle() {
        if std::env::var("RJQ_GLIBC_ORACLE").as_deref() != Ok("1") {
            return;
        }
        let mut bad = 0;
        for (name, port, oracle, _) in FNS {
            let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
            let (xs, fixed) = inputs(name, &mut rng, 2_000_000);
            let mut miss = 0;
            for &x in &xs {
                let (got, want) = (port(x), oracle(x));
                if !same(got, want) {
                    if miss < 20 {
                        println!("{name} {:016x} want {:016x} got {:016x}", x.to_bits(), want.to_bits(), got.to_bits());
                    }
                    miss += 1;
                }
            }
            println!("{name}: {} inputs, {miss} mismatches", xs.len());
            bad += miss;
            if let Ok(dir) = std::env::var("RJQ_GLIBC_VECTORS") {
                let mut out = String::new();
                let mut line = |x: f64| out.push_str(&format!("{:016x} {:016x}\n", x.to_bits(), oracle(x).to_bits()));
                xs[..9].iter().for_each(|&x| line(x));
                xs[9..fixed].iter().step_by(fixed / 950).for_each(|&x| line(x));
                (0..900).for_each(|_| line(xs[fixed + (rng.next() % (xs.len() - fixed) as u64) as usize]));
                std::fs::write(format!("{dir}/{name}.txt"), out).unwrap();
            }
            if std::env::var("RJQ_GLIBC_BENCH").as_deref() == Ok("1") {
                let time = |f: F| {
                    let t = std::time::Instant::now();
                    let mut s = 0.0;
                    for &x in &xs[fixed..fixed + 1_000_000] {
                        s += f(std::hint::black_box(x));
                    }
                    std::hint::black_box(s);
                    t.elapsed().as_nanos() as f64 / 1e6
                };
                println!("{name}: port {:.1} ns/call, glibc {:.1} ns/call", time(port), time(oracle));
            }
        }
        assert_eq!(bad, 0);
    }
}
