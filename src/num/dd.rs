//! Double-double arithmetic (about 106 bits) for results that cancel badly in f64.

#[derive(Clone, Copy)]
pub struct Dd {
    pub hi: f64,
    pub lo: f64,
}

pub const PI: Dd = Dd { hi: 3.141592653589793, lo: 1.2246467991473532e-16 };
pub const LN_PI: Dd = Dd { hi: 1.1447298858494002, lo: 1.0265951162707826e-17 };
pub const LN2: Dd = Dd { hi: 0.6931471805599453, lo: 2.3190468138462996e-17 };
pub const HALF_LN_2PI: Dd = Dd { hi: 0.9189385332046728, lo: -3.8782941580672414e-17 };

fn two_sum(a: f64, b: f64) -> Dd {
    let s = a + b;
    let v = s - a;
    Dd { hi: s, lo: (a - (s - v)) + (b - v) }
}

fn quick(a: f64, b: f64) -> Dd {
    let s = a + b;
    Dd { hi: s, lo: b - (s - a) }
}

impl Dd {
    pub fn new(x: f64) -> Dd {
        Dd { hi: x, lo: 0.0 }
    }

    pub fn add(self, o: Dd) -> Dd {
        let s = two_sum(self.hi, o.hi);
        let t = two_sum(self.lo, o.lo);
        let u = quick(s.hi, s.lo + t.hi);
        quick(u.hi, u.lo + t.lo)
    }

    pub fn neg(self) -> Dd {
        Dd { hi: -self.hi, lo: -self.lo }
    }

    pub fn sub(self, o: Dd) -> Dd {
        self.add(o.neg())
    }

    pub fn mul(self, o: Dd) -> Dd {
        let p = self.hi * o.hi;
        let e = self.hi.mul_add(o.hi, -p);
        quick(p, e + (self.hi * o.lo + self.lo * o.hi))
    }

    pub fn mul_f(self, b: f64) -> Dd {
        self.mul(Dd::new(b))
    }

    pub fn div(self, o: Dd) -> Dd {
        let q1 = self.hi / o.hi;
        let r = self.sub(o.mul_f(q1));
        let q2 = r.hi / o.hi;
        let r = r.sub(o.mul_f(q2));
        let q3 = r.hi / o.hi;
        quick(q1, q2).add(Dd::new(q3))
    }

    pub fn to_f64(self) -> f64 {
        self.hi + self.lo
    }
}

/// e^x for |x| below about 700.
pub fn exp(x: Dd) -> Dd {
    let k = (x.hi / LN2.hi).round();
    let r = x.sub(LN2.mul_f(k));
    let r = Dd { hi: r.hi / 1024.0, lo: r.lo / 1024.0 };
    let mut term = Dd::new(1.0);
    let mut sum = Dd::new(1.0);
    let mut n = 1;
    while n <= 14 {
        term = term.mul(r).div(Dd::new(n as f64));
        sum = sum.add(term);
        n += 1;
    }
    let mut i = 0;
    while i < 10 {
        sum = sum.mul(sum);
        i += 1;
    }
    let scale = 2f64.powi(k as i32);
    Dd { hi: sum.hi * scale, lo: sum.lo * scale }
}

/// Natural log of a positive value, by one Newton step from the f64 log.
pub fn ln(a: Dd) -> Dd {
    let x0 = Dd::new(a.hi.ln());
    x0.add(a.mul(exp(x0.neg())).sub(Dd::new(1.0)))
}

// sin(pi*g) for 0 <= g <= 0.25 by Taylor series.
fn sin_pi_small(g: f64) -> Dd {
    let t = PI.mul_f(g);
    let t2 = t.mul(t);
    let mut term = t;
    let mut sum = t;
    let mut n = 1;
    while n < 14 {
        term = term.mul(t2).div(Dd::new(((2 * n) * (2 * n + 1)) as f64)).neg();
        sum = sum.add(term);
        n += 1;
    }
    sum
}

// cos(pi*g) for 0 <= g <= 0.25 by Taylor series.
fn cos_pi_small(g: f64) -> Dd {
    let t = PI.mul_f(g);
    let t2 = t.mul(t);
    let mut term = Dd::new(1.0);
    let mut sum = Dd::new(1.0);
    let mut n = 1;
    while n < 14 {
        term = term.mul(t2).div(Dd::new(((2 * n - 1) * (2 * n)) as f64)).neg();
        sum = sum.add(term);
        n += 1;
    }
    sum
}

/// |sin(pi*f)| for 0 < f < 1, with f exact.
pub fn abs_sin_pi(f: f64) -> Dd {
    let g = if f > 0.5 { 1.0 - f } else { f };
    if g <= 0.25 { sin_pi_small(g) } else { cos_pi_small(0.5 - g) }
}

// B(2k) / (2k(2k-1)) for the Stirling series, as exact numerator/denominator pairs.
const STIRLING: [(f64, f64); 12] = [
    (1.0, 12.0),
    (-1.0, 360.0),
    (1.0, 1260.0),
    (-1.0, 1680.0),
    (1.0, 1188.0),
    (-691.0, 360360.0),
    (1.0, 156.0),
    (-3617.0, 122400.0),
    (43867.0, 244188.0),
    (-174611.0, 125400.0),
    (77683.0, 5796.0),
    (-236364091.0, 1506960.0),
];

/// log Gamma(w) for 2 <= w < 64, shifting up to z >= 40 for Stirling.
pub fn lgamma_pos(w: f64) -> Dd {
    let mut z = Dd::new(w);
    let mut prod = Dd::new(1.0);
    while z.hi < 40.0 {
        prod = prod.mul(z);
        z = z.add(Dd::new(1.0));
    }
    let lz = ln(z);
    let mut r = z.sub(Dd::new(0.5)).mul(lz).sub(z).add(HALF_LN_2PI);
    let zi = Dd::new(1.0).div(z);
    let zi2 = zi.mul(zi);
    let mut p = zi;
    let mut k = 0;
    while k < STIRLING.len() {
        let c = Dd::new(STIRLING[k].0).div(Dd::new(STIRLING[k].1));
        r = r.add(c.mul(p));
        p = p.mul(zi2);
        k += 1;
    }
    r.sub(ln(prod))
}
