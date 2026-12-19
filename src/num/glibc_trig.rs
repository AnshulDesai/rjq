// NOTICE: ported from glibc 2.34 (dbl-64 s_sin.c, s_tan.c, branred.c, usncs.h, utan.h, utan.tbl, branred.h, sincostab.c, dla.h);
// Copyright (C) 2001-2021 Free Software Foundation, Inc. GNU LGPL 2.1 or later; see NOTICE.

// glibc 2.34's sin, cos and tan as x86-64 runs them: the -mfma builds (__sin_fma, __cos_fma, __tan_fma).
// Each mul_add is an operation GCC fused in that build; __branred has no fused operations.
#![allow(dead_code)]

fn f(bits: u64) -> f64 {
    f64::from_bits(bits)
}

fn hi_word(x: f64) -> i32 {
    (x.to_bits() >> 32) as i32
}

fn lo_word(x: f64) -> i32 {
    x.to_bits() as u32 as i32
}

// usncs.h and s_sin.c
const S1: u64 = 0xbfc5555555555555;
const S2: u64 = 0x3f81111111110ece;
const S3: u64 = 0xbf2a01a019db08b8;
const S4: u64 = 0x3ec71de27b9a7ed9;
const S5: u64 = 0xbe5addffc2fcdf59;
const BIG: u64 = 0x42c8000000000000;
const HP0: u64 = 0x3ff921fb54442d18;
const HP1: u64 = 0x3c91a62633145c07;
const MP1: u64 = 0x3ff921fb58000000;
const MP2: u64 = 0xbe4dde973c000000;
const PP3: u64 = 0xbc8cb3b398000000;
const PP4: u64 = 0xbacd747f23e32ed7;
const HPINV: u64 = 0x3fe45f306dc9c883;
const TOINT: u64 = 0x4338000000000000;
const SN3: u64 = 0xbfc5555555555515;
const SN5: u64 = 0x3f811110e829872f;
const CS2: u64 = 0x3fe0000000000000;
const CS4: u64 = 0xbfa5555555555535;
const CS6: u64 = 0x3f56c16bedd9e239;

/// sin(a + da) for |a| < 0.126 by Taylor series.
fn taylor_sin(xx: f64, a: f64, da: f64) -> f64 {
    let p = f(S5).mul_add(xx, f(S4)).mul_add(xx, f(S3)).mul_add(xx, f(S2)).mul_add(xx, f(S1));
    a + p.mul_add(a, -(0.5 * da)).mul_add(xx, da)
}

/// The table entry nearest |x| as (sn, ssn, cs, ccs), and |x| less its point.
fn table(ax: f64) -> (f64, f64, f64, f64, f64) {
    let u = f(BIG) + ax;
    let k = (lo_word(u) << 2) as usize;
    let r = ax - (u - f(BIG));
    (f(SINCOSTAB[k]), f(SINCOSTAB[k + 1]), f(SINCOSTAB[k + 2]), f(SINCOSTAB[k + 3]), r)
}

fn do_cos(x: f64, dx: f64) -> f64 {
    let dx = if x < 0.0 { -dx } else { dx };
    let (sn, ssn, cs, ccs, r) = table(x.abs());
    let x = r + dx;
    let xx = x * x;
    let s = (x * xx).mul_add(f(SN5).mul_add(xx, f(SN3)), x);
    let c = xx * f(CS6).mul_add(xx, f(CS4)).mul_add(xx, f(CS2));
    cs + (-s).mul_add(sn, (-c).mul_add(cs, (-s).mul_add(ssn, ccs)))
}

fn do_sin(x: f64, dx: f64) -> f64 {
    if x.abs() < 0.126 {
        return taylor_sin(x * x, x, dx);
    }
    let dx = if x <= 0.0 { -dx } else { dx };
    let (sn, ssn, cs, ccs, r) = table(x.abs());
    let xx = r * r;
    let s = r + (r * xx).mul_add(f(SN5).mul_add(xx, f(SN3)), dx);
    let c = r.mul_add(dx, xx * f(CS6).mul_add(xx, f(CS4)).mul_add(xx, f(CS2)));
    let cor = cs.mul_add(s, (-c).mul_add(sn, s.mul_add(ccs, ssn)));
    (sn + cor).copysign(x)
}

/// x reduced by multiples of pi/2 for |x| < 105414350, as (a, da, n mod 4).
fn reduce_sincos(x: f64) -> (f64, f64, i32) {
    let t = x.mul_add(f(HPINV), f(TOINT));
    let xn = t - f(TOINT);
    let y = (-xn).mul_add(f(MP2), (-xn).mul_add(f(MP1), x));
    let t2 = (-xn).mul_add(f(PP3), y);
    let db = (-xn).mul_add(f(PP3), y - t2);
    let b = (-xn).mul_add(f(PP4), t2);
    (b, db + (-xn).mul_add(f(PP4), t2 - b), lo_word(t) & 3)
}

fn do_sincos(a: f64, da: f64, n: i32) -> f64 {
    let r = if n & 1 != 0 { do_cos(a, da) } else { do_sin(a, da) };
    if n & 2 != 0 {
        -r
    } else {
        r
    }
}

pub(crate) fn sin(x: f64) -> f64 {
    let k = hi_word(x) & 0x7fffffff;
    if k < 0x3e500000 {
        x
    } else if k < 0x3feb6000 {
        do_sin(x, 0.0)
    } else if k < 0x400368fd {
        do_cos(f(HP0) - x.abs(), f(HP1)).copysign(x)
    } else if k < 0x419921fb {
        let (a, da, n) = reduce_sincos(x);
        do_sincos(a, da, n)
    } else if k < 0x7ff00000 {
        let (a, da, n) = branred(x);
        do_sincos(a, da, n)
    } else {
        x / x
    }
}

// s_sincos.c has no -mfma build: sincos runs the baseline object, so these are s_sin.c's
// do_sin, do_cos, TAYLOR_SIN and reduce_sincos as written, with nothing fused.

fn taylor_sin_plain(xx: f64, a: f64, da: f64) -> f64 {
    let p = (((f(S5) * xx + f(S4)) * xx + f(S3)) * xx + f(S2)) * xx + f(S1);
    a + ((p * a - 0.5 * da) * xx + da)
}

fn do_cos_plain(x: f64, dx: f64) -> f64 {
    let dx = if x < 0.0 { -dx } else { dx };
    let (sn, ssn, cs, ccs, r) = table(x.abs());
    let x = r + dx;
    let xx = x * x;
    let s = x + x * xx * (f(SN3) + xx * f(SN5));
    let c = xx * (f(CS2) + xx * (f(CS4) + xx * f(CS6)));
    cs + ((ccs - s * ssn - cs * c) - sn * s)
}

fn do_sin_plain(x: f64, dx: f64) -> f64 {
    if x.abs() < 0.126 {
        return taylor_sin_plain(x * x, x, dx);
    }
    let dx = if x <= 0.0 { -dx } else { dx };
    let (sn, ssn, cs, ccs, r) = table(x.abs());
    let xx = r * r;
    let s = r + (dx + r * xx * (f(SN3) + xx * f(SN5)));
    let c = r * dx + xx * (f(CS2) + xx * (f(CS4) + xx * f(CS6)));
    let cor = (ssn + s * ccs - sn * c) + cs * s;
    (sn + cor).copysign(x)
}

fn reduce_sincos_plain(x: f64) -> (f64, f64, i32) {
    let t = x * f(HPINV) + f(TOINT);
    let xn = t - f(TOINT);
    let y = (x - xn * f(MP1)) - xn * f(MP2);
    let t1 = xn * f(PP3);
    let t2 = y - t1;
    let db = (y - t2) - t1;
    let t1 = xn * f(PP4);
    let b = t2 - t1;
    (b, db + ((t2 - b) - t1), lo_word(t) & 3)
}

/// s_sincos.c: both at once. For 0.855469 <= |x| < 2.426265 its sin takes the split reduction
/// cos uses, so it can differ from sin alone in the last bit.
pub(crate) fn sincos(x: f64) -> (f64, f64) {
    let k = hi_word(x) & 0x7fffffff;
    if k < 0x400368fd {
        if k < 0x3e400000 {
            return (x, 1.0);
        }
        if k < 0x3feb6000 {
            return (do_sin_plain(x, 0.0), do_cos_plain(x, 0.0));
        }
        let y = f(HP0) - x.abs();
        let a = y + f(HP1);
        let da = (y - a) + f(HP1);
        return (do_cos_plain(a, da).copysign(x), do_sin_plain(a, da));
    }
    if k >= 0x7ff00000 {
        return (x / x, x / x);
    }
    let (mut a, mut da, n) = if k < 0x419921fb { reduce_sincos_plain(x) } else { branred(x) };
    let n = n & 3;
    if n == 1 || n == 2 {
        a = -a;
        da = -da;
    }
    let s = do_sin_plain(a, da);
    let c = do_cos_plain(a, da);
    let c = if n & 2 != 0 { -c } else { c };
    if n & 1 != 0 { (c, s) } else { (s, c) }
}

pub(crate) fn cos(x: f64) -> f64 {
    let k = hi_word(x) & 0x7fffffff;
    if k < 0x3e400000 {
        1.0
    } else if k < 0x3feb6000 {
        do_cos(x, 0.0)
    } else if k < 0x400368fd {
        let y = f(HP0) - x.abs();
        let a = y + f(HP1);
        do_sin(a, (y - a) + f(HP1))
    } else if k < 0x419921fb {
        let (a, da, n) = reduce_sincos(x);
        do_sincos(a, da, n + 1)
    } else if k < 0x7ff00000 {
        let (a, da, n) = branred(x);
        do_sincos(a, da, n + 1)
    } else {
        x / x
    }
}

// branred.h: 2/pi in base 2^24.
const TOVERP: [f64; 75] = [
    10680707.0, 7228996.0, 1387004.0, 2578385.0, 16069853.0, 12639074.0, 9804092.0, 4427841.0, 16666979.0,
    11263675.0, 12935607.0, 2387514.0, 4345298.0, 14681673.0, 3074569.0, 13734428.0, 16653803.0, 1880361.0,
    10960616.0, 8533493.0, 3062596.0, 8710556.0, 7349940.0, 6258241.0, 3772886.0, 3769171.0, 3798172.0,
    8675211.0, 12450088.0, 3874808.0, 9961438.0, 366607.0, 15675153.0, 9132554.0, 7151469.0, 3571407.0,
    2607881.0, 12013382.0, 4155038.0, 6285869.0, 7677882.0, 13102053.0, 15825725.0, 473591.0, 9065106.0,
    15363067.0, 6271263.0, 9264392.0, 5636912.0, 4652155.0, 7056368.0, 13614112.0, 10155062.0, 1944035.0,
    9527646.0, 15080200.0, 6658437.0, 6231200.0, 6832269.0, 16767104.0, 5075751.0, 3212806.0, 1398474.0,
    7579849.0, 6349435.0, 12618859.0, 4703257.0, 12806093.0, 14477321.0, 2786137.0, 12875403.0, 9837734.0,
    14528324.0, 13719321.0, 343717.0,
];
const BR_T576_HI: i32 = 0x63f00000;
const BR_TM600: u64 = 0x1a70000000000000;
const BR_TM24: u64 = 0x3e70000000000000;
const BR_BIG: u64 = 0x4338000000000000;
const BR_BIG1: u64 = 0x4358000000000000;
// branred.h's mp2 is shorter than usncs.h's.
const BR_MP2: u64 = 0xbe4dde9740000000;
const SPLIT: f64 = 134217729.0;

/// One half of x (x1 or x2) times 2/pi, as (b, bb, sum) with sum the integer part.
fn branred_part(xi: f64) -> (f64, f64, f64) {
    let big = f(BR_BIG);
    let k = (((hi_word(xi) >> 20) & 2047) - 450) / 24;
    let k = if k < 0 { 0 } else { k };
    let mut gor = f(((BR_T576_HI - ((k * 24) << 20)) as u32 as u64) << 32);
    let mut r = [0.0f64; 6];
    for i in 0..6 {
        r[i] = xi * TOVERP[k as usize + i] * gor;
        gor *= f(BR_TM24);
    }
    let mut sum = 0.0;
    for i in 0..3 {
        let s = (r[i] + big) - big;
        sum += s;
        r[i] -= s;
    }
    let mut t = 0.0;
    for i in 0..6 {
        t += r[5 - i];
    }
    let bb = (((((r[0] - t) + r[1]) + r[2]) + r[3]) + r[4]) + r[5];
    let s = (t + big) - big;
    sum += s;
    t -= s;
    let b = t + bb;
    let bb = (t - b) + bb;
    let s = (sum + f(BR_BIG1)) - f(BR_BIG1);
    (b, bb, sum - s)
}

/// Payne-Hanek reduction of x by pi/2, as (a, aa, n mod 4).
fn branred(x: f64) -> (f64, f64, i32) {
    let x = x * f(BR_TM600);
    let t = x * SPLIT;
    let x1 = t - (t - x);
    let x2 = x - x1;
    let (b1, bb1, sum1) = branred_part(x1);
    let (b2, bb2, sum2) = branred_part(x2);
    let mut sum = sum1 + sum2;
    let mut b = b1 + b2;
    let bb = if b1.abs() > b2.abs() { (b1 - b) + b2 } else { (b2 - b) + b1 };
    if b > 0.5 {
        b -= 1.0;
        sum += 1.0;
    } else if b < -0.5 {
        b += 1.0;
        sum -= 1.0;
    }
    let s = b + (bb + bb1 + bb2);
    let t = ((b - s) + bb) + (bb1 + bb2);
    let b = s * SPLIT;
    let t1 = b - (b - s);
    let t2 = s - t1;
    let b = s * f(HP0);
    let bb = (((t1 * f(MP1) - b) + t1 * f(BR_MP2)) + t2 * f(MP1)) + (t2 * f(BR_MP2) + s * f(HP1) + t * f(HP0));
    let s = b + bb;
    (s, (b - s) + bb, (sum as i32) & 3)
}

// utan.h
const D3: u64 = 0x3fd5555555555555;
const D5: u64 = 0x3fc11111111107c6;
const D7: u64 = 0x3faba1ba1cdb8745;
const D9: u64 = 0x3f9664ed49cfc666;
const D11: u64 = 0x3f82385a3cf2e4ea;
const E0: u64 = 0x3fd5555555554dbd;
const E1: u64 = 0x3fc11112e0a6b45f;
const MFFTNHF: u64 = 0xc02f000000000000;
const G1: u64 = 0x3e4b096c00000000;
const G2: u64 = 0x3faf212d00000000;
const G3: u64 = 0x3fe92f1a00000000;
const G4: u64 = 0x4039000000000000;
const G5: u64 = 0x4197d78400000000;
const MP3: u64 = 0xbc8cb3b399d747f2;

fn eadd(x: f64, y: f64) -> (f64, f64) {
    let z = x + y;
    (z, if x.abs() > y.abs() { (x - z) + y } else { (y - z) + x })
}

fn tan_odd(a2: f64) -> f64 {
    f(D11).mul_add(a2, f(D9)).mul_add(a2, f(D7)).mul_add(a2, f(D5)).mul_add(a2, f(D3))
}

/// For the table point xi nearest ya: (pz, fi, gi), with pz the polynomial at ya - xi + yya.
fn tan_table(ya: f64, yya: f64) -> (f64, f64, f64) {
    let i = 256.0f64.mul_add(ya, f(MFFTNHF)) as usize;
    let z = (ya - f(XFG[3 * i])) + yya;
    let z2 = z * z;
    let pz = (z * z2).mul_add(z2.mul_add(f(E1), f(E0)), z);
    (pz, f(XFG[3 * i + 1]), f(XFG[3 * i + 2]))
}

/// tan, or -cot when n is odd, of the reduced argument a + da.
fn tan_reduced(a: f64, da: f64, n: i32) -> f64 {
    let (ya, yya, sy) = if a < 0.0 { (-a, -da, -1.0) } else { (a, da, 1.0) };
    if ya <= f(G2) {
        let a2 = a * a;
        let t2 = (a * a2).mul_add(tan_odd(a2), da);
        if n == 0 {
            return a + t2;
        }
        let (b, db) = eadd(a, t2);
        let c = 1.0 / b;
        let u = c * b;
        let uu = c.mul_add(b, -u);
        let cc = (-c).mul_add(db, ((1.0 - u) - uu) + 0.0) / b;
        let z = c + cc;
        return -(z + ((c - z) + cc));
    }
    let (pz, fi, gi) = tan_table(ya, yya);
    if n != 0 {
        -sy * (gi - pz * (fi + gi) / (fi + pz))
    } else {
        sy * (fi + pz * (gi + fi) / (gi - pz))
    }
}

pub(crate) fn tan(x: f64) -> f64 {
    if hi_word(x) & 0x7ff00000 == 0x7ff00000 {
        return x - x;
    }
    let w = x.abs();
    if w <= f(G1) {
        return x;
    }
    if w <= f(G2) {
        let x2 = x * x;
        return (x * x2).mul_add(tan_odd(x2), x);
    }
    if w <= f(G3) {
        let (pz, fi, gi) = tan_table(w, 0.0);
        let s = if x < 0.0 { -1.0 } else { 1.0 };
        return s * (fi + pz * (gi + fi) / (gi - pz));
    }
    let t = x.mul_add(f(HPINV), f(TOINT));
    let xn = t - f(TOINT);
    let t1 = (-xn).mul_add(f(MP2), (-xn).mul_add(f(MP1), x));
    let n = lo_word(t) & 1;
    if w <= f(G4) {
        let a = (-xn).mul_add(f(MP3), t1);
        return tan_reduced(a, (-xn).mul_add(f(MP3), t1 - a), n);
    }
    if w <= f(G5) {
        let t = (-xn).mul_add(f(PP3), t1);
        let da = (-xn).mul_add(f(PP3), t1 - t);
        let a = (-xn).mul_add(f(PP4), t);
        let (a, da) = eadd(a, (-xn).mul_add(f(PP4), t - a) + da);
        return tan_reduced(a, da, n);
    }
    let (a, da, n) = branred(x);
    let (a, da) = eadd(a, da);
    tan_reduced(a, da, n & 1)
}

const SINCOSTAB: [u64; 440] = [
    0x0000000000000000, 0x0000000000000000, 0x3ff0000000000000, 0x0000000000000000,
    0x3f7fffeaaaaeeeef, 0xbc1e45e2ec67b77c, 0x3fefffc000155552, 0x3c8f4a01a0196dae,
    0x3f8fffaaaaeeeed5, 0xbc02ab639a9f0777, 0x3fefff000155549f, 0x3c828a28a03a5ef3,
    0x3f97ff7001033255, 0x3bfefe2b51527336, 0x3feffdc006bff7e6, 0x3c8ae6dae86977bd,
    0x3f9ffeaaaeeee86f, 0xbc3cd406fb224ae2, 0x3feffc00155527d3, 0xbc83b54492d89b5b,
    0x3fa3feb2b12d45d5, 0x3c34ec54203d1c11, 0x3feff9c03414a7ba, 0x3c6991f4be6c59bf,
    0x3fa7fdc01032fba9, 0xbc4599bdf46e997a, 0x3feff7006bfdf99f, 0xbc78b3b560648d5f,
    0x3fabfc6d78586dac, 0x3c18e4fd03dbf236, 0x3feff3c0c8103a31, 0x3c74856dbddc0e66,
    0x3faffaaaeeed4edb, 0xbc42d16d32684b69, 0x3feff0015549f4d3, 0x3c8328387b99426f,
    0x3fb1fc343d808bef, 0xbc5f3d32e6f3be4f, 0x3fefebc222a8ef9f, 0x3c57934934f54c77,
    0x3fb3facb12d1755b, 0xbc5921915299468c, 0x3fefe7034129ef6f, 0xbc6cbf4337c96f97,
    0x3fb5f911fd10b737, 0xbc50184f02be9102, 0x3fefe1c4c3c873eb, 0xbc35a9c9057c4a02,
    0x3fb7f701032550e4, 0x3c3afc2d1800501a, 0x3fefdc06bf7e6b9b, 0x3c831902b535f8db,
    0x3fb9f4902d55d1f9, 0x3c52696d7eac1dc1, 0x3fefd5c94b43e000, 0xbc62e768cb4f92f9,
    0x3fbbf1b78568391d, 0x3c5e91841dea4cc8, 0x3fefcf0c800e99b1, 0x3c6ea3d786d186ac,
    0x3fbdee6f16c1cce6, 0xbc450f8e2fb71673, 0x3fefc7d078d1bc88, 0x3c8075d2447db685,
    0x3fbfeaaeee86ee36, 0xbc4afcb2bcc6f03b, 0x3fefc015527d5bd3, 0x3c8b68f35094efb8,
    0x3fc0f3378ddd71d1, 0x3c6d8468724f0f9e, 0x3fefb7db2bfe0695, 0x3c821dadf4f65ab1,
    0x3fc1f0d3d7afceaf, 0xbc66ef95099769a5, 0x3fefaf22263c4bd3, 0xbc552ace133a2769,
    0x3fc2ee285e4ab88f, 0xbc6e4d0f05dee058, 0x3fefa5ea641c36f2, 0x3c404da6ed17cc7c,
    0x3fc3eb312c5d66cb, 0x3c647d666b66cb91, 0x3fef9c340a7cc428, 0x3c8c5b6b063b7462,
    0x3fc4e7ea4dc5f27b, 0x3c5949db2ac072fc, 0x3fef91ff40374d01, 0xbc67d03f4d3a9e4c,
    0x3fc5e44fcfa126f3, 0xbc66f443063f89b6, 0x3fef874c2e1eecf6, 0xbc8c6514e1332b16,
    0x3fc6e05dc05a4d4c, 0xbbd32c5c8b81c940, 0x3fef7c1afeffde24, 0xbc78f55bc47540b1,
    0x3fc7dc102fbaf2b5, 0x3c45ab50e23c97c3, 0x3fef706bdf9ece1c, 0xbc8698c80c36dcb4,
    0x3fc8d7632efaa944, 0xbc620fa262cbb953, 0x3fef643efeb82acd, 0x3c76b00ac1fe28ac,
    0x3fc9d252d0cec312, 0x3c59c43d80b1137d, 0x3fef57948cff6797, 0x3c6e3a0d3e03b1d5,
    0x3fcaccdb297a0765, 0xbc59883b57d6cdeb, 0x3fef4a6cbd1e3a79, 0x3c813df0edaebb57,
    0x3fcbc6f84edc6199, 0x3c69c1a56a7b0cab, 0x3fef3cc7c3b3d16e, 0xbc621a3ad28a3494,
    0x3fccc0a6588289a3, 0xbc6868d09bc87c6b, 0x3fef2ea5d753ffed, 0x3c8cc4215f56d583,
    0x3fcdb9e15fb5a5d0, 0xbc632e20d6cc6fc2, 0x3fef20073086649f, 0x3c7b940416c1984b,
    0x3fceb2a57f8ae5a3, 0xbc60be06af572ceb, 0x3fef10ec09c5873b, 0x3c8d9072762c1283,
    0x3fcfaaeed4f31577, 0xbc615d88508e32b8, 0x3fef01549f7deea1, 0x3c8d3c1e99e5cafd,
    0x3fd0515cbf65155c, 0xbc79b8c29dfd8ec8, 0x3feef141300d2f26, 0xbc82aa1b08ded372,
    0x3fd0cd00cef36436, 0xbc79fb0a0c93e2b5, 0x3feee0b1fbc0f11c, 0xbc4bfd2380bbc3b1,
    0x3fd14861aa94ddeb, 0xbc6be881b5b615a4, 0x3feecfa744d5efa1, 0xbc556d0a4af541d0,
    0x3fd1c37d64c6b876, 0x3c746076fe0dcff5, 0x3feebe214f76efa8, 0xbc802f9f12ba543e,
    0x3fd23e52111aaf36, 0xbc74f080334eff18, 0x3feeac2061bbaf4f, 0x3c62c1d53e94658d,
    0x3fd2b8ddc43eb49f, 0x3c61553899f2d807, 0x3fee99a4c3a7cd83, 0xbc82264b1bc53ce8,
    0x3fd3331e94049f87, 0x3c7e0cb6b40c302c, 0x3fee86aebf29a9ed, 0x3c89397afdbb58a7,
    0x3fd3ad129769d3d8, 0x3c003d5504878398, 0x3fee733ea0193d40, 0xbc86428b3546ce13,
    0x3fd426b7e69ee697, 0xbc7f09c75705c59f, 0x3fee5f54b436e9d0, 0x3c87eb0fd02fc8bc,
    0x3fd4a00c9b0f3d20, 0x3c7823ba6bb08ead, 0x3fee4af14b2a449c, 0xbc868ca02e8a6833,
    0x3fd5190ecf68a77a, 0x3c7b357155eef0f3, 0x3fee3614b680d6a5, 0xbc727793aa015237,
    0x3fd591bc9fa2f597, 0x3c67c74bac3fe0cb, 0x3fee20bf49acd6c1, 0xbc5660aec7ef636c,
    0x3fd60a1429078775, 0x3c5b1fd80ba89133, 0x3fee0af15a03dbce, 0x3c5fe8e702771ae6,
    0x3fd682138a38d7f7, 0xbc7d889202444aad, 0x3fedf4ab3ebd875e, 0xbc8e2d8a7e6736c4,
    0x3fd6f9b8e33a0255, 0x3c742bc14ee9da0d, 0x3feddded50f228d6, 0xbc6e80c8d42ba2bf,
    0x3fd7710255764214, 0xbc66ead7314bb6ce, 0x3fedc6b7eb995912, 0x3c54b364776dcd35,
    0x3fd7e7ee03c86d4e, 0xbc7b63bcdabf5af2, 0x3fedaf0b6b888e83, 0x3c8a249e2b5e5cea,
    0x3fd85e7a12826949, 0x3c78a40e9b5face0, 0x3fed96e82f71a9dc, 0x3c8ff61bd5d2039d,
    0x3fd8d4a4a774992f, 0x3c744a02ea766326, 0x3fed7e4e97e17b4a, 0xbc63b770352bed94,
    0x3fd94a6be9f546c5, 0xbc769ce13e683f58, 0x3fed653f073e4040, 0xbc876236434bec37,
    0x3fd9bfce02e80510, 0x3c709e39a320b0a4, 0x3fed4bb9e1c619e0, 0x3c8f34bb77858f61,
    0x3fda34c91cc50cca, 0xbc5a310e3b50cecd, 0x3fed31bf8d8d7c06, 0x3c7e60dd3089cbdd,
    0x3fdaa95b63a09277, 0xbc66293eb13c0381, 0x3fed1750727d94f0, 0x3c80d52b1ec1a48e,
    0x3fdb1d8305321617, 0xbc7ae242cb99f519, 0x3fecfc6cfa52ad9f, 0x3c88b5b5508f2a0d,
    0x3fdb913e30dbac43, 0xbc7e38ad2f6c3ff1, 0x3fece115909a82e5, 0x3c81f139bb31109a,
    0x3fdc048b17b140a3, 0x3c619fe6757e9fa7, 0x3fecc54aa2b2972e, 0x3c64ee162ba83a98,
    0x3fdc7767ec7fd19e, 0xbc5eb14d1a3d5826, 0x3feca90c9fc67d0b, 0xbc646a81485e3462,
    0x3fdce9d2e3d4a51f, 0xbc62fc8a12dae298, 0x3fec8c5bf8ce1a84, 0x3c7ab3d1a1590123,
    0x3fdd5bca34047661, 0x3c728a44a75fc29c, 0x3fec6f39208be53b, 0xbc8741dbfbaadb42,
    0x3fddcd4c15329c9a, 0x3c70d4c6e171fd9a, 0x3fec51a48b8b175e, 0xbc61bbb43b9aa880,
    0x3fde3e56c1582a69, 0xbc50a4821099f88f, 0x3fec339eb01ddd81, 0xbc8caaf5ee82c5c0,
    0x3fdeaee8744b05f0, 0xbc5789b43c9b027d, 0x3fec1528065b7d50, 0xbc8892111312e828,
    0x3fdf1eff6bc4f97b, 0x3c717212f8a7525c, 0x3febf641081e7536, 0x3c8b7bd71628a9a1,
    0x3fdf8e99e76abc97, 0x3c59d950af2d00a3, 0x3febd6ea310294f5, 0x3c731bbcc88c109d,
    0x3fdffdb628d2f57a, 0x3c6f4a992e905b6a, 0x3febb723fe630f32, 0x3c772bd2452d0a39,
    0x3fe0362939c69955, 0xbc82d8cd78397b01, 0x3feb96eeef58840e, 0x3c545a3cc78fade0,
    0x3fe06d3686946e5b, 0x3c83f5ae4538ff1b, 0x3feb764b84b704c2, 0xbc8f5848c21b389b,
    0x3fe0a4021e9e1001, 0xbc86f643a13914f6, 0x3feb553a410c104e, 0x3c58ff7947027a16,
    0x3fe0da8b26b5672e, 0xbc8a58def0bee909, 0x3feb33bba89c8948, 0x3c8ea6a51d1f6ca9,
    0x3fe110d0c4b69c3b, 0x3c8d918998809981, 0x3feb11d04162a4c6, 0x3c71dd561efbc0c2,
    0x3fe146d21f8b7f82, 0x3c7bf9535e2739a8, 0x3feaef78930bd275, 0xbc7f836279746f94,
    0x3fe17c8e5f2eedb0, 0x3c635e57102e2488, 0x3feaccb526f69de5, 0x3c88fb6a8dd6b6cc,
    0x3fe1b204acb02fdd, 0xbc5f190c70cbb5ff, 0x3feaa98688308913, 0xbc0b83d607cd5070,
    0x3fe1e7343236574c, 0x3c722a3fa4f41d5a, 0x3fea85ed4373e02d, 0x3c69be06385ec792,
    0x3fe21c1c1b0394cf, 0x3c5e5b324b23aa31, 0x3fea61e9e72586af, 0x3c858330e2fd453f,
    0x3fe250bb93788bbb, 0x3c7ea3d02457bcce, 0x3fea3d7d0352bdcf, 0xbc868dbaeca19669,
    0x3fe28511c917a067, 0xbc801df1d9a16b70, 0x3fea18a729aee445, 0x3c395e25736c0358,
    0x3fe2b91dea88421e, 0xbc8fa371db216ab0, 0x3fe9f368ed912f85, 0xbc81d200c5791606,
    0x3fe2ecdf279a3082, 0x3c8d3557e0e7e37e, 0x3fe9cdc2e3f25e5c, 0x3c83f99112993f62,
    0x3fe32054b148bc4f, 0x3c8f6b42095a135b, 0x3fe9a7b5a36a6514, 0x3c8722cfcc9fa7a9,
    0x3fe3537db9be0367, 0x3c6b327e7af040f0, 0x3fe98141c42e1310, 0x3c8d1ff80488f08d,
    0x3fe386597456282b, 0xbc710fada93b07a8, 0x3fe95a67e00cb1fd, 0xbc80befda21f862d,
    0x3fe3b8e715a2840a, 0xbc797653a7d2f07b, 0x3fe93328926d9e92, 0xbc8bb77003600cda,
    0x3fe3eb25d36cd53a, 0xbc5be570e1570fc0, 0x3fe90b84784ddaf7, 0xbc70feb10ab93b87,
    0x3fe41d14e4ba6790, 0x3c84608fd287ecf5, 0x3fe8e37c303d9ad1, 0xbc6463a4b53d4bf8,
    0x3fe44eb381cf386b, 0xbc83ed6c1e6a5505, 0x3fe8bb105a5dc900, 0x3c8863e03e9474c1,
    0x3fe48000e431159f, 0xbc8b194a7463ed10, 0x3fe89241985d871f, 0x3c8c48d9c413ed84,
    0x3fe4b0fc46aab761, 0x3c20da05738cc59a, 0x3fe869108d77a6c6, 0x3c7338ffe2bfe9dd,
    0x3fe4e1a4e54ed51b, 0xbc8a492f89b7c76a, 0x3fe83f7dde701ca0, 0xbc4152cf609bc6e8,
    0x3fe511f9fd7b351c, 0xbc85c0e861c48831, 0x3fe8158a31916d5d, 0xbc6de8b90b8228de,
    0x3fe541facddbb724, 0x3c7232c28520d391, 0x3fe7eb362eaa1488, 0x3c5a1d65a4a5959f,
    0x3fe571a6966d59b3, 0x3c5c843b4d0fb198, 0x3fe7c0827f09e54f, 0xbc6c73d6d72aee68,
    0x3fe5a0fc98813a12, 0xbc8d82e2b7d4227b, 0x3fe7956fcd7f6543, 0xbc8ab276e9d45ae4,
    0x3fe5cffc16bf8f0d, 0x3c896cb370eb578a, 0x3fe769fec655211f, 0xbc6827d5cf8c68c5,
    0x3fe5fea4552a9e57, 0x3c80b6cef7ee20b7, 0x3fe73e30174efba1, 0xbc65d3ae3d94ad5f,
    0x3fe62cf49921ac79, 0xbc8edd9855b6241a, 0x3fe712046fa77678, 0x3c8425b0a5029c81,
    0x3fe65aec2963e755, 0x3c8126f96b71053c, 0x3fe6e57c800cf55e, 0x3c860286dedbd0a6,
    0x3fe6888a4e134b2f, 0xbc86b7d37644d5e6, 0x3fe6b898fa9efb5d, 0x3c715ac786ccf4b2,
    0x3fe6b5ce50b7821a, 0xbc65d5158f702e0f, 0x3fe68b5a92eb6253, 0xbc89a91ad985f89c,
    0x3fe6e2b77c40bde1, 0xbc70e729857fad53, 0x3fe65dc1fdeb8cba, 0xbc597c1b47337c77,
    0x3fe70f451d0a8c40, 0x3c697ede3885770d, 0x3fe62fcff20191c7, 0x3c6d9143895756ef,
    0x3fe73b7680dea578, 0xbc72248306dc12a2, 0x3fe6018526f563df, 0x3c846ca5e0e432d0,
    0x3fe7674af6f7b524, 0x3c7e9d3f94ac84a8, 0x3fe5d2e255f1f17a, 0x3c80314104c8892b,
    0x3fe792c1d0041d52, 0xbc8abf05eeb354eb, 0x3fe5a3e839824077, 0x3c8428aa2759be62,
    0x3fe7bdda5e28b3c2, 0x3c4ad1197ccd0393, 0x3fe574978d8e83f2, 0x3c8f4714af282d23,
    0x3fe7e893f5037959, 0x3c80eefbaa650c4c, 0x3fe544f10f592ca5, 0xbc8e7ae8e6c7a62f,
    0x3fe812ede9ae4ba4, 0xbc87830adf402dda, 0x3fe514f57d7bf3da, 0x3c747a108073c259,
];

const XFG: [u64; 558] = [
    0x3fb000001e519d60, 0x3fb0055796c4e240, 0x402ff554628127b7,
    0x3fb100001b1a7010, 0x3fb10668aab892b7, 0x402e12c7be3fdf74,
    0x3fb200002505e350, 0x3fb2079bff547824, 0x402c65c5de853633,
    0x3fb2fffffcdc4252, 0x3fb308f35eb16c68, 0x402ae5dae56be74f,
    0x3fb3ffffe3ff849f, 0x3fb40a71154999cc, 0x40298c43046b7352,
    0x3fb4ffffedc9590f, 0x3fb50c17429bdd80, 0x4028538491b5d674,
    0x3fb6000000ee83f7, 0x3fb60de7da80cc21, 0x40273724ef21a2a7,
    0x3fb6ffffeb05ea41, 0x3fb70fe4b8c51bea, 0x40263370fae562ff,
    0x3fb7ffffdc0515f7, 0x3fb812101db54498, 0x402545530e7eab5c,
    0x3fb8ffffe384d7ab, 0x3fb9146c2a8d3727, 0x40246a33fd57f3fd,
    0x3fb9ffffe4832347, 0x3fba16fad50e1050, 0x40239fe2c5537a96,
    0x3fbb0000274540e3, 0x3fbb19be7ae68517, 0x4022e4813637e946,
    0x3fbbfffffebf2e9b, 0x3fbc1cb88369cd19, 0x4022367617aef223,
    0x3fbd000023529045, 0x3fbd1febc11d7ef7, 0x4021945fb8e43d4e,
    0x3fbdffffd872a829, 0x3fbe23598ee4d6b7, 0x4020fd0c76195d5f,
    0x3fbeffffff323b84, 0x3fbf2704ec9073e5, 0x40206f713020200f,
    0x3fc000000ce79195, 0x3fc01577bc30cc61, 0x401fd549d6564a88,
    0x3fc07fffee40e918, 0x3fc0978d8279ac01, 0x401edbb59294bc03,
    0x3fc100000cc091fd, 0x3fc119c544dfb2f7, 0x401df0bb067d8e18,
    0x3fc180000d9936a1, 0x3fc19c1fb9085a4b, 0x401d131a71ce3629,
    0x3fc1ffffed5f3188, 0x3fc21e9dee74bf2d, 0x401c41b6ff0cd655,
    0x3fc2800005f06a51, 0x3fc2a141550b313f, 0x401b7b921702e6d2,
    0x3fc2fffffe3d339e, 0x3fc3240aa75f76df, 0x401abfc8fcb6409d,
    0x3fc37fffed888d6f, 0x3fc3a6fb13cc5db7, 0x401a0d8f8ed5320d,
    0x3fc4000002ca050d, 0x3fc42a13e25776bb, 0x4019642dfa84c2bc,
    0x3fc47ffff2531f5c, 0x3fc4ad55deb73404, 0x4018c2fef86e9035,
    0x3fc5000013774992, 0x3fc530c27d0ee307, 0x4018296c370caf35,
    0x3fc57fffedddcb2d, 0x3fc5b45a5db4347d, 0x401796ee52190c0e,
    0x3fc5fffff41949a0, 0x3fc6381f13bf986a, 0x40170b092d2255fd,
    0x3fc67ffff834d3a1, 0x3fc6bc118ec85952, 0x4016854c62cf2268,
    0x3fc6fffffd9106ea, 0x3fc74032f298f6f7, 0x401605511f4f84a9,
    0x3fc780000f649a4f, 0x3fc7c4846ca53abc, 0x40158ab94809d175,
    0x3fc7ffffef06bbd8, 0x3fc84906df7d76ad, 0x4015152edd2b30a6,
    0x3fc88000021c6334, 0x3fc8cdbbd965f986, 0x4014a46251b74296,
    0x3fc8fffff38d0756, 0x3fc952a428e173c7, 0x4014380b17b59ebd,
    0x3fc98000104efca1, 0x3fc9d7c14644d23c, 0x4013cfe5cb1eabd5,
    0x3fca000009417b30, 0x3fca5d14096d76aa, 0x40136bb4b3723db0,
    0x3fca7fffeb1c23ec, 0x3fcae29dab60288d, 0x40130b3e783071d7,
    0x3fcafffffb171c13, 0x3fcb685fa221a96b, 0x4012ae4dd8c0747d,
    0x3fcb80000aba44be, 0x3fcbee5aecdf241f, 0x401254b1c6fad63b,
    0x3fcc0000113d2a3e, 0x3fcc7490b3e92543, 0x4011fe3c9a62c035,
    0x3fcc7ffff49e00ce, 0x3fccfb020f59eab0, 0x4011aac3e956a631,
    0x3fcd000005f611ab, 0x3fcd81b089e6844e, 0x40115a1ff391268d,
    0x3fcd800014764ceb, 0x3fce089d27debf0d, 0x40110c2bfbc84740,
    0x3fce000014bcea76, 0x3fce8fc916dbc820, 0x4010c0c5a00ca48e,
    0x3fce7ffffd7995bd, 0x3fcf173588b50424, 0x401077ccbe02169a,
    0x3fcf00000cc35436, 0x3fcf9ee3fd21a40b, 0x401031231ee7ffe8,
    0x3fcf800001d1da33, 0x3fd0136ab7dbe15c, 0x400fd95977d559e5,
    0x3fd00000060c13b2, 0x3fd05785aaad4f18, 0x400f549e2675d182,
    0x3fd0400003885492, 0x3fd09bc3660542d7, 0x400ed3e2df3f5fec,
    0x3fd08000052f5a13, 0x3fd0e0249a195045, 0x400e56f8fa68f2c8,
    0x3fd0c00002ba1af5, 0x3fd124a9e2e7f24b, 0x400dddb4bffe633f,
    0x3fd0fffff76642c1, 0x3fd16953e162ffe6, 0x400d67ed0311d5d5,
    0x3fd14000033602f0, 0x3fd1ae235f49508e, 0x400cf57ab8708266,
    0x3fd17ffffefd1a13, 0x3fd1f318db2a9ba1, 0x400c86398d11009e,
    0x3fd1bffff718365d, 0x3fd238350c41e3ac, 0x400c1a06e02be47c,
    0x3fd1ffffff001e00, 0x3fd27d78b2f6395e, 0x400bb0c1f2fe9a85,
    0x3fd23ffffe425a6a, 0x3fd2c2e4618faabe, 0x400b4a4c190b18df,
    0x3fd28000059ec1db, 0x3fd30878d8583884, 0x400ae6880cd82bc2,
    0x3fd2c000000dd081, 0x3fd34e36affdb6d8, 0x400a855a5270fc15,
    0x3fd2fffffc1dcd2b, 0x3fd3941ea95875bc, 0x400a26a8aa9502b6,
    0x3fd33ffff6c0d4a0, 0x3fd3da31739845f5, 0x4009ca5a4d2573a0,
    0x3fd3800006b16793, 0x3fd4206fdbc088f0, 0x400970579344e33a,
    0x3fd3c00007358fa3, 0x3fd466da6f23311d, 0x4009188a5aa612ea,
    0x3fd3fffffc3b18cf, 0x3fd4ad71e9282e6b, 0x4008c2dd641e643d,
    0x3fd44000000dd2a8, 0x3fd4f4371fa3f2d1, 0x40086f3c6072f821,
    0x3fd47ffffbb43713, 0x3fd53b2ab3ac333c, 0x40081d943da56692,
    0x3fd4bffffb113bf4, 0x3fd5824d6e8ed9c2, 0x4007cdd2a8add00f,
    0x3fd4fffff7f087c9, 0x3fd5c9a007446496, 0x40077fe6444588eb,
    0x3fd54000088b3814, 0x3fd61123564125f9, 0x400733be6281a765,
    0x3fd57ffff7d55966, 0x3fd658d7e194a5d5, 0x4006e94b73b47d1f,
    0x3fd5c00008bf2490, 0x3fd6a0beb775b28d, 0x4006a07e15b6ec28,
    0x3fd6000009fa853f, 0x3fd6e8d865a66cfd, 0x400659481c701269,
    0x3fd6400007595fca, 0x3fd73125c0556a7c, 0x4006139bbaae9d02,
    0x3fd68000031687da, 0x3fd779a792e2cfd0, 0x4005cf6bcae0882b,
    0x3fd6bffff5c8cfe2, 0x3fd7c25e9fb452ed, 0x40058cabc561f1cd,
    0x3fd6fffff81df231, 0x3fd80b4bcfb4dab5, 0x40054b4f8d3ca5d3,
    0x3fd73ffffa71385e, 0x3fd8546fe007a9b6, 0x40050b4bb3b22176,
    0x3fd78000024a9c2b, 0x3fd89dcba7fcf5cf, 0x4004cc953159cbe1,
    0x3fd7c00002eb62b8, 0x3fd8e75fec0ba5cf, 0x40048f218731eeea,
    0x3fd80000054a52d1, 0x3fd9312d8bb822e9, 0x400452e69170a729,
    0x3fd83ffff93a00a3, 0x3fd97b354bb9ad2a, 0x400417daae924e7f,
    0x3fd87ffffbdc91c1, 0x3fd9c5782771b601, 0x4003ddf478855799,
    0x3fd8bffff6d215e6, 0x3fda0ff6e0ea4a0b, 0x4003a52b189a0989,
    0x3fd9000002f734ef, 0x3fda5ab2736bf579, 0x40036d75e9244ca6,
    0x3fd9400004eef8b4, 0x3fdaa5ab9fb6e3d0, 0x400336ccc9089cb7,
    0x3fd98000041ec76a, 0x3fdaf0e35176c7e4, 0x40030127cb0b9506,
    0x3fd9c00008044e47, 0x3fdb3c5a77071224, 0x4002cc7f50d75ec7,
    0x3fda000001f8235b, 0x3fdb8811e725782e, 0x400298cc18fbfb37,
    0x3fda3ffffb8c6f08, 0x3fdbd40a97b086f3, 0x40026607154de04b,
    0x3fda7ffffb3d63e1, 0x3fdc20457d9a3b8a, 0x400234297e60bfbb,
    0x3fdabffff5f45c48, 0x3fdc6cc37b8d45e6, 0x4002032cdb1ace69,
    0x3fdb00000508b34c, 0x3fdcb985a27e8d37, 0x4001d30ad4459a2b,
    0x3fdb40000a84710c, 0x3fdd068cc3e50155, 0x4001a3bd775034dd,
    0x3fdb7ffff692e9d8, 0x3fdd53d9c49d6627, 0x4001753efe18066a,
    0x3fdbc0000280f14d, 0x3fdda16de4e81013, 0x40014789a38ea052,
    0x3fdc0000001121d1, 0x3fddef49eac018f0, 0x40011a9820b8be0c,
    0x3fdc3ffffef662aa, 0x3fde3d6eea0c7070, 0x4000ee6532f46ccd,
    0x3fdc800009845818, 0x3fde8bddf36a8b1b, 0x4000c2ebcac73476,
    0x3fdcbffffb0493bf, 0x3fdeda97e0c60d10, 0x40009827251c7836,
    0x3fdcfffffd52961f, 0x3fdf299defb3e44b, 0x40006e1274e459f5,
    0x3fdd3ffffe2319a4, 0x3fdf78f117139490, 0x400044a93e737e94,
    0x3fdd7ffffa4de596, 0x3fdfc892638f49e8, 0x40001be7231057a5,
    0x3fddbffffe729a69, 0x3fe00c417c6ab019, 0x3fffe78fbf612660,
    0x3fde000009d66802, 0x3fe03461f6b883cf, 0x3fff988ebc05a87c,
    0x3fde3ffffb211657, 0x3fe05cab191db8e8, 0x3fff4ac37bcfe6be,
    0x3fde80000a3f068a, 0x3fe0851d95fb54f0, 0x3ffefe26144ca408,
    0x3fdec00001adb060, 0x3fe0adb9dc7b54f9, 0x3ffeb2af5ebe52a7,
    0x3fdeffffff5c0d01, 0x3fe0d68092550a8d, 0x3ffe68580d71fdf0,
    0x3fdf3ffff93d5fcc, 0x3fe0ff7245cb4374, 0x3ffe1f193cce5040,
    0x3fdf7ffffa0dd18f, 0x3fe1288f944dd508, 0x3ffdd6ec298b874d,
    0x3fdfbffffd3a9f1a, 0x3fe151d913750f3e, 0x3ffd8fca5806a27e,
    0x3fdffffffc481400, 0x3fe17b4f598944ca, 0x3ffd49ad82532170,
    0x3fe01fffff53786c, 0x3fe1a4f307d83d47, 0x3ffd048f851bffeb,
    0x3fe03ffffee301b7, 0x3fe1cec4b8a6a382, 0x3ffcc06a7c519db6,
    0x3fe06000006e36bf, 0x3fe1f8c5114eb8be, 0x3ffc7d38a34d6786,
    0x3fe07ffffd60aa43, 0x3fe222f4abeccecb, 0x3ffc3af477342ac4,
    0x3fe0a000037762e8, 0x3fe24d543f99efe8, 0x3ffbf99875f54fab,
    0x3fe0bfffff1c6921, 0x3fe277e4598e35d0, 0x3ffbb91f8addd186,
    0x3fe0dfffff07154b, 0x3fe2a2a5b6bc3986, 0x3ffb79848301646d,
    0x3fe1000002fcdda4, 0x3fe2cd9902a59f1e, 0x3ffb3ac2705219bf,
    0x3fe1200001ce1140, 0x3fe2f8bedf0a67c2, 0x3ffafcd49ab8ae2a,
    0x3fe1400004d0f355, 0x3fe3241808fcc7bf, 0x3ffabfb6497b9a36,
    0x3fe1600000fb0c8a, 0x3fe34fa52471618b, 0x3ffa83630d26d117,
    0x3fe18000026f10b3, 0x3fe37b66f7579056, 0x3ffa47d66b4cf4b1,
    0x3fe19ffffd0978f8, 0x3fe3a75e290cc78c, 0x3ffa0d0c36c21315,
    0x3fe1bffffd94840b, 0x3fe3d38b85b4e4a4, 0x3ff9d30032f2ecef,
    0x3fe1dffffbda1ea1, 0x3fe3ffefbf3cee2f, 0x3ff999ae6770fed8,
    0x3fe1fffffc989533, 0x3fe42c8b9c27900c, 0x3ff96112e0d9f1ac,
    0x3fe22000012b8d26, 0x3fe4595fe11975ca, 0x3ff92929cdaa4e80,
    0x3fe2400004f4d6af, 0x3fe4866d4d224131, 0x3ff8f1ef815c34e8,
    0x3fe25ffffcc07bda, 0x3fe4b3b498b7d010, 0x3ff8bb6073e7ffa1,
    0x3fe28000042d9639, 0x3fe4e136b64540d1, 0x3ff88578f4374938,
    0x3fe2a00003be29a0, 0x3fe50ef452bffd96, 0x3ff85035c0042c06,
    0x3fe2bffffaa91f12, 0x3fe53cee3e2f4e0d, 0x3ff81b938542df07,
    0x3fe2dffffe884891, 0x3fe56b256c1a2470, 0x3ff7e78ee422ea70,
    0x3fe2fffffe87152b, 0x3fe5999a9beaaaa1, 0x3ff7b424d18fe9b3,
    0x3fe31fffffc1a721, 0x3fe5c84eafe0e564, 0x3ff78152338db8d4,
    0x3fe33fffff70a372, 0x3fe5f74282191d64, 0x3ff74f141122bcae,
    0x3fe360000436e836, 0x3fe62676fde6ccff, 0x3ff71d677644252c,
    0x3fe37ffffcbe9641, 0x3fe655ecee9ffdaf, 0x3ff6ec49a6fc0515,
    0x3fe39fffffb6d6ca, 0x3fe685a55e67a1e1, 0x3ff6bbb7bc2ae969,
    0x3fe3c00004934fec, 0x3fe6b5a12cc07d75, 0x3ff68baf10b02ef8,
    0x3fe3e00003f5cf7f, 0x3fe6e5e13e59def6, 0x3ff65c2d0e61500f,
    0x3fe4000005280ad9, 0x3fe7166691ab4c3e, 0x3ff62d2f19f01c90,
    0x3fe42000049efb65, 0x3fe7473218af3b9d, 0x3ff5feb2b86465e4,
    0x3fe440000035ccb6, 0x3fe77844cb4ff1e5, 0x3ff5d0b57c455428,
    0x3fe4600003346717, 0x3fe7a99fba258778, 0x3ff5a334f4392254,
    0x3fe4800003002575, 0x3fe7db43d836768f, 0x3ff5762edcf97e0c,
    0x3fe4a000055bf381, 0x3fe80d3235edeefa, 0x3ff549a0ea46e31f,
    0x3fe4c00004ce10e3, 0x3fe83f6bd67dc1a8, 0x3ff51d88ed82bcc4,
    0x3fe4e000016c60e1, 0x3fe871f1ca0aaf31, 0x3ff4f1e4bdacbf16,
    0x3fe4ffffff966f0a, 0x3fe8a4c52bff2dae, 0x3ff4c6b23917657e,
    0x3fe520000076e6eb, 0x3fe8d7e7175651e8, 0x3ff49bef4f459b05,
    0x3fe5400003d12d3b, 0x3fe90b58a976ed56, 0x3ff47199fdf24af4,
    0x3fe55ffffce7fa8d, 0x3fe93f1af03a3a09, 0x3ff447b05f13234b,
    0x3fe580000331b46a, 0x3fe9732f38e83134, 0x3ff41e3068d8b41b,
    0x3fe59ffffc14848e, 0x3fe9a7968471b489, 0x3ff3f5185de3aa73,
    0x3fe5bffffb7cd395, 0x3fe9dc5224a8b955, 0x3ff3cc664f8fff15,
    0x3fe5e000000dcc40, 0x3fea11634df5b93e, 0x3ff3a41875853228,
    0x3fe6000002efd2fc, 0x3fea46cb30d16323, 0x3ff37c2d187962ae,
    0x3fe61ffffeb8088a, 0x3fea7c8b053920c0, 0x3ff354a2891769a9,
    0x3fe6400000f3ca06, 0x3feab2a428a1911a, 0x3ff32d770a6f0a4a,
    0x3fe65ffffe9ec2f4, 0x3feae917d4ce7239, 0x3ff306a90751a948,
    0x3fe6800003d43966, 0x3feb1fe7708b998a, 0x3ff2e036d7a153c7,
    0x3fe69ffffab67783, 0x3feb57142e575464, 0x3ff2ba1f05006cb6,
    0x3fe6bffffcb65f89, 0x3feb8e9f981efd2f, 0x3ff2945fe948d9f7,
    0x3fe6dffffc5609a9, 0x3febc68afaed6ff1, 0x3ff26ef81533411e,
    0x3fe6fffffc4eef86, 0x3febfed7c62205fe, 0x3ff249e60e70978c,
    0x3fe72000004d98b3, 0x3fec3787716968ad, 0x3ff2252861be7751,
    0x3fe73ffffc155075, 0x3fec709b5ec6fd4e, 0x3ff200bdb5d53311,
    0x3fe760000498c203, 0x3fecaa15323d08c1, 0x3ff1dca493433f65,
    0x3fe77fffff1e5636, 0x3fece3f64147c12c, 0x3ff1b8dbbfe294a8,
    0x3fe7a0000226d45a, 0x3fed1e404120eb7f, 0x3ff19561d15f8278,
    0x3fe7c0000250a5aa, 0x3fed58f4b112a1e1, 0x3ff172358a59d565,
    0x3fe7e0000482f82e, 0x3fed94153576bdf0, 0x3ff14f55a22a1c5b,
    0x3fe800000205003e, 0x3fedcfa364d69ff7, 0x3ff12cc0e37eb26f,
    0x3fe81ffffbf99411, 0x3fee0ba0ebf98f51, 0x3ff10a7616ddd5d6,
    0x3fe840000248e3a3, 0x3fee480f9bb7f565, 0x3ff0e873fb84e05c,
    0x3fe860000145c157, 0x3fee84f10a10b3ab, 0x3ff0c6b97cbd7b1e,
    0x3fe88000022631b9, 0x3feec2470be1f047, 0x3ff0a5456d0b3ee6,
    0x3fe8a000045f7828, 0x3fef00136c45ba1c, 0x3ff08416af2a0f09,
    0x3fe8bfffffc686cf, 0x3fef3e57f03c824b, 0x3ff0632c33502220,
    0x3fe8dffffd8644c6, 0x3fef7d168774261d, 0x3ff04284dd5b3019,
    0x3fe8fffffe4e7937, 0x3fefbc511a99a641, 0x3ff0221f9f69840b,
    0x3fe920000435251f, 0x3feffc099eb22390, 0x3ff001fb6f7c51e8,
];

#[cfg(test)]
mod tests {
    use super::super::libm;

    type Pair = (fn(f64) -> f64, fn(f64) -> f64);
    const FNS: [(&str, Pair); 3] =
        [("sin", (super::sin, libm::host::sin)), ("cos", (super::cos, libm::host::cos)), ("tan", (super::tan, libm::host::tan))];

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn unit(&mut self) -> f64 {
            (self.next() >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    #[test]
    fn sincos_oracle() {
        if !env_is("RJQ_GLIBC_ORACLE") {
            return;
        }
        let xs = inputs(2_000_000);
        let mut bad = 0;
        for &x in &xs {
            let (gs, gc) = super::sincos(x);
            let (ws, wc) = libm::host::sin_cos(x);
            if !same(gs, ws) || !same(gc, wc) {
                if bad < 20 {
                    println!("sincos {:016x} want {:016x} {:016x} got {:016x} {:016x}", x.to_bits(), ws.to_bits(), wc.to_bits(), gs.to_bits(), gc.to_bits());
                }
                bad += 1;
            }
        }
        println!("sincos: {} inputs, {} mismatches", xs.len(), bad);
        assert_eq!(bad, 0);
    }

    fn env_is(name: &str) -> bool {
        std::env::var(name).map(|v| v == "1").unwrap_or(false)
    }

    /// Inputs that once differed while this port was written.
    const SEEN: [u64; 0] = [];

    fn same(a: f64, b: f64) -> bool {
        a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
    }

    /// Branch thresholds of s_sin.c and s_tan.c, and table cell edges, as positive doubles.
    fn edges() -> Vec<f64> {
        let mut v: Vec<f64> = [0x3e400000u64, 0x3e500000, 0x3feb6000, 0x400368fd, 0x419921fb, 0x7fe00000]
            .iter()
            .map(|&h| f64::from_bits(h << 32))
            .collect();
        v.extend([super::G1, super::G2, super::G3, super::G4, super::G5].iter().map(|&b| f64::from_bits(b)));
        v.extend([0.126, 1.5707963267948966, 0.7853981633974483, 105414350.0, 1e8, 25.0]);
        v.extend((0..110).map(|k| (k as f64 + 0.5) / 128.0));
        v.extend((0..202).map(|i| (i as f64 + 15.5) / 256.0));
        v
    }

    /// The oracle's inputs: special values, edges, multiples of pi/2, then random doubles of every kind.
    fn inputs(n: usize) -> Vec<f64> {
        let mut v = vec![0.0, -0.0, f64::INFINITY, f64::NEG_INFINITY, f64::NAN, f64::MIN_POSITIVE, 5e-324, f64::MAX];
        for e in edges() {
            let b = e.to_bits();
            for d in 0..64u64 {
                for x in [f64::from_bits(b + d), f64::from_bits(b - d)] {
                    v.push(x);
                    v.push(-x);
                }
            }
        }
        let mut r = Rng(0x9e3779b97f4a7c15);
        for k in 1..20000u64 {
            let m = if k < 10000 { k as f64 } else { (r.next() >> (r.next() % 60)) as f64 };
            let x = m * std::f64::consts::FRAC_PI_2;
            for d in 0..3u64 {
                v.push(f64::from_bits(x.to_bits() + d));
                v.push(-f64::from_bits(x.to_bits() - d));
            }
        }
        while v.len() < n {
            let x = match r.next() % 8 {
                0 => f64::from_bits(r.next()),
                1 => (r.unit() - 0.5) * 8.0,
                2 => (r.unit() - 0.5) * 200.0,
                3 => (r.unit() - 0.5) * 2.2e8,
                4 => f64::from_bits((r.next() % 1100) << 52 | r.next() >> 12),
                5 => f64::from_bits((1 << 63) | (1023 + r.next() % 1024) << 52 | r.next() >> 12),
                6 => (r.next() % 2_000_000_000) as f64 - 1e9,
                _ => f64::from_bits(r.next() >> 12),
            };
            v.push(x);
        }
        v
    }

    #[test]
    fn trig_oracle() {
        if !env_is("RJQ_GLIBC_ORACLE") {
            return;
        }
        let xs = inputs(2_100_000);
        for (name, (port, glibc)) in FNS {
            let bad: Vec<f64> = xs.iter().copied().filter(|&x| !same(port(x), glibc(x))).collect();
            for x in bad.iter().take(20) {
                println!(
                    "{name} {:016x} want {:016x} got {:016x}",
                    x.to_bits(),
                    glibc(*x).to_bits(),
                    port(*x).to_bits()
                );
            }
            println!("{name}: {} inputs, {} mismatches", xs.len(), bad.len());
            assert!(bad.is_empty(), "{name} differs from glibc");
        }
        if env_is("RJQ_GLIBC_WRITE_VECTORS") {
            let mut pick: Vec<f64> = xs[..8].to_vec();
            pick.extend(SEEN.iter().map(|&b| f64::from_bits(b)));
            for e in edges() {
                let b = e.to_bits();
                pick.extend([e, -e, f64::from_bits(b + 1), -f64::from_bits(b - 1)]);
            }
            let mut r = Rng(12345);
            while pick.len() < 1750 {
                pick.push(xs[(r.next() % xs.len() as u64) as usize]);
            }
            for (name, (_, glibc)) in FNS {
                let text: String =
                    pick.iter().map(|x| format!("{:016x} {:016x}\n", x.to_bits(), glibc(*x).to_bits())).collect();
                // cargo runs tests from the package root; Rattle has no CARGO_MANIFEST_DIR.
                let path = format!("src/num/vectors/{name}.txt");
                std::fs::write(path, text).unwrap();
            }
        }
    }

    fn check(name: &str, text: &str, port: fn(f64) -> f64) {
        let mut n = 0;
        for line in text.lines() {
            let mut w = line.split(' ').map(|h| f64::from_bits(u64::from_str_radix(h, 16).unwrap()));
            let (x, want) = (w.next().unwrap(), w.next().unwrap());
            let got = port(x);
            assert!(same(got, want), "{name}({:016x}) = {:016x}, want {:016x}", x.to_bits(), got.to_bits(), want.to_bits());
            n += 1;
        }
        assert!(n > 1000, "{name}: only {n} vectors");
    }

    #[test]
    fn trig_vectors() {
        check("sin", include_str!("vectors/sin.txt"), super::sin);
        check("cos", include_str!("vectors/cos.txt"), super::cos);
        check("tan", include_str!("vectors/tan.txt"), super::tan);
    }

    #[test]
    fn trig_speed() {
        if !env_is("RJQ_GLIBC_ORACLE") {
            return;
        }
        let xs: Vec<f64> = inputs(400_000)[200_000..].iter().map(|x| if x.is_finite() { *x % 1e6 } else { 1.0 }).collect();
        for (name, (port, glibc)) in FNS {
            for (who, g) in [("port", port), ("glibc", glibc)] {
                let t = std::time::Instant::now();
                let mut acc = 0.0;
                for _ in 0..5 {
                    for &x in &xs {
                        acc += g(std::hint::black_box(x));
                    }
                }
                let ns = t.elapsed().as_nanos() as f64 / (5 * xs.len()) as f64;
                println!("{name} {who}: {ns:.1} ns/call ({acc})");
            }
        }
    }
}
