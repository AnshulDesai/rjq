// NOTICE: ported from glibc 2.34 (dbl-64 e_exp.c, e_exp2.c, e_exp_data.c, e_log.c, e_log_data.c, e_log2.c, e_log2_data.c, e_pow.c, e_pow_log_data.c, math_config.h);
// Copyright (C) 2017-2021 Free Software Foundation, Inc. GNU LGPL 2.1 or later; see NOTICE.

// glibc 2.34's exp, exp2, log, log2, pow, ported step for step. On x86-64 with FMA, glibc runs the
// -mfma builds of exp, log and pow; each mul_add below is a fused op in that object code.

fn e(i: usize) -> f64 {
    f64::from_bits(EXP_DATA[i])
}

fn l(i: usize) -> f64 {
    f64::from_bits(LOG_DATA[i])
}

fn l2(i: usize) -> f64 {
    f64::from_bits(LOG2_DATA[i])
}

fn pl(i: usize) -> f64 {
    f64::from_bits(POW_LOG_DATA[i])
}

fn top12(x: f64) -> u32 {
    (x.to_bits() >> 52) as u32
}

const NEG_INF: u64 = 0xfff0_0000_0000_0000;
const INF: u64 = 0x7ff0_0000_0000_0000;
const ONE: u64 = 0x3ff0_0000_0000_0000;
const P1009: u64 = 0x7f00_0000_0000_0000;
const P_1022: u64 = 0x0010_0000_0000_0000;
const P52: f64 = 4503599627370496.0;
const P27: f64 = 134217728.0;

fn invalid(x: f64) -> f64 {
    (x - x) / (x - x)
}

fn divzero(neg: bool) -> f64 {
    (if neg { -1.0 } else { 1.0 }) / 0.0
}

fn oflow(neg: bool) -> f64 {
    if neg { f64::NEG_INFINITY } else { f64::INFINITY }
}

fn uflow(neg: bool) -> f64 {
    if neg { -0.0 } else { 0.0 }
}

/// Rounds scale * (1 + tmp) for a k past the normal range: exp's and pow's tail case.
fn exp_special(tmp: f64, sbits: u64, ki: u64, signed: bool) -> f64 {
    if ki & 0x8000_0000 == 0 {
        let scale = f64::from_bits(sbits.wrapping_sub(1009 << 52));
        return f64::from_bits(P1009) * scale.mul_add(tmp, scale);
    }
    let sbits = sbits.wrapping_add(1022 << 52);
    let scale = f64::from_bits(sbits);
    let st = scale * tmp;
    let mut y = scale + st;
    if y.abs() < 1.0 {
        // Round y to double first so scaling into the subnormal range rounds only once.
        let one = if signed && y < 0.0 { -1.0 } else { 1.0 };
        let lo = scale - y + st;
        let hi = one + y;
        let lo = one - hi + y + lo;
        y = (hi + lo) - one;
        if y == 0.0 {
            y = if signed { f64::from_bits(sbits & 0x8000_0000_0000_0000) } else { 0.0 };
        }
    }
    f64::from_bits(P_1022) * y
}

/// e^x, as glibc's __exp_fma.
pub(crate) fn exp(x: f64) -> f64 {
    let mut abstop = top12(x) & 0x7ff;
    if abstop.wrapping_sub(0x3c9) >= 0x3f {
        if abstop.wrapping_sub(0x3c9) >= 0x8000_0000 {
            return 1.0 + x;
        }
        if abstop >= 0x409 {
            if x.to_bits() == NEG_INF {
                return 0.0;
            }
            if abstop >= 0x7ff {
                return 1.0 + x;
            }
            return if x.to_bits() >> 63 != 0 { uflow(false) } else { oflow(false) };
        }
        abstop = 0;
    }
    let shift = e(1);
    let kd = x.mul_add(e(0), shift);
    let ki = kd.to_bits();
    let kd = kd - shift;
    let r = kd.mul_add(e(3), kd.mul_add(e(2), x));
    let idx = 14 + 2 * (ki % 128) as usize;
    let tail = e(idx);
    let sbits = EXP_DATA[idx + 1].wrapping_add(ki << 45);
    let r2 = r * r;
    let p = r.mul_add(e(5), e(4)).mul_add(r2, tail + r);
    let tmp = (r2 * r2).mul_add(r.mul_add(e(7), e(6)), p);
    if abstop == 0 {
        return exp_special(tmp, sbits, ki, false);
    }
    let scale = f64::from_bits(sbits);
    scale.mul_add(tmp, scale)
}

/// 2^x, as glibc's baseline (no FMA) __exp2.
pub(crate) fn exp2(x: f64) -> f64 {
    let mut abstop = top12(x) & 0x7ff;
    if abstop.wrapping_sub(0x3c9) >= 0x3f {
        if abstop.wrapping_sub(0x3c9) >= 0x8000_0000 {
            return 1.0 + x;
        }
        if abstop >= 0x409 {
            if x.to_bits() == NEG_INF {
                return 0.0;
            }
            if abstop >= 0x7ff {
                return 1.0 + x;
            }
            if x.to_bits() >> 63 == 0 {
                return oflow(false);
            } else if x.to_bits() >= (-1075.0f64).to_bits() {
                return uflow(false);
            }
        }
        if x.to_bits() << 1 > 928.0f64.to_bits() << 1 {
            abstop = 0;
        }
    }
    let shift = e(8);
    let kd = x + shift;
    let ki = kd.to_bits();
    let kd = kd - shift;
    let r = x - kd;
    let idx = 14 + 2 * (ki % 128) as usize;
    let tail = e(idx);
    let sbits = EXP_DATA[idx + 1].wrapping_add(ki << 45);
    let r2 = r * r;
    let tmp = tail + r * e(9) + r2 * (e(10) + r * e(11)) + r2 * r2 * (e(12) + r * e(13));
    if abstop == 0 {
        if ki & 0x8000_0000 == 0 {
            let scale = f64::from_bits(sbits.wrapping_sub(1 << 52));
            return 2.0 * (scale + scale * tmp);
        }
        let scale = f64::from_bits(sbits.wrapping_add(1022 << 52));
        let mut y = scale + scale * tmp;
        if y < 1.0 {
            let lo = scale - y + scale * tmp;
            let hi = 1.0 + y;
            let lo = 1.0 - hi + y + lo;
            y = (hi + lo) - 1.0;
            if y == 0.0 {
                y = 0.0;
            }
        }
        return f64::from_bits(P_1022) * y;
    }
    let scale = f64::from_bits(sbits);
    scale + scale * tmp
}

/// Natural log, as glibc's __log_fma.
pub(crate) fn log(x: f64) -> f64 {
    let mut ix = x.to_bits();
    let top = (ix >> 48) as u32;
    const LO: u64 = 0x3fee_0000_0000_0000;
    const HI: u64 = 0x3ff1_0900_0000_0000;
    if ix.wrapping_sub(LO) < HI - LO {
        if ix == ONE {
            return 0.0;
        }
        let r = x - 1.0;
        let r2 = r * r;
        let r3 = r * r2;
        let p = r3.mul_add(l(17), r2.mul_add(l(16), r.mul_add(l(15), l(14))));
        let p = p.mul_add(r3, r2.mul_add(l(13), r.mul_add(l(12), l(11))));
        let p = p.mul_add(r3, r2.mul_add(l(10), r.mul_add(l(9), l(8))));
        let rhi = (-r).mul_add(P27, r.mul_add(P27, r));
        let rlo = r - rhi;
        let rhi2 = rhi * rhi;
        let hi = rhi2.mul_add(l(7), r);
        let lo = rhi2.mul_add(l(7), r - hi);
        let lo = (l(7) * rlo).mul_add(rhi + r, lo);
        return hi + p.mul_add(r3, lo);
    }
    if top.wrapping_sub(0x0010) >= 0x7ff0 - 0x0010 {
        if ix << 1 == 0 {
            return divzero(true);
        }
        if ix == INF {
            return x;
        }
        if top & 0x8000 != 0 || top & 0x7ff0 == 0x7ff0 {
            return invalid(x);
        }
        ix = (x * P52).to_bits().wrapping_sub(52 << 52);
    }
    let tmp = ix.wrapping_sub(0x3fe6_0000_0000_0000);
    let i = ((tmp >> 45) % 128) as usize;
    let k = (tmp as i64) >> 52;
    let iz = ix.wrapping_sub(tmp & 0xfff << 52);
    let invc = l(18 + 2 * i);
    let logc = l(19 + 2 * i);
    let z = f64::from_bits(iz);
    let r = z.mul_add(invc, -1.0);
    let kd = k as f64;
    let w = kd.mul_add(l(0), logc);
    let hi = w + r;
    let lo = kd.mul_add(l(1), w - hi + r);
    let r2 = r * r;
    let q = r.mul_add(l(6), l(5)).mul_add(r2, r.mul_add(l(4), l(3)));
    (r * r2).mul_add(q, r2.mul_add(l(2), lo)) + hi
}

/// Base-2 log, as glibc's baseline (no FMA) __log2.
pub(crate) fn log2(x: f64) -> f64 {
    let invln2hi = l2(0);
    let invln2lo = l2(1);
    let mut ix = x.to_bits();
    let top = (ix >> 48) as u32;
    const LO: u64 = 0x3fee_a4af_0000_0000;
    const HI: u64 = 0x3ff0_b559_0000_0000;
    if ix.wrapping_sub(LO) < HI - LO {
        if ix == ONE {
            return 0.0;
        }
        let r = x - 1.0;
        let rhi = f64::from_bits(r.to_bits() & 0xffff_ffff_0000_0000);
        let rlo = r - rhi;
        let hi = rhi * invln2hi;
        let mut lo = rlo * invln2hi + r * invln2lo;
        let r2 = r * r;
        let r4 = r2 * r2;
        let p = r2 * (l2(8) + r * l2(9));
        let y = hi + p;
        lo += hi - y + p;
        lo += r4 * (l2(10) + r * l2(11) + r2 * (l2(12) + r * l2(13)) + r4 * (l2(14) + r * l2(15) + r2 * (l2(16) + r * l2(17))));
        return y + lo;
    }
    if top.wrapping_sub(0x0010) >= 0x7ff0 - 0x0010 {
        if ix << 1 == 0 {
            return divzero(true);
        }
        if ix == INF {
            return x;
        }
        if top & 0x8000 != 0 || top & 0x7ff0 == 0x7ff0 {
            return invalid(x);
        }
        ix = (x * P52).to_bits().wrapping_sub(52 << 52);
    }
    let tmp = ix.wrapping_sub(0x3fe6_0000_0000_0000);
    let i = ((tmp >> 46) % 64) as usize;
    let k = (tmp as i64) >> 52;
    let iz = ix.wrapping_sub(tmp & 0xfff << 52);
    let invc = l2(18 + 2 * i);
    let logc = l2(19 + 2 * i);
    let z = f64::from_bits(iz);
    let kd = k as f64;
    let r = (z - l2(146 + 2 * i) - l2(147 + 2 * i)) * invc;
    let rhi = f64::from_bits(r.to_bits() & 0xffff_ffff_0000_0000);
    let rlo = r - rhi;
    let t1 = rhi * invln2hi;
    let t2 = rlo * invln2hi + r * invln2lo;
    let t3 = kd + logc;
    let hi = t3 + t1;
    let lo = t3 - hi + t1 + t2;
    let r2 = r * r;
    let r4 = r2 * r2;
    let p = l2(2) + r * l2(3) + r2 * (l2(4) + r * l2(5)) + r4 * (l2(6) + r * l2(7));
    lo + r2 * p + hi
}

/// log(x) as hi + lo with about 15 extra bits, for pow; ix is x's bits, subnormals normalized.
fn pow_log(ix: u64) -> (f64, f64) {
    let tmp = ix.wrapping_sub(0x3fe6_9555_0000_0000);
    let i = ((tmp >> 45) % 128) as usize;
    let k = (tmp as i64) >> 52;
    let iz = ix.wrapping_sub(tmp & 0xfff << 52);
    let z = f64::from_bits(iz);
    let kd = k as f64;
    let invc = pl(9 + 4 * i);
    let logc = pl(11 + 4 * i);
    let logctail = pl(12 + 4 * i);
    let r = z.mul_add(invc, -1.0);
    let t1 = kd.mul_add(pl(0), logc);
    let t2 = t1 + r;
    let lo1 = kd.mul_add(pl(1), logctail);
    let lo2 = t1 - t2 + r;
    let ar = pl(2) * r;
    let ar2 = r * ar;
    let ar3 = r * ar2;
    let hi = t2 + ar2;
    let lo3 = ar.mul_add(r, -ar2);
    let lo4 = t2 - hi + ar2;
    let q = r.mul_add(pl(8), pl(7)).mul_add(ar2, r.mul_add(pl(6), pl(5)));
    let q = ar2.mul_add(q, r.mul_add(pl(4), pl(3)));
    let lo = ar3.mul_add(q, lo1 + lo2 + lo3 + lo4);
    let y = hi + lo;
    (y, hi - y + lo)
}

const SIGN_BIAS: u64 = 0x800 << 7;

/// sign * e^(x + xtail), with sign negative when sign_bias is SIGN_BIAS.
fn pow_exp(x: f64, xtail: f64, sign_bias: u64) -> f64 {
    let mut abstop = top12(x) & 0x7ff;
    if abstop.wrapping_sub(0x3c9) >= 0x3f {
        if abstop.wrapping_sub(0x3c9) >= 0x8000_0000 {
            let one = 1.0 + x;
            return if sign_bias != 0 { -one } else { one };
        }
        if abstop >= 0x409 {
            return if x.to_bits() >> 63 != 0 { uflow(sign_bias != 0) } else { oflow(sign_bias != 0) };
        }
        abstop = 0;
    }
    let shift = e(1);
    let kd = x.mul_add(e(0), shift);
    let ki = kd.to_bits();
    let kd = kd - shift;
    let r = kd.mul_add(e(3), kd.mul_add(e(2), x)) + xtail;
    let idx = 14 + 2 * (ki % 128) as usize;
    let tail = e(idx);
    let sbits = EXP_DATA[idx + 1].wrapping_add(ki.wrapping_add(sign_bias) << 45);
    let r2 = r * r;
    let p = r.mul_add(e(5), e(4)).mul_add(r2, tail + r);
    let tmp = (r2 * r2).mul_add(r.mul_add(e(7), e(6)), p);
    if abstop == 0 {
        return exp_special(tmp, sbits, ki, true);
    }
    let scale = f64::from_bits(sbits);
    scale.mul_add(tmp, scale)
}

/// 0 if y's bits are not an integer, 1 if an odd one, 2 if even; y is finite and non-zero.
fn checkint(iy: u64) -> u32 {
    let e = (iy >> 52 & 0x7ff) as u32;
    if e < 0x3ff {
        return 0;
    }
    if e > 0x3ff + 52 {
        return 2;
    }
    if iy & ((1u64 << (0x3ff + 52 - e)) - 1) != 0 {
        return 0;
    }
    if iy & (1u64 << (0x3ff + 52 - e)) != 0 {
        return 1;
    }
    2
}

fn zeroinfnan(i: u64) -> bool {
    (i << 1).wrapping_sub(1) >= (INF << 1) - 1
}

fn issignaling(x: f64) -> bool {
    (x.to_bits() ^ 0x0008_0000_0000_0000) << 1 > 0x7ff8_0000_0000_0000u64 << 1
}

/// x^y, as glibc's __pow_fma.
pub(crate) fn pow(x: f64, y: f64) -> f64 {
    let mut sign_bias = 0;
    let mut ix = x.to_bits();
    let iy = y.to_bits();
    let mut topx = top12(x);
    let topy = top12(y);
    if topx.wrapping_sub(0x001) >= 0x7ff - 0x001 || (topy & 0x7ff).wrapping_sub(0x3be) >= 0x43e - 0x3be {
        if zeroinfnan(iy) {
            if iy << 1 == 0 {
                return if issignaling(x) { x + y } else { 1.0 };
            }
            if ix == ONE {
                return if issignaling(y) { x + y } else { 1.0 };
            }
            if ix << 1 > INF << 1 || iy << 1 > INF << 1 {
                return x + y;
            }
            if ix << 1 == ONE << 1 {
                return 1.0;
            }
            if (ix << 1 < ONE << 1) == (iy >> 63 == 0) {
                return 0.0;
            }
            return y * y;
        }
        if zeroinfnan(ix) {
            let mut x2 = x * x;
            let mut neg = false;
            if ix >> 63 != 0 && checkint(iy) == 1 {
                x2 = -x2;
                neg = true;
            }
            if ix << 1 == 0 && iy >> 63 != 0 {
                return divzero(neg);
            }
            return if iy >> 63 != 0 { 1.0 / x2 } else { x2 };
        }
        if ix >> 63 != 0 {
            let yint = checkint(iy);
            if yint == 0 {
                return invalid(x);
            }
            if yint == 1 {
                sign_bias = SIGN_BIAS;
            }
            ix &= 0x7fff_ffff_ffff_ffff;
            topx &= 0x7ff;
        }
        if (topy & 0x7ff).wrapping_sub(0x3be) >= 0x43e - 0x3be {
            if ix == ONE {
                return 1.0;
            }
            if topy & 0x7ff < 0x3be {
                return if ix > ONE { 1.0 + y } else { 1.0 - y };
            }
            return if (ix > ONE) == (topy < 0x800) { oflow(false) } else { uflow(false) };
        }
        if topx == 0 {
            ix = ((x * P52).to_bits() & 0x7fff_ffff_ffff_ffff).wrapping_sub(52 << 52);
        }
    }
    let (hi, lo) = pow_log(ix);
    let ehi = y * hi;
    let elo = y.mul_add(lo, y.mul_add(hi, -ehi));
    pow_exp(ehi, elo, sign_bias)
}

// __exp_data: invln2N, shift, -ln2hi/N, -ln2lo/N, C2..C5, exp2 shift, exp2 C1..C5, then 2^(k/128) pairs.
// Every table below is the bytes of glibc 2.34's libm.so.6 data, which match the C sources.
const EXP_DATA: [u64; 270] = [
    0x40671547652b82fe, 0x4338000000000000, 0xbf762e42fefa0000, 0xbd0cf79abc9e3b3a,
    0x3fdffffffffffdbd, 0x3fc555555555543c, 0x3fa55555cf172b91, 0x3f81111167a4d017,
    0x42c8000000000000, 0x3fe62e42fefa39ef, 0x3fcebfbdff82c424, 0x3fac6b08d70cf4b5,
    0x3f83b2abd24650cc, 0x3f55d7e09b4e3a84, 0x0000000000000000, 0x3ff0000000000000,
    0x3c9b3b4f1a88bf6e, 0x3feff63da9fb3335, 0xbc7160139cd8dc5d, 0x3fefec9a3e778061,
    0xbc905e7a108766d1, 0x3fefe315e86e7f85, 0x3c8cd2523567f613, 0x3fefd9b0d3158574,
    0xbc8bce8023f98efa, 0x3fefd06b29ddf6de, 0x3c60f74e61e6c861, 0x3fefc74518759bc8,
    0x3c90a3e45b33d399, 0x3fefbe3ecac6f383, 0x3c979aa65d837b6d, 0x3fefb5586cf9890f,
    0x3c8eb51a92fdeffc, 0x3fefac922b7247f7, 0x3c3ebe3d702f9cd1, 0x3fefa3ec32d3d1a2,
    0xbc6a033489906e0b, 0x3fef9b66affed31b, 0xbc9556522a2fbd0e, 0x3fef9301d0125b51,
    0xbc5080ef8c4eea55, 0x3fef8abdc06c31cc, 0xbc91c923b9d5f416, 0x3fef829aaea92de0,
    0x3c80d3e3e95c55af, 0x3fef7a98c8a58e51, 0xbc801b15eaa59348, 0x3fef72b83c7d517b,
    0xbc8f1ff055de323d, 0x3fef6af9388c8dea, 0x3c8b898c3f1353bf, 0x3fef635beb6fcb75,
    0xbc96d99c7611eb26, 0x3fef5be084045cd4, 0x3c9aecf73e3a2f60, 0x3fef54873168b9aa,
    0xbc8fe782cb86389d, 0x3fef4d5022fcd91d, 0x3c8a6f4144a6c38d, 0x3fef463b88628cd6,
    0x3c807a05b0e4047d, 0x3fef3f49917ddc96, 0x3c968efde3a8a894, 0x3fef387a6e756238,
    0x3c875e18f274487d, 0x3fef31ce4fb2a63f, 0x3c80472b981fe7f2, 0x3fef2b4565e27cdd,
    0xbc96b87b3f71085e, 0x3fef24dfe1f56381, 0x3c82f7e16d09ab31, 0x3fef1e9df51fdee1,
    0xbc3d219b1a6fbffa, 0x3fef187fd0dad990, 0x3c8b3782720c0ab4, 0x3fef1285a6e4030b,
    0x3c6e149289cecb8f, 0x3fef0cafa93e2f56, 0x3c834d754db0abb6, 0x3fef06fe0a31b715,
    0x3c864201e2ac744c, 0x3fef0170fc4cd831, 0x3c8fdd395dd3f84a, 0x3feefc08b26416ff,
    0xbc86a3803b8e5b04, 0x3feef6c55f929ff1, 0xbc924aedcc4b5068, 0x3feef1a7373aa9cb,
    0xbc9907f81b512d8e, 0x3feeecae6d05d866, 0xbc71d1e83e9436d2, 0x3feee7db34e59ff7,
    0xbc991919b3ce1b15, 0x3feee32dc313a8e5, 0x3c859f48a72a4c6d, 0x3feedea64c123422,
    0xbc9312607a28698a, 0x3feeda4504ac801c, 0xbc58a78f4817895b, 0x3feed60a21f72e2a,
    0xbc7c2c9b67499a1b, 0x3feed1f5d950a897, 0x3c4363ed60c2ac11, 0x3feece086061892d,
    0x3c9666093b0664ef, 0x3feeca41ed1d0057, 0x3c6ecce1daa10379, 0x3feec6a2b5c13cd0,
    0x3c93ff8e3f0f1230, 0x3feec32af0d7d3de, 0x3c7690cebb7aafb0, 0x3feebfdad5362a27,
    0x3c931dbdeb54e077, 0x3feebcb299fddd0d, 0xbc8f94340071a38e, 0x3feeb9b2769d2ca7,
    0xbc87deccdc93a349, 0x3feeb6daa2cf6642, 0xbc78dec6bd0f385f, 0x3feeb42b569d4f82,
    0xbc861246ec7b5cf6, 0x3feeb1a4ca5d920f, 0x3c93350518fdd78e, 0x3feeaf4736b527da,
    0x3c7b98b72f8a9b05, 0x3feead12d497c7fd, 0x3c9063e1e21c5409, 0x3feeab07dd485429,
    0x3c34c7855019c6ea, 0x3feea9268a5946b7, 0x3c9432e62b64c035, 0x3feea76f15ad2148,
    0xbc8ce44a6199769f, 0x3feea5e1b976dc09, 0xbc8c33c53bef4da8, 0x3feea47eb03a5585,
    0xbc845378892be9ae, 0x3feea34634ccc320, 0xbc93cedd78565858, 0x3feea23882552225,
    0x3c5710aa807e1964, 0x3feea155d44ca973, 0xbc93b3efbf5e2228, 0x3feea09e667f3bcd,
    0xbc6a12ad8734b982, 0x3feea012750bdabf, 0xbc6367efb86da9ee, 0x3fee9fb23c651a2f,
    0xbc80dc3d54e08851, 0x3fee9f7df9519484, 0xbc781f647e5a3ecf, 0x3fee9f75e8ec5f74,
    0xbc86ee4ac08b7db0, 0x3fee9f9a48a58174, 0xbc8619321e55e68a, 0x3fee9feb564267c9,
    0x3c909ccb5e09d4d3, 0x3feea0694fde5d3f, 0xbc7b32dcb94da51d, 0x3feea11473eb0187,
    0x3c94ecfd5467c06b, 0x3feea1ed0130c132, 0x3c65ebe1abd66c55, 0x3feea2f336cf4e62,
    0xbc88a1c52fb3cf42, 0x3feea427543e1a12, 0xbc9369b6f13b3734, 0x3feea589994cce13,
    0xbc805e843a19ff1e, 0x3feea71a4623c7ad, 0xbc94d450d872576e, 0x3feea8d99b4492ed,
    0x3c90ad675b0e8a00, 0x3feeaac7d98a6699, 0x3c8db72fc1f0eab4, 0x3feeace5422aa0db,
    0xbc65b6609cc5e7ff, 0x3feeaf3216b5448c, 0x3c7bf68359f35f44, 0x3feeb1ae99157736,
    0xbc93091fa71e3d83, 0x3feeb45b0b91ffc6, 0xbc5da9b88b6c1e29, 0x3feeb737b0cdc5e5,
    0xbc6c23f97c90b959, 0x3feeba44cbc8520f, 0xbc92434322f4f9aa, 0x3feebd829fde4e50,
    0xbc85ca6cd7668e4b, 0x3feec0f170ca07ba, 0x3c71affc2b91ce27, 0x3feec49182a3f090,
    0x3c6dd235e10a73bb, 0x3feec86319e32323, 0xbc87c50422622263, 0x3feecc667b5de565,
    0x3c8b1c86e3e231d5, 0x3feed09bec4a2d33, 0xbc91bbd1d3bcbb15, 0x3feed503b23e255d,
    0x3c90cc319cee31d2, 0x3feed99e1330b358, 0x3c8469846e735ab3, 0x3feede6b5579fdbf,
    0xbc82dfcd978e9db4, 0x3feee36bbfd3f37a, 0x3c8c1a7792cb3387, 0x3feee89f995ad3ad,
    0xbc907b8f4ad1d9fa, 0x3feeee07298db666, 0xbc55c3d956dcaeba, 0x3feef3a2b84f15fb,
    0xbc90a40e3da6f640, 0x3feef9728de5593a, 0xbc68d6f438ad9334, 0x3feeff76f2fb5e47,
    0xbc91eee26b588a35, 0x3fef05b030a1064a, 0x3c74ffd70a5fddcd, 0x3fef0c1e904bc1d2,
    0xbc91bdfbfa9298ac, 0x3fef12c25bd71e09, 0x3c736eae30af0cb3, 0x3fef199bdd85529c,
    0x3c8ee3325c9ffd94, 0x3fef20ab5fffd07a, 0x3c84e08fd10959ac, 0x3fef27f12e57d14b,
    0x3c63cdaf384e1a67, 0x3fef2f6d9406e7b5, 0x3c676b2c6c921968, 0x3fef3720dcef9069,
    0xbc808a1883ccb5d2, 0x3fef3f0b555dc3fa, 0xbc8fad5d3ffffa6f, 0x3fef472d4a07897c,
    0xbc900dae3875a949, 0x3fef4f87080d89f2, 0x3c74a385a63d07a7, 0x3fef5818dcfba487,
    0xbc82919e2040220f, 0x3fef60e316c98398, 0x3c8e5a50d5c192ac, 0x3fef69e603db3285,
    0x3c843a59ac016b4b, 0x3fef7321f301b460, 0xbc82d52107b43e1f, 0x3fef7c97337b9b5f,
    0xbc892ab93b470dc9, 0x3fef864614f5a129, 0x3c74b604603a88d3, 0x3fef902ee78b3ff6,
    0x3c83c5ec519d7271, 0x3fef9a51fbc74c83, 0xbc8ff7128fd391f0, 0x3fefa4afa2a490da,
    0xbc8dae98e223747d, 0x3fefaf482d8e67f1, 0x3c8ec3bc41aa2008, 0x3fefba1bee615a27,
    0x3c842b94c3a9eb32, 0x3fefc52b376bba97, 0x3c8a64a931d185ee, 0x3fefd0765b6e4540,
    0xbc8e37bae43be3ed, 0x3fefdbfdad9cbe14, 0x3c77893b4d91cd9d, 0x3fefe7c1819e90d8,
    0x3c5305c14160cc89, 0x3feff3c22b8f71f1,
];
const LOG_DATA: [u64; 530] = [
    0x3fe62e42fefa3800, 0x3d2ef35793c76730, 0xbfe0000000000001, 0x3fd555555551305b,
    0xbfcfffffffeb4590, 0x3fc999b324f10111, 0xbfc55575e506c89f, 0xbfe0000000000000,
    0x3fd5555555555577, 0xbfcffffffffffdcb, 0x3fc999999995dd0c, 0xbfc55555556745a7,
    0x3fc24924a344de30, 0xbfbfffffa4423d65, 0x3fbc7184282ad6ca, 0xbfb999eb43b068ff,
    0x3fb78182f7afd085, 0xbfb5521375d145cd, 0x3ff734f0c3e0de9f, 0xbfd7cc7f79e69000,
    0x3ff713786a2ce91f, 0xbfd76feec20d0000, 0x3ff6f26008fab5a0, 0xbfd713e31351e000,
    0x3ff6d1a61f138c7d, 0xbfd6b85b38287800, 0x3ff6b1490bc5b4d1, 0xbfd65d5590807800,
    0x3ff69147332f0cba, 0xbfd602d076180000, 0x3ff6719f18224223, 0xbfd5a8ca86909000,
    0x3ff6524f99a51ed9, 0xbfd54f4356035000, 0x3ff63356aa8f24c4, 0xbfd4f637c36b4000,
    0x3ff614b36b9ddc14, 0xbfd49da7fda85000, 0x3ff5f66452c65c4c, 0xbfd445923989a800,
    0x3ff5d867b5912c4f, 0xbfd3edf439b0b800, 0x3ff5babccb5b90de, 0xbfd396ce448f7000,
    0x3ff59d61f2d91a78, 0xbfd3401e17bda000, 0x3ff5805612465687, 0xbfd2e9e2ef468000,
    0x3ff56397cee76bd3, 0xbfd2941b3830e000, 0x3ff54725e2a77f93, 0xbfd23ec58cda8800,
    0x3ff52aff42064583, 0xbfd1e9e129279000, 0x3ff50f22dbb2bddf, 0xbfd1956d2b48f800,
    0x3ff4f38f4734ded7, 0xbfd141679ab9f800, 0x3ff4d843cfde2840, 0xbfd0edd094ef9800,
    0x3ff4bd3ec078a3c8, 0xbfd09aa518db1000, 0x3ff4a27fc3e0258a, 0xbfd047e65263b800,
    0x3ff4880524d48434, 0xbfcfeb224586f000, 0x3ff46dce1b192d0b, 0xbfcf474a7517b000,
    0x3ff453d9d3391854, 0xbfcea4443d103000, 0x3ff43a2744b4845a, 0xbfce020d44e9b000,
    0x3ff420b54115f8fb, 0xbfcd60a22977f000, 0x3ff40782da3ef4b1, 0xbfccc00104959000,
    0x3ff3ee8f5d57fe8f, 0xbfcc202956891000, 0x3ff3d5d9a00b4ce9, 0xbfcb81178d811000,
    0x3ff3bd60c010c12b, 0xbfcae2c9ccd3d000, 0x3ff3a5242b75dab8, 0xbfca45402e129000,
    0x3ff38d22cd9fd002, 0xbfc9a877681df000, 0x3ff3755bc5847a1c, 0xbfc90c6d69483000,
    0x3ff35dce49ad36e2, 0xbfc87120a645c000, 0x3ff34679984dd440, 0xbfc7d68fb4143000,
    0x3ff32f5cceffcb24, 0xbfc73cb83c627000, 0x3ff3187775a10d49, 0xbfc6a39a9b376000,
    0x3ff301c8373e3990, 0xbfc60b3154b7a000, 0x3ff2eb4ebb95f841, 0xbfc5737d76243000,
    0x3ff2d50a0219a9d1, 0xbfc4dc7b8fc23000, 0x3ff2bef9a8b7fd2a, 0xbfc4462c51d20000,
    0x3ff2a91c7a0c1bab, 0xbfc3b08abc830000, 0x3ff293726014b530, 0xbfc31b996b490000,
    0x3ff27dfa5757a1f5, 0xbfc2875490a44000, 0x3ff268b39b1d3bbf, 0xbfc1f3b9f879a000,
    0x3ff2539d838ff5bd, 0xbfc160c8252ca000, 0x3ff23eb7aac9083b, 0xbfc0ce7f57f72000,
    0x3ff22a012ba940b6, 0xbfc03cdc49fea000, 0x3ff2157996cc4132, 0xbfbf57bdbc4b8000,
    0x3ff201201dd2fc9b, 0xbfbe370896404000, 0x3ff1ecf4494d480b, 0xbfbd17983ef94000,
    0x3ff1d8f5528f6569, 0xbfbbf9674ed8a000, 0x3ff1c52311577e7c, 0xbfbadc79202f6000,
    0x3ff1b17c74cb26e9, 0xbfb9c0c3e7288000, 0x3ff19e010c2c1ab6, 0xbfb8a646b372c000,
    0x3ff18ab07bb670bd, 0xbfb78d01b3ac0000, 0x3ff1778a25efbcb6, 0xbfb674f145380000,
    0x3ff1648d354c31da, 0xbfb55e0e6d878000, 0x3ff151b990275fdd, 0xbfb4485cdea1e000,
    0x3ff13f0ea432d24c, 0xbfb333d94d6aa000, 0x3ff12c8b7210f9da, 0xbfb22079f8c56000,
    0x3ff11a3028ecb531, 0xbfb10e4698622000, 0x3ff107fbda8434af, 0xbfaffa6c6ad20000,
    0x3ff0f5ee0f4e6bb3, 0xbfadda8d4a774000, 0x3ff0e4065d2a9fce, 0xbfabbcece4850000,
    0x3ff0d244632ca521, 0xbfa9a1894012c000, 0x3ff0c0a77ce2981a, 0xbfa788583302c000,
    0x3ff0af2f83c636d1, 0xbfa5715e67d68000, 0x3ff09ddb98a01339, 0xbfa35c8a49658000,
    0x3ff08cabaf52e7df, 0xbfa149e364154000, 0x3ff07b9f2f4e28fb, 0xbf9e72c082eb8000,
    0x3ff06ab58c358f19, 0xbf9a55f152528000, 0x3ff059eea5ecf92c, 0xbf963d62cf818000,
    0x3ff04949cdd12c90, 0xbf9228fb8caa0000, 0x3ff038c6c6f0ada9, 0xbf8c317b20f90000,
    0x3ff02865137932a9, 0xbf8419355daa0000, 0x3ff0182427ea7348, 0xbf781203c2ec0000,
    0x3ff008040614b195, 0xbf60040979240000, 0x3fefe01ff726fa1a, 0x3f6feff384900000,
    0x3fefa11cc261ea74, 0x3f87dc41353d0000, 0x3fef6310b081992e, 0x3f93cea3c4c28000,
    0x3fef25f63ceeadcd, 0x3f9b9fc114890000, 0x3feee9c8039113e7, 0x3fa1b0d8ce110000,
    0x3feeae8078cbb1ab, 0x3fa58a5bd001c000, 0x3fee741aa29d0c9b, 0x3fa95c8340d88000,
    0x3fee3a91830a99b5, 0x3fad276aef578000, 0x3fee01e009609a56, 0x3fb07598e598c000,
    0x3fedca01e577bb98, 0x3fb253f5e30d2000, 0x3fed92f20b7c9103, 0x3fb42edd8b380000,
    0x3fed5cac66fb5cce, 0x3fb606598757c000, 0x3fed272caa5ede9d, 0x3fb7da76356a0000,
    0x3fecf26e3e6b2ccd, 0x3fb9ab434e1c6000, 0x3fecbe6da2a77902, 0x3fbb78c7bb0d6000,
    0x3fec8b266d37086d, 0x3fbd431332e72000, 0x3fec5894bd5d5804, 0x3fbf0a3171de6000,
    0x3fec26b533bb9f8c, 0x3fc067152b914000, 0x3febf583eeece73f, 0x3fc147858292b000,
    0x3febc4fd75db96c1, 0x3fc2266ecdca3000, 0x3feb951e0c864a28, 0x3fc303d7a6c55000,
    0x3feb65e2c5ef3e2c, 0x3fc3dfc33c331000, 0x3feb374867c9888b, 0x3fc4ba366b7a8000,
    0x3feb094b211d304a, 0x3fc5933928d1f000, 0x3feadbe885f2ef7e, 0x3fc66acd2418f000,
    0x3feaaf1d31603da2, 0x3fc740f8ec669000, 0x3fea82e63fd358a7, 0x3fc815c0f51af000,
    0x3fea5740ef09738b, 0x3fc8e92954f68000, 0x3fea2c2a90ab4b27, 0x3fc9bb3602f84000,
    0x3fea01a01393f2d1, 0x3fca8bed1c2c0000, 0x3fe9d79f24db3c1b, 0x3fcb5b515c01d000,
    0x3fe9ae2505c7b190, 0x3fcc2967ccbcc000, 0x3fe9852ef297ce2f, 0x3fccf635d5486000,
    0x3fe95cbaeea44b75, 0x3fcdc1bd3446c000, 0x3fe934c69de74838, 0x3fce8c01b8cfe000,
    0x3fe90d4f2f6752e6, 0x3fcf5509c0179000, 0x3fe8e6528effd79d, 0x3fd00e6c121fb800,
    0x3fe8bfce9fcc007c, 0x3fd071b80e93d000, 0x3fe899c0dabec30e, 0x3fd0d46b9e867000,
    0x3fe87427aa2317fb, 0x3fd13687334bd000, 0x3fe84f00acb39a08, 0x3fd1980d67234800,
    0x3fe82a49e8653e55, 0x3fd1f8ffe0cc8000, 0x3fe8060195f40260, 0x3fd2595fd7636800,
    0x3fe7e22563e0a329, 0x3fd2b9300914a800, 0x3fe7beb377dcb5ad, 0x3fd3187210436000,
    0x3fe79baa679725c2, 0x3fd377266dec1800, 0x3fe77907f2170657, 0x3fd3d54ffbaf3000,
    0x3fe756cadbd6130c, 0x3fd432eee32fe000, 0x3fe61000014fb66b, 0x3c7e026c91425b3c,
    0x3fe63000034db495, 0x3c8dbfea48005d41, 0x3fe650000d94d478, 0x3c8e7fa786d6a5b7,
    0x3fe67000074e6fad, 0x3c61fcea6b54254c, 0x3fe68ffffedf0fae, 0xbc7c7e274c590efd,
    0x3fe6b0000763c5bc, 0xbc8ac16848dcda01, 0x3fe6d0001e5cc1f6, 0x3c833f1c9d499311,
    0x3fe6efffeb05f63e, 0xbc7e80041ae22d53, 0x3fe710000e869780, 0x3c7bff6671097952,
    0x3fe72ffffc67e912, 0x3c8c00e226bd8724, 0x3fe74fffdf81116a, 0xbc6e02916ef101d2,
    0x3fe770000f679c90, 0xbc67fc71cd549c74, 0x3fe78ffffa7ec835, 0x3c81bec19ef50483,
    0x3fe7affffe20c2e6, 0xbc707e1729cc6465, 0x3fe7cfffed3fc900, 0xbc808072087b8b1c,
    0x3fe7efffe9261a76, 0x3c8dc0286d9df9ae, 0x3fe81000049ca3e8, 0x3c897fd251e54c33,
    0x3fe8300017932c8f, 0xbc8afee9b630f381, 0x3fe850000633739c, 0x3c89bfbf6b6535bc,
    0x3fe87000204289c6, 0xbc8bbf65f3117b75, 0x3fe88fffebf57904, 0xbc89006ea23dcb57,
    0x3fe8b00022bc04df, 0xbc7d00df38e04b0a, 0x3fe8cfffe50c1b8a, 0xbc88007146ff9f05,
    0x3fe8effffc918e43, 0x3c83817bd07a7038, 0x3fe910001efa5fc7, 0x3c893e9176dfb403,
    0x3fe9300013467bb9, 0x3c7f804e4b980276, 0x3fe94fffe6ee076f, 0xbc8f7ef0d9ff622e,
    0x3fe96fffde3c12d1, 0xbc7082aa962638ba, 0x3fe98ffff4458a0d, 0xbc87801b9164a8ef,
    0x3fe9afffdd982e3e, 0xbc8740e08a5a9337, 0x3fe9cfffed49fb66, 0x3c3fce08c19be000,
    0x3fe9f00020f19c51, 0xbc8a3faa27885b0a, 0x3fea10001145b006, 0x3c74ff489958da56,
    0x3fea300007bbf6fa, 0x3c8cbeab8a2b6d18, 0x3fea500010971d79, 0x3c88fecadd787930,
    0x3fea70001df52e48, 0xbc8f41763dd8abdb, 0x3fea90001c593352, 0xbc8ebf0284c27612,
    0x3feab0002a4f3e4b, 0xbc69fd043cff3f5f, 0x3feacfffd7ae1ed1, 0xbc823ee7129070b4,
    0x3feaefffee510478, 0x3c6a063ee00edea3, 0x3feb0fffdb650d5b, 0x3c5a06c8381f0ab9,
    0x3feb2ffffeaaca57, 0xbc79011e74233c1d, 0x3feb4fffd995badc, 0xbc79ff1068862a9f,
    0x3feb7000249e659c, 0x3c8aff45d0864f3e, 0x3feb8ffff9871640, 0x3c7cfe7796c2c3f9,
    0x3febafffd204cb4f, 0xbc63ff27eef22bc4, 0x3febcfffd2415c45, 0xbc6cffb7ee3bea21,
    0x3febeffff86309df, 0xbc814103972e0b5c, 0x3fec0fffe1b57653, 0x3c8bc16494b76a19,
    0x3fec2ffff1fa57e3, 0xbc64feef8d30c6ed, 0x3fec4fffdcbfe424, 0xbc843f68bcec4775,
    0x3fec6fffed54b9f7, 0x3c847ea3f053e0ec, 0x3fec8fffeb998fd5, 0x3c7383068df992f1,
    0x3fecb0002125219a, 0xbc68fd8e64180e04, 0x3feccfffdd94469c, 0x3c8e7ebe1cc7ea72,
    0x3fecefffeafdc476, 0x3c8ebe39ad9f88fe, 0x3fed1000169af82b, 0x3c757d91a8b95a71,
    0x3fed30000d0ff71d, 0x3c89c1906970c7da, 0x3fed4fffea790fc4, 0xbc580e37c558fe0c,
    0x3fed70002edc87e5, 0xbc7f80d64dc10f44, 0x3fed900021dc82aa, 0xbc747c8f94fd5c5c,
    0x3fedafffd86b0283, 0x3c8c7f1dc521617e, 0x3fedd000296c4739, 0x3c88019eb2ffb153,
    0x3fedefffe54490f5, 0x3c6e00d2c652cc89, 0x3fee0fffcdabf694, 0xbc7f8340202d69d2,
    0x3fee2fffdb52c8dd, 0x3c7b00c1ca1b0864, 0x3fee4ffff24216ef, 0x3c72ffa8b094ab51,
    0x3fee6fffe88a5e11, 0xbc57f673b1efbe59, 0x3fee9000119eff0d, 0xbc84808d5e0bc801,
    0x3feeafffdfa51744, 0x3c780006d54320b5, 0x3feed0001a127fa1, 0xbc5002f860565c92,
    0x3feef00007babcc4, 0xbc8540445d35e611, 0x3fef0ffff57a8d02, 0xbc4ffb3139ef9105,
    0x3fef30001ee58ac7, 0x3c8a81acf2731155, 0x3fef4ffff5823494, 0x3c8a3f41d4d7c743,
    0x3fef6ffffca94c6b, 0xbc6202f41c987875, 0x3fef8fffe1f9c441, 0x3c777dd1f477e74b,
    0x3fefafffd2e0e37e, 0xbc6f01199a7ca331, 0x3fefd0001c77e49e, 0x3c7181ee4bceacb1,
    0x3fefeffff7e0c331, 0xbc6e05370170875a, 0x3ff00ffff465606e, 0xbc8a7ead491c0ada,
    0x3ff02ffff3867a58, 0xbc977f69c3fcb2e0, 0x3ff04ffffdfc0d17, 0x3c97bffe34cb945b,
    0x3ff0700003cd4d82, 0x3c820083c0e456cb, 0x3ff08ffff9f2cbe8, 0xbc6dffdfbe37751a,
    0x3ff0b000010cda65, 0xbc913f7faee626eb, 0x3ff0d00001a4d338, 0x3c807dfa79489ff7,
    0x3ff0effffadafdfd, 0xbc77040570d66bc0, 0x3ff110000bbafd96, 0x3c8e80d4846d0b62,
    0x3ff12ffffae5f45d, 0x3c9dbffa64fd36ef, 0x3ff150000dd59ad9, 0x3c9a0077701250ae,
    0x3ff170000f21559a, 0x3c8dfdf9e2e3deee, 0x3ff18ffffc275426, 0x3c910030dc3b7273,
    0x3ff1b000123d3c59, 0x3c997f7980030188, 0x3ff1cffff8299eb7, 0xbc65f932ab9f8c67,
    0x3ff1effff48ad400, 0x3c937fbf9da75beb, 0x3ff210000c8b86a4, 0x3c9f806b91fd5b22,
    0x3ff2300003854303, 0x3c93ffc2eb9fbf33, 0x3ff24fffffbcf684, 0x3c7601e77e2e2e72,
    0x3ff26ffff52921d9, 0x3c7ffcbb767f0c61, 0x3ff2900014933a3c, 0xbc7202ca3c02412b,
    0x3ff2b00014556313, 0xbc92808233f21f02, 0x3ff2cfffebfe523b, 0xbc88ff7e384fdcf2,
    0x3ff2f0000bb8ad96, 0xbc85ff51503041c5, 0x3ff30ffffb7ae2af, 0xbc810071885e289d,
    0x3ff32ffffeac5f7f, 0xbc91ff5d3fb7b715, 0x3ff350000ca66756, 0x3c957f82228b82bd,
    0x3ff3700011fbf721, 0x3c8000bac40dd5cc, 0x3ff38ffff9592fb9, 0xbc943f9d2db2a751,
    0x3ff3b00004ddd242, 0x3c857f6b707638e1, 0x3ff3cffff5b2c957, 0x3c7a023a10bf1231,
    0x3ff3efffeab0b418, 0x3c987f6d66b152b0, 0x3ff410001532aff4, 0x3c67f8375f198524,
    0x3ff4300017478b29, 0x3c8301e672dc5143, 0x3ff44fffe795b463, 0x3c89ff69b8b2895a,
    0x3ff46fffe80475e0, 0xbc95c0b19bc2f254, 0x3ff48fffef6fc1e7, 0x3c9b4009f23a2a72,
    0x3ff4afffe5bea704, 0xbc94ffb7bf0d7d45, 0x3ff4d000171027de, 0xbc99c06471dc6a3d,
    0x3ff4f0000ff03ee2, 0x3c977f890b85531c, 0x3ff5100012dc4bd1, 0x3c6004657166a436,
    0x3ff530001605277a, 0xbc96bfcece233209, 0x3ff54fffecdb704c, 0xbc8902720505a1d7,
    0x3ff56fffef5f54a9, 0x3c9bbfe60ec96412, 0x3ff5900017e61012, 0x3c887ec581afef90,
    0x3ff5b00003c93e92, 0xbc9f41080abf0cc0, 0x3ff5d0001d4919bc, 0xbc98812afb254729,
    0x3ff5efffe7b87a89, 0xbc947eb780ed6904,
];
const LOG2_DATA: [u64; 274] = [
    0x3ff7154765200000, 0x3de705fc2eefa200, 0xbfe71547652b8339, 0x3fdec709dc3a04be,
    0xbfd7154764702ffb, 0x3fd2776c50034c48, 0xbfcec7b328ea92bc, 0x3fca6225e117f92e,
    0xbfe71547652b82fe, 0x3fdec709dc3a03f7, 0xbfd71547652b7c3f, 0x3fd2776c50f05be4,
    0xbfcec709dd768fe5, 0x3fca61761ec4e736, 0xbfc7153fbc64a79b, 0x3fc484d154f01b4a,
    0xbfc289e4a72c383c, 0x3fc0b32f285aee66, 0x3ff724286bb1acf8, 0xbfe1095feecdb000,
    0x3ff6e1f766d2cca1, 0xbfe08494bd76d000, 0x3ff6a13d0e30d48a, 0xbfe00143aee8f800,
    0x3ff661ec32d06c85, 0xbfdefec5360b4000, 0x3ff623fa951198f8, 0xbfddfdd91ab7e000,
    0x3ff5e75ba4cf026c, 0xbfdcffae0cc79000, 0x3ff5ac055a214fb8, 0xbfdc043811fda000,
    0x3ff571ed0f166e1e, 0xbfdb0b67323ae000, 0x3ff53909590bf835, 0xbfda152f5a2db000,
    0x3ff5014fed61addd, 0xbfd9217f5af86000, 0x3ff4cab88e487bd0, 0xbfd8304db0719000,
    0x3ff49539b4334fee, 0xbfd74189f9a9e000, 0x3ff460cbdfafd569, 0xbfd6552bb5199000,
    0x3ff42d664ee4b953, 0xbfd56b23a29b1000, 0x3ff3fb01111dd8a6, 0xbfd483650f5fa000,
    0x3ff3c995b70c5836, 0xbfd39de937f6a000, 0x3ff3991c4ab6fd4a, 0xbfd2baa1538d6000,
    0x3ff3698e0ce099b5, 0xbfd1d98340ca4000, 0x3ff33ae48213e7b2, 0xbfd0fa853a40e000,
    0x3ff30d191985bdb1, 0xbfd01d9c32e73000, 0x3ff2e025cab271d7, 0xbfce857da2fa6000,
    0x3ff2b404cf13cd82, 0xbfccd3c8633d8000, 0x3ff288b02c7ccb50, 0xbfcb26034c14a000,
    0x3ff25e2263944de5, 0xbfc97c1c2f4fe000, 0x3ff234563d8615b1, 0xbfc7d6023f800000,
    0x3ff20b46e33eaf38, 0xbfc633a71a05e000, 0x3ff1e2eefdcda3dd, 0xbfc494f5e9570000,
    0x3ff1bb4a580b3930, 0xbfc2f9e424e0a000, 0x3ff19453847f2200, 0xbfc162595afdc000,
    0x3ff16e06c0d5d73c, 0xbfbf9c9a75bd8000, 0x3ff1485f47b7e4c2, 0xbfbc7b575bf9c000,
    0x3ff12358ad0085d1, 0xbfb960c60ff48000, 0x3ff0fef00f532227, 0xbfb64ce247b60000,
    0x3ff0db2077d03a8f, 0xbfb33f78b2014000, 0x3ff0b7e6d65980d9, 0xbfb0387d1a42c000,
    0x3ff0953efe7b408d, 0xbfaa6f9208b50000, 0x3ff07325cac53b83, 0xbfa47a954f770000,
    0x3ff05197e40d1b5c, 0xbf9d23a8c50c0000, 0x3ff03091c1208ea2, 0xbf916a2629780000,
    0x3ff0101025b37e21, 0xbf7720f8d8e80000, 0x3fefc07ef9caa76b, 0x3f86fe53b1500000,
    0x3fef4465d3f6f184, 0x3fa11ccce10f8000, 0x3feecc079f84107f, 0x3fac4dfc8c8b8000,
    0x3fee573a99975ae8, 0x3fb3aa321e574000, 0x3fede5d6f0bd3de6, 0x3fb918a0d08b8000,
    0x3fed77b681ff38b3, 0x3fbe72e9da044000, 0x3fed0cb5724de943, 0x3fc1dcd2507f6000,
    0x3feca4b2dc0e7563, 0x3fc476ab03dea000, 0x3fec3f8ee8d6cb51, 0x3fc7074377e22000,
    0x3febdd2b4f020c4c, 0x3fc98ede8ba94000, 0x3feb7d6c006015ca, 0x3fcc0db86ad2e000,
    0x3feb20366e2e338f, 0x3fce840aafcee000, 0x3feac57026295039, 0x3fd0790ab4678000,
    0x3fea6d01bc2731dd, 0x3fd1ac056801c000, 0x3fea16d3bc3ff18b, 0x3fd2db11d4fee000,
    0x3fe9c2d14967fead, 0x3fd406464ec58000, 0x3fe970e4f47c9902, 0x3fd52dbe093af000,
    0x3fe920fb3982bcf2, 0x3fd651902050d000, 0x3fe8d30187f759f1, 0x3fd771d2cdeaf000,
    0x3fe886e5ebb9f66d, 0x3fd88e9c857d9000, 0x3fe83c97b658b994, 0x3fd9a80155e16000,
    0x3fe7f405ffc61022, 0x3fdabe186ed3d000, 0x3fe7ad22181415ca, 0x3fdbd0f2aea0e000,
    0x3fe767dcf99eff8c, 0x3fdce0a43dbf4000, 0x3fe6200012b90a8e, 0x3c8904ab0644b605,
    0x3fe66000045734a6, 0x3c61ff9bea62f7a9, 0x3fe69fffc325f2c5, 0x3c827ecfcb3c90ba,
    0x3fe6e00038b95a04, 0x3c88ff8856739326, 0x3fe71fffe09994e3, 0x3c8afd40275f82b1,
    0x3fe7600015590e10, 0xbc72fd75b4238341, 0x3fe7a00012655bd5, 0x3c7808e67c242b76,
    0x3fe7e0003259e9a6, 0xbc6208e426f622b7, 0x3fe81fffedb4b2d2, 0xbc8402461ea5c92f,
    0x3fe860002dfafcc3, 0x3c6df7f4a2f29a1f, 0x3fe89ffff78c6b50, 0xbc8e0453094995fd,
    0x3fe8e00039671566, 0xbc8a04f3bec77b45, 0x3fe91fffe2bf1745, 0xbc77fa34400e203c,
    0x3fe95fffcc5c9fd1, 0xbc76ff8005a0695d, 0x3fe9a0003bba4767, 0x3c70f8c4c4ec7e03,
    0x3fe9dfffe7b92da5, 0x3c8e7fd9478c4602, 0x3fea1fffd72efdaf, 0xbc6a0c554dcdae7e,
    0x3fea5fffde04ff95, 0x3c867da98ce9b26b, 0x3fea9fffca5e8d2b, 0xbc8284c9b54c13de,
    0x3feadfffddad03ea, 0x3c5812c8ea602e3c, 0x3feb1ffff10d3d4d, 0xbc8efaddad27789c,
    0x3feb5fffce21165a, 0x3c53cb1719c61237, 0x3feb9fffd950e674, 0x3c73f7d94194ce00,
    0x3febe000139ca8af, 0x3c750ac4215d9bc0, 0x3fec20005b46df99, 0x3c6beea653e9c1c9,
    0x3fec600040b9f7ae, 0xbc7c079f274a70d6, 0x3feca0006255fd8a, 0xbc7a0b4076e84c1f,
    0x3fecdfffd94c095d, 0x3c88f933f99ab5d7, 0x3fed1ffff975d6cf, 0xbc582c08665fe1be,
    0x3fed5fffa2561c93, 0xbc7b04289bd295f3, 0x3fed9fff9d228b0c, 0x3c870251340fa236,
    0x3fede00065bc7e16, 0xbc75011e16a4d80c, 0x3fee200002f64791, 0x3c89802f09ef62e0,
    0x3fee600057d7a6d8, 0xbc7e0b75580cf7fa, 0x3feea00027edc00c, 0xbc8c848309459811,
    0x3feee0006cf5cb7c, 0xbc8f8027951576f4, 0x3fef2000782b7dcc, 0xbc8f81d97274538f,
    0x3fef6000260c450a, 0xbc4071002727ffdc, 0x3fef9fffe88cd533, 0xbc581bdce1fda8b0,
    0x3fefdfffd50f8689, 0x3c87f91acb918e6e, 0x3ff0200004292367, 0x3c9b7ff365324681,
    0x3ff05fffe3e3d668, 0x3c86fa08ddae957b, 0x3ff0a0000a85a757, 0xbc57e2de80d3fb91,
    0x3ff0e0001a5f3fcc, 0xbc91823305c5f014, 0x3ff11ffff8afbaf5, 0xbc8bfabb6680bac2,
    0x3ff15fffe54d91ad, 0xbc9d7f121737e7ef, 0x3ff1a00011ac36e1, 0x3c9c000a0516f5ff,
    0x3ff1e00019c84248, 0xbc9082fbe4da5da0, 0x3ff220000ffe5e6e, 0xbc88fdd04c9cfb43,
    0x3ff26000269fd891, 0x3c8cfe2a7994d182, 0x3ff2a00029a6e6da, 0xbc700273715e8bc5,
    0x3ff2dfffe0293e39, 0x3c9b7c39dab2a6f9, 0x3ff31ffff7dcf082, 0x3c7df1336edc5254,
    0x3ff35ffff05a8b60, 0xbc9e03564ccd31eb, 0x3ff3a0002e0eaecc, 0x3c75f0e74bd3a477,
    0x3ff3e000043bb236, 0x3c9c7dcb149d8833, 0x3ff4200002d187ff, 0x3c7e08afcf2d3d28,
    0x3ff460000d387cb1, 0x3c820837856599a6, 0x3ff4a00004569f89, 0xbc89fa5c904fbcd2,
    0x3ff4e000043543f3, 0xbc781125ed175329, 0x3ff51fffcc027f0f, 0x3c9883d8847754dc,
    0x3ff55ffffd87b36f, 0xbc8709e731d02807, 0x3ff59ffff21df7ba, 0x3c87f79f68727b02,
    0x3ff5dfffebfc3481, 0xbc9180902e30e93e,
];
const POW_LOG_DATA: [u64; 521] = [
    0x3fe62e42fefa3800, 0x3d2ef35793c76730, 0xbfe0000000000000, 0xbfe5555555555560,
    0x3fe0000000000006, 0x3fe999999959554e, 0xbfe555555529a47a, 0xbff2495b9b4845e9,
    0x3ff0002b8b263fc3, 0x3ff6a00000000000, 0x0000000000000000, 0xbfd62c82f2b9c800,
    0x3cfab42428375680, 0x3ff6800000000000, 0x0000000000000000, 0xbfd5d1bdbf580800,
    0xbd1ca508d8e0f720, 0x3ff6600000000000, 0x0000000000000000, 0xbfd5767717455800,
    0xbd2362a4d5b6506d, 0x3ff6400000000000, 0x0000000000000000, 0xbfd51aad872df800,
    0xbce684e49eb067d5, 0x3ff6200000000000, 0x0000000000000000, 0xbfd4be5f95777800,
    0xbd041b6993293ee0, 0x3ff6000000000000, 0x0000000000000000, 0xbfd4618bc21c6000,
    0x3d13d82f484c84cc, 0x3ff5e00000000000, 0x0000000000000000, 0xbfd404308686a800,
    0x3cdc42f3ed820b3a, 0x3ff5c00000000000, 0x0000000000000000, 0xbfd3a64c55694800,
    0x3d20b1c686519460, 0x3ff5a00000000000, 0x0000000000000000, 0xbfd347dd9a988000,
    0x3d25594dd4c58092, 0x3ff5800000000000, 0x0000000000000000, 0xbfd2e8e2bae12000,
    0x3d267b1e99b72bd8, 0x3ff5600000000000, 0x0000000000000000, 0xbfd2895a13de8800,
    0x3d15ca14b6cfb03f, 0x3ff5600000000000, 0x0000000000000000, 0xbfd2895a13de8800,
    0x3d15ca14b6cfb03f, 0x3ff5400000000000, 0x0000000000000000, 0xbfd22941fbcf7800,
    0xbd165a242853da76, 0x3ff5200000000000, 0x0000000000000000, 0xbfd1c898c1699800,
    0xbd1fafbc68e75404, 0x3ff5000000000000, 0x0000000000000000, 0xbfd1675cababa800,
    0x3d1f1fc63382a8f0, 0x3ff4e00000000000, 0x0000000000000000, 0xbfd1058bf9ae4800,
    0xbd26a8c4fd055a66, 0x3ff4c00000000000, 0x0000000000000000, 0xbfd0a324e2739000,
    0xbd0c6bee7ef4030e, 0x3ff4a00000000000, 0x0000000000000000, 0xbfd0402594b4d000,
    0xbcf036b89ef42d7f, 0x3ff4a00000000000, 0x0000000000000000, 0xbfd0402594b4d000,
    0xbcf036b89ef42d7f, 0x3ff4800000000000, 0x0000000000000000, 0xbfcfb9186d5e4000,
    0x3d0d572aab993c87, 0x3ff4600000000000, 0x0000000000000000, 0xbfcef0adcbdc6000,
    0x3d2b26b79c86af24, 0x3ff4400000000000, 0x0000000000000000, 0xbfce27076e2af000,
    0xbd172f4f543fff10, 0x3ff4200000000000, 0x0000000000000000, 0xbfcd5c216b4fc000,
    0x3d21ba91bbca681b, 0x3ff4000000000000, 0x0000000000000000, 0xbfcc8ff7c79aa000,
    0x3d27794f689f8434, 0x3ff4000000000000, 0x0000000000000000, 0xbfcc8ff7c79aa000,
    0x3d27794f689f8434, 0x3ff3e00000000000, 0x0000000000000000, 0xbfcbc286742d9000,
    0x3d194eb0318bb78f, 0x3ff3c00000000000, 0x0000000000000000, 0xbfcaf3c94e80c000,
    0x3cba4e633fcd9066, 0x3ff3a00000000000, 0x0000000000000000, 0xbfca23bc1fe2b000,
    0xbd258c64dc46c1ea, 0x3ff3a00000000000, 0x0000000000000000, 0xbfca23bc1fe2b000,
    0xbd258c64dc46c1ea, 0x3ff3800000000000, 0x0000000000000000, 0xbfc9525a9cf45000,
    0xbd2ad1d904c1d4e3, 0x3ff3600000000000, 0x0000000000000000, 0xbfc87fa06520d000,
    0x3d2bbdbf7fdbfa09, 0x3ff3400000000000, 0x0000000000000000, 0xbfc7ab890210e000,
    0x3d2bdb9072534a58, 0x3ff3400000000000, 0x0000000000000000, 0xbfc7ab890210e000,
    0x3d2bdb9072534a58, 0x3ff3200000000000, 0x0000000000000000, 0xbfc6d60fe719d000,
    0xbd10e46aa3b2e266, 0x3ff3000000000000, 0x0000000000000000, 0xbfc5ff3070a79000,
    0xbd1e9e439f105039, 0x3ff3000000000000, 0x0000000000000000, 0xbfc5ff3070a79000,
    0xbd1e9e439f105039, 0x3ff2e00000000000, 0x0000000000000000, 0xbfc526e5e3a1b000,
    0xbd20de8b90075b8f, 0x3ff2c00000000000, 0x0000000000000000, 0xbfc44d2b6ccb8000,
    0x3d170cc16135783c, 0x3ff2c00000000000, 0x0000000000000000, 0xbfc44d2b6ccb8000,
    0x3d170cc16135783c, 0x3ff2a00000000000, 0x0000000000000000, 0xbfc371fc201e9000,
    0x3cf178864d27543a, 0x3ff2800000000000, 0x0000000000000000, 0xbfc29552f81ff000,
    0xbd248d301771c408, 0x3ff2600000000000, 0x0000000000000000, 0xbfc1b72ad52f6000,
    0xbd2e80a41811a396, 0x3ff2600000000000, 0x0000000000000000, 0xbfc1b72ad52f6000,
    0xbd2e80a41811a396, 0x3ff2400000000000, 0x0000000000000000, 0xbfc0d77e7cd09000,
    0x3d0a699688e85bf4, 0x3ff2400000000000, 0x0000000000000000, 0xbfc0d77e7cd09000,
    0x3d0a699688e85bf4, 0x3ff2200000000000, 0x0000000000000000, 0xbfbfec9131dbe000,
    0xbd2575545ca333f2, 0x3ff2000000000000, 0x0000000000000000, 0xbfbe27076e2b0000,
    0x3d2a342c2af0003c, 0x3ff2000000000000, 0x0000000000000000, 0xbfbe27076e2b0000,
    0x3d2a342c2af0003c, 0x3ff1e00000000000, 0x0000000000000000, 0xbfbc5e548f5bc000,
    0xbd1d0c57585fbe06, 0x3ff1c00000000000, 0x0000000000000000, 0xbfba926d3a4ae000,
    0x3d253935e85baac8, 0x3ff1c00000000000, 0x0000000000000000, 0xbfba926d3a4ae000,
    0x3d253935e85baac8, 0x3ff1a00000000000, 0x0000000000000000, 0xbfb8c345d631a000,
    0x3d137c294d2f5668, 0x3ff1a00000000000, 0x0000000000000000, 0xbfb8c345d631a000,
    0x3d137c294d2f5668, 0x3ff1800000000000, 0x0000000000000000, 0xbfb6f0d28ae56000,
    0xbd269737c93373da, 0x3ff1600000000000, 0x0000000000000000, 0xbfb51b073f062000,
    0x3d1f025b61c65e57, 0x3ff1600000000000, 0x0000000000000000, 0xbfb51b073f062000,
    0x3d1f025b61c65e57, 0x3ff1400000000000, 0x0000000000000000, 0xbfb341d7961be000,
    0x3d2c5edaccf913df, 0x3ff1400000000000, 0x0000000000000000, 0xbfb341d7961be000,
    0x3d2c5edaccf913df, 0x3ff1200000000000, 0x0000000000000000, 0xbfb16536eea38000,
    0x3d147c5e768fa309, 0x3ff1000000000000, 0x0000000000000000, 0xbfaf0a30c0118000,
    0x3d2d599e83368e91, 0x3ff1000000000000, 0x0000000000000000, 0xbfaf0a30c0118000,
    0x3d2d599e83368e91, 0x3ff0e00000000000, 0x0000000000000000, 0xbfab42dd71198000,
    0x3d1c827ae5d6704c, 0x3ff0e00000000000, 0x0000000000000000, 0xbfab42dd71198000,
    0x3d1c827ae5d6704c, 0x3ff0c00000000000, 0x0000000000000000, 0xbfa77458f632c000,
    0xbd2cfc4634f2a1ee, 0x3ff0c00000000000, 0x0000000000000000, 0xbfa77458f632c000,
    0xbd2cfc4634f2a1ee, 0x3ff0a00000000000, 0x0000000000000000, 0xbfa39e87b9fec000,
    0x3cf502b7f526feaa, 0x3ff0a00000000000, 0x0000000000000000, 0xbfa39e87b9fec000,
    0x3cf502b7f526feaa, 0x3ff0800000000000, 0x0000000000000000, 0xbf9f829b0e780000,
    0xbd2980267c7e09e4, 0x3ff0800000000000, 0x0000000000000000, 0xbf9f829b0e780000,
    0xbd2980267c7e09e4, 0x3ff0600000000000, 0x0000000000000000, 0xbf97b91b07d58000,
    0xbd288d5493faa639, 0x3ff0400000000000, 0x0000000000000000, 0xbf8fc0a8b0fc0000,
    0xbcdf1e7cf6d3a69c, 0x3ff0400000000000, 0x0000000000000000, 0xbf8fc0a8b0fc0000,
    0xbcdf1e7cf6d3a69c, 0x3ff0200000000000, 0x0000000000000000, 0xbf7fe02a6b100000,
    0xbd19e23f0dda40e4, 0x3ff0200000000000, 0x0000000000000000, 0xbf7fe02a6b100000,
    0xbd19e23f0dda40e4, 0x3ff0000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x3ff0000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x3fefc00000000000, 0x0000000000000000, 0x3f80101575890000,
    0xbd10c76b999d2be8, 0x3fef800000000000, 0x0000000000000000, 0x3f90205658938000,
    0xbd23dc5b06e2f7d2, 0x3fef400000000000, 0x0000000000000000, 0x3f98492528c90000,
    0xbd2aa0ba325a0c34, 0x3fef000000000000, 0x0000000000000000, 0x3fa0415d89e74000,
    0x3d0111c05cf1d753, 0x3feec00000000000, 0x0000000000000000, 0x3fa466aed42e0000,
    0xbd2c167375bdfd28, 0x3fee800000000000, 0x0000000000000000, 0x3fa894aa149fc000,
    0xbd197995d05a267d, 0x3fee400000000000, 0x0000000000000000, 0x3faccb73cdddc000,
    0xbd1a68f247d82807, 0x3fee200000000000, 0x0000000000000000, 0x3faeea31c006c000,
    0xbd0e113e4fc93b7b, 0x3fede00000000000, 0x0000000000000000, 0x3fb1973bd1466000,
    0xbd25325d560d9e9b, 0x3feda00000000000, 0x0000000000000000, 0x3fb3bdf5a7d1e000,
    0x3d2cc85ea5db4ed7, 0x3fed600000000000, 0x0000000000000000, 0x3fb5e95a4d97a000,
    0xbd2c69063c5d1d1e, 0x3fed400000000000, 0x0000000000000000, 0x3fb700d30aeac000,
    0x3cec1e8da99ded32, 0x3fed000000000000, 0x0000000000000000, 0x3fb9335e5d594000,
    0x3d23115c3abd47da, 0x3fecc00000000000, 0x0000000000000000, 0x3fbb6ac88dad6000,
    0xbd1390802bf768e5, 0x3feca00000000000, 0x0000000000000000, 0x3fbc885801bc4000,
    0x3d2646d1c65aacd3, 0x3fec600000000000, 0x0000000000000000, 0x3fbec739830a2000,
    0xbd2dc068afe645e0, 0x3fec400000000000, 0x0000000000000000, 0x3fbfe89139dbe000,
    0xbd2534d64fa10afd, 0x3fec000000000000, 0x0000000000000000, 0x3fc1178e8227e000,
    0x3d21ef78ce2d07f2, 0x3febe00000000000, 0x0000000000000000, 0x3fc1aa2b7e23f000,
    0x3d2ca78e44389934, 0x3feba00000000000, 0x0000000000000000, 0x3fc2d1610c868000,
    0x3d039d6ccb81b4a1, 0x3feb800000000000, 0x0000000000000000, 0x3fc365fcb0159000,
    0x3cc62fa8234b7289, 0x3feb400000000000, 0x0000000000000000, 0x3fc4913d8333b000,
    0x3d25837954fdb678, 0x3feb200000000000, 0x0000000000000000, 0x3fc527e5e4a1b000,
    0x3d2633e8e5697dc7, 0x3feae00000000000, 0x0000000000000000, 0x3fc6574ebe8c1000,
    0x3d19cf8b2c3c2e78, 0x3feac00000000000, 0x0000000000000000, 0x3fc6f0128b757000,
    0xbd25118de59c21e1, 0x3feaa00000000000, 0x0000000000000000, 0x3fc7898d85445000,
    0xbd1c661070914305, 0x3fea600000000000, 0x0000000000000000, 0x3fc8beafeb390000,
    0xbd073d54aae92cd1, 0x3fea400000000000, 0x0000000000000000, 0x3fc95a5adcf70000,
    0x3d07f22858a0ff6f, 0x3fea000000000000, 0x0000000000000000, 0x3fca93ed3c8ae000,
    0xbd28724350562169, 0x3fe9e00000000000, 0x0000000000000000, 0x3fcb31d8575bd000,
    0xbd0c358d4eace1aa, 0x3fe9c00000000000, 0x0000000000000000, 0x3fcbd087383be000,
    0xbd2d4bc4595412b6, 0x3fe9a00000000000, 0x0000000000000000, 0x3fcc6ffbc6f01000,
    0xbcf1ec72c5962bd2, 0x3fe9600000000000, 0x0000000000000000, 0x3fcdb13db0d49000,
    0xbd2aff2af715b035, 0x3fe9400000000000, 0x0000000000000000, 0x3fce530effe71000,
    0x3cc212276041f430, 0x3fe9200000000000, 0x0000000000000000, 0x3fcef5ade4dd0000,
    0xbcca211565bb8e11, 0x3fe9000000000000, 0x0000000000000000, 0x3fcf991c6cb3b000,
    0x3d1bcbecca0cdf30, 0x3fe8c00000000000, 0x0000000000000000, 0x3fd07138604d5800,
    0x3cf89cdb16ed4e91, 0x3fe8a00000000000, 0x0000000000000000, 0x3fd0c42d67616000,
    0x3d27188b163ceae9, 0x3fe8800000000000, 0x0000000000000000, 0x3fd1178e8227e800,
    0xbd2c210e63a5f01c, 0x3fe8600000000000, 0x0000000000000000, 0x3fd16b5ccbacf800,
    0x3d2b9acdf7a51681, 0x3fe8400000000000, 0x0000000000000000, 0x3fd1bf99635a6800,
    0x3d2ca6ed5147bdb7, 0x3fe8200000000000, 0x0000000000000000, 0x3fd214456d0eb800,
    0x3d0a87deba46baea, 0x3fe7e00000000000, 0x0000000000000000, 0x3fd2bef07cdc9000,
    0x3d2a9cfa4a5004f4, 0x3fe7c00000000000, 0x0000000000000000, 0x3fd314f1e1d36000,
    0xbd28e27ad3213cb8, 0x3fe7a00000000000, 0x0000000000000000, 0x3fd36b6776be1000,
    0x3d116ecdb0f177c8, 0x3fe7800000000000, 0x0000000000000000, 0x3fd3c25277333000,
    0x3d183b54b606bd5c, 0x3fe7600000000000, 0x0000000000000000, 0x3fd419b423d5e800,
    0x3d08e436ec90e09d, 0x3fe7400000000000, 0x0000000000000000, 0x3fd4718dc271c800,
    0xbd2f27ce0967d675, 0x3fe7200000000000, 0x0000000000000000, 0x3fd4c9e09e173000,
    0xbd2e20891b0ad8a4, 0x3fe7000000000000, 0x0000000000000000, 0x3fd522ae0738a000,
    0x3d2ebe708164c759, 0x3fe6e00000000000, 0x0000000000000000, 0x3fd57bf753c8d000,
    0x3d1fadedee5d40ef, 0x3fe6c00000000000, 0x0000000000000000, 0x3fd5d5bddf596000,
    0xbd0a0b2a08a465dc,
];

#[cfg(test)]
mod tests {
    use super::super::libm;

    fn same(a: f64, b: f64) -> bool {
        a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
    }

    fn hex(s: &str) -> u64 {
        u64::from_str_radix(s, 16).unwrap()
    }

    /// Checks one vector file: lines of input bits and output bits, in hex.
    fn check_vectors(text: &str, f1: fn(f64) -> f64, f2: fn(f64, f64) -> f64, two: bool) -> usize {
        let mut n = 0;
        for line in text.lines() {
            let w: Vec<&str> = line.split_whitespace().collect();
            if w.is_empty() {
                continue;
            }
            let x = f64::from_bits(hex(w[0]));
            let (got, want) = if two {
                (f2(x, f64::from_bits(hex(w[1]))), f64::from_bits(hex(w[2])))
            } else {
                (f1(x), f64::from_bits(hex(w[1])))
            };
            assert!(same(got, want), "{}: got {:016x}", line, got.to_bits());
            n += 1;
        }
        n
    }

    fn none(x: f64, _y: f64) -> f64 {
        x
    }

    #[test]
    fn exp_vectors() {
        assert!(check_vectors(include_str!("vectors/exp.txt"), super::exp, none, false) > 1500);
    }

    #[test]
    fn exp2_vectors() {
        assert!(check_vectors(include_str!("vectors/exp2.txt"), super::exp2, none, false) > 1500);
    }

    #[test]
    fn log_vectors() {
        assert!(check_vectors(include_str!("vectors/log.txt"), super::log, none, false) > 1500);
    }

    #[test]
    fn log2_vectors() {
        assert!(check_vectors(include_str!("vectors/log2.txt"), super::log2, none, false) > 1500);
    }

    #[test]
    fn pow_vectors() {
        assert!(check_vectors(include_str!("vectors/pow.txt"), super::exp, super::pow, true) > 1000);
    }

    struct Rng(std::cell::Cell<u64>);

    impl Rng {
        fn new(seed: u64) -> Rng {
            Rng(std::cell::Cell::new(seed))
        }

        fn next(&self) -> u64 {
            let mut v = self.0.get();
            v ^= v << 13;
            v ^= v >> 7;
            v ^= v << 17;
            self.0.set(v);
            v
        }

        fn below(&self, n: u64) -> u64 {
            self.next() % n
        }

        fn unit(&self) -> f64 {
            (self.next() >> 11) as f64 / 9007199254740992.0
        }

        fn range(&self, lo: f64, hi: f64) -> f64 {
            lo + (hi - lo) * self.unit()
        }

        /// v moved by a few ulps either way.
        fn near(&self, v: f64) -> f64 {
            let d = self.below(64) as i64 - 32;
            f64::from_bits((v.to_bits() as i64).wrapping_add(d) as u64)
        }

        fn sign(&self, v: f64) -> f64 {
            if self.next() & 1 == 0 { v } else { -v }
        }

        /// A double with random bits, or a random exponent-and-mantissa in a band, or a special.
        fn any(&self) -> f64 {
            match self.below(4) {
                0 => f64::from_bits(self.next()),
                1 => f64::from_bits(self.below(1 << 52) | self.below(2) << 63),
                2 => SPECIALS[self.below(SPECIALS.len() as u64) as usize],
                _ => self.sign(f64::from_bits(self.below(0x7ff0_0000_0000_0000))),
            }
        }
    }

    const SPECIALS: [f64; 16] = [
        0.0,
        -0.0,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
        1.0,
        -1.0,
        2.0,
        0.5,
        f64::MIN_POSITIVE,
        f64::MAX,
        -f64::MAX,
        5e-324,
        -5e-324,
        f64::EPSILON,
        1e-300,
    ];

    /// With RJQ_GLIBC_VECTORS=<dir>, writes the sampled glibc results as the vector file.
    fn write_vectors(name: &str, text: &str) {
        if let Ok(dir) = std::env::var("RJQ_GLIBC_VECTORS") {
            std::fs::write(format!("{dir}/{name}.txt"), text).unwrap();
        }
    }

    fn oracle_on() -> bool {
        std::env::var_os("RJQ_GLIBC_ORACLE").is_some()
    }

    fn run1(name: &str, f: fn(f64) -> f64, g: fn(f64) -> f64, pick: fn(&Rng) -> f64) {
        let rng = Rng::new(0x9e37_79b9_7f4a_7c15);
        let mut bad = 0;
        let n = 3_000_000;
        let mut out = String::new();
        for i in 0..n {
            let x = pick(&rng);
            let (got, want) = (f(x), g(x));
            if i % 1700 == 0 {
                out.push_str(&format!("{:016x} {:016x}\n", x.to_bits(), want.to_bits()));
            }
            if !same(got, want) {
                if bad < 20 {
                    println!("{} {:016x} want {:016x} got {:016x}", name, x.to_bits(), want.to_bits(), got.to_bits());
                }
                bad += 1;
            }
        }
        println!("{}: {} inputs, {} mismatches", name, n, bad);
        write_vectors(name, &out);
        assert_eq!(bad, 0);
    }

    fn gen_exp(r: &Rng) -> f64 {
        match r.below(8) {
            0 => r.any(),
            1 => r.range(-750.0, 720.0),
            2 => r.range(-40.0, 40.0),
            3 => r.sign(r.near([f64::from_bits(0x3c90_0000_0000_0000), 512.0, 1024.0, 708.0, 709.782712893384, 0.5][r.below(6) as usize])),
            4 => r.near([-708.3964185322641, -745.1332191019411, -744.44007192138122, -740.0][r.below(4) as usize]),
            5 => r.sign(f64::from_bits(r.below(0x3c90_0000_0000_0000))),
            6 => r.near((r.below(200_000) as f64 - 100_000.5) * 0.005415212348111709),
            _ => r.sign(r.range(512.0, 1024.0)),
        }
    }

    fn gen_exp2(r: &Rng) -> f64 {
        match r.below(8) {
            0 => r.any(),
            1 => r.range(-1080.0, 1030.0),
            2 => r.range(-2.0, 2.0),
            3 => r.sign(r.near([f64::from_bits(0x3c90_0000_0000_0000), 512.0, 928.0, 1024.0, 1022.0, 1074.0, 1075.0][r.below(7) as usize])),
            4 => r.range(-1076.0, -1020.0),
            5 => r.sign(f64::from_bits(r.below(0x3c90_0000_0000_0000))),
            6 => r.near((r.below(400_000) as f64 - 200_000.5) / 128.0),
            _ => (r.below(2200) as f64 - 1100.0) + [0.0, 0.5, 0.25][r.below(3) as usize],
        }
    }

    fn gen_log(r: &Rng) -> f64 {
        match r.below(8) {
            0 => r.any(),
            1 => r.range(0.9, 1.1),
            2 => 1.0 + r.sign(f64::from_bits(r.below(0x3fb0_0000_0000_0000))),
            3 => r.near([0.9375, 1.064697265625, 0.9576721191406250, 1.04428863525390625, 1.0][r.below(5) as usize]),
            4 => f64::from_bits(r.below(0x0010_0000_0000_0000)),
            5 => f64::from_bits(r.below(0x7ff0_0000_0000_0000)),
            6 => r.near(f64::from_bits(0x3fe6_0000_0000_0000 + (r.below(4096) << 45))),
            _ => r.range(0.0, 1e6),
        }
    }

    fn gen_pow_x(r: &Rng) -> f64 {
        match r.below(10) {
            0 => r.any(),
            1 => r.sign(r.range(0.0, 10.0)),
            2 => 1.0 + r.sign(f64::from_bits(r.below(0x3fb0_0000_0000_0000))),
            3 => r.sign(f64::from_bits(r.below(0x0010_0000_0000_0000))),
            4 => r.sign(r.below(1000) as f64),
            5 => r.sign(f64::from_bits(r.below(0x7ff0_0000_0000_0000))),
            6 => r.sign(r.near([1.0, 2.0, 0.5, 10.0, f64::MIN_POSITIVE][r.below(5) as usize])),
            7 => SPECIALS[r.below(SPECIALS.len() as u64) as usize],
            8 => r.near(f64::from_bits(0x3fe6_9555_0000_0000 + (r.below(4096) << 45))),
            _ => r.sign(r.range(0.9, 1.1)),
        }
    }

    fn gen_pow_y(r: &Rng, x: f64) -> f64 {
        match r.below(12) {
            0 => r.any(),
            1 => r.sign(r.below(64) as f64),
            2 => r.sign(r.below(1 << 53) as f64),
            3 => r.sign(r.below(2000) as f64 + 0.5),
            4 => r.sign(r.near([0.5, 1.0, 2.0, 3.0, 1.5][r.below(5) as usize])),
            5 => r.sign(r.near(f64::from_bits(Y_EDGES[r.below(6) as usize]))),
            6 => r.range(-50.0, 50.0),
            7 => SPECIALS[r.below(SPECIALS.len() as u64) as usize],
            8 => r.sign(f64::from_bits(r.below(0x43e0_0000_0000_0000))),
            9 => r.sign(f64::from_bits(r.below(0x3be0_0000_0000_0000))),
            _ => {
                let t = [709.78, 709.0, -708.4, -745.13, -740.0, 700.0, -720.0][r.below(7) as usize];
                let lx = libm::host::ln(x.abs());
                r.near(t / lx * (1.0 + r.range(-1e-4, 1e-4)))
            }
        }
    }

    const Y_EDGES: [u64; 6] = [
        0x43e0_0000_0000_0000,
        0x3be0_0000_0000_0000,
        0x43d7_4900_0000_0000,
        0x3bee_7b60_0000_0000,
        0x4340_0000_0000_0000,
        0x4330_0000_0000_0000,
    ];

    #[test]
    fn exp_oracle() {
        if oracle_on() {
            run1("exp", super::exp, libm::host::exp, gen_exp);
        }
    }

    #[test]
    fn exp2_oracle() {
        if oracle_on() {
            run1("exp2", super::exp2, libm::host::exp2, gen_exp2);
        }
    }

    #[test]
    fn log_oracle() {
        if oracle_on() {
            run1("log", super::log, libm::host::ln, gen_log);
        }
    }

    #[test]
    fn log2_oracle() {
        if oracle_on() {
            run1("log2", super::log2, libm::host::log2, gen_log);
        }
    }

    #[test]
    fn pow_oracle() {
        if !oracle_on() {
            return;
        }
        let rng = Rng::new(0x2545_f491_4f6c_dd1d);
        let mut bad = 0;
        let n = 4_000_000;
        let mut out = String::new();
        for i in 0..n {
            let x = gen_pow_x(&rng);
            let y = gen_pow_y(&rng, x);
            let (got, want) = (super::pow(x, y), libm::host::powf(x, y));
            if i % 3400 == 0 {
                out.push_str(&format!("{:016x} {:016x} {:016x}\n", x.to_bits(), y.to_bits(), want.to_bits()));
            }
            if !same(got, want) {
                if bad < 20 {
                    println!("pow {:016x} {:016x} want {:016x} got {:016x}", x.to_bits(), y.to_bits(), want.to_bits(), got.to_bits());
                }
                bad += 1;
            }
        }
        println!("pow: {} inputs, {} mismatches", n, bad);
        write_vectors("pow", &out);
        assert_eq!(bad, 0);
    }
}
