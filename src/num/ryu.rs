// NOTICE: ported from Ryu, Copyright 2018 Ulf Adams, Apache-2.0 or BSL-1.0; see src/num/NOTICE.

use super::ryu_table::{POW5_INV_SPLIT, POW5_SPLIT};

const MANTISSA_BITS: u32 = 52;
const BIAS: i32 = 1023;
const POW5_INV_BITCOUNT: i32 = 125;
const POW5_BITCOUNT: i32 = 125;

fn umul128(a: u64, b: u64) -> (u64, u64) {
    let a_lo = a & 0xffff_ffff;
    let a_hi = a >> 32;
    let b_lo = b & 0xffff_ffff;
    let b_hi = b >> 32;
    let b00 = a_lo * b_lo;
    let b01 = a_lo * b_hi;
    let b10 = a_hi * b_lo;
    let b11 = a_hi * b_hi;
    let mid1 = b10 + (b00 >> 32);
    let mid2 = b01 + (mid1 & 0xffff_ffff);
    let hi = b11 + (mid1 >> 32) + (mid2 >> 32);
    let lo = (mid2 << 32) | (b00 & 0xffff_ffff);
    (lo, hi)
}

fn mul_shift_64(m: u64, mul: &[u64; 2], j: u32) -> u64 {
    let (_, b0_hi) = umul128(m, mul[0]);
    let (b2_lo, b2_hi) = umul128(m, mul[1]);
    let lo = b2_lo.wrapping_add(b0_hi);
    let hi = b2_hi + (lo < b2_lo) as u64;
    let dist = j - 64;
    (hi << (64 - dist)) | (lo >> dist)
}

fn pow5_factor(value: u64) -> u32 {
    let mut v = value;
    let mut count = 0;
    while v != 0 && v % 5 == 0 {
        v /= 5;
        count += 1;
    }
    count
}

fn multiple_of_power_of_5(value: u64, p: u32) -> bool {
    pow5_factor(value) >= p
}

fn multiple_of_power_of_2(value: u64, p: u32) -> bool {
    (value & ((1u64 << p) - 1)) == 0
}

fn pow5bits(e: i32) -> i32 {
    (((e as u32) * 1217359) >> 19) as i32 + 1
}

fn log10_pow2(e: i32) -> u32 {
    ((e as u32) * 78913) >> 18
}

fn log10_pow5(e: i32) -> u32 {
    ((e as u32) * 732923) >> 20
}

/// The shortest decimal `(digits, exponent)` with `digits * 10^exponent` reading back as `x`; `x` must be finite and positive.
pub fn shortest(x: f64) -> (u64, i32) {
    let bits = x.to_bits();
    let ieee_mantissa = bits & ((1u64 << MANTISSA_BITS) - 1);
    let ieee_exponent = ((bits >> MANTISSA_BITS) & 0x7ff) as u32;
    let e2: i32;
    let m2: u64;
    if ieee_exponent == 0 {
        e2 = 1 - BIAS - MANTISSA_BITS as i32 - 2;
        m2 = ieee_mantissa;
    } else {
        e2 = ieee_exponent as i32 - BIAS - MANTISSA_BITS as i32 - 2;
        m2 = (1u64 << MANTISSA_BITS) | ieee_mantissa;
    }
    let accept_bounds = (m2 & 1) == 0;
    let mv = 4 * m2;
    let mm_shift = (ieee_mantissa != 0 || ieee_exponent <= 1) as u64;
    let mut vr: u64;
    let mut vp: u64;
    let mut vm: u64;
    let e10: i32;
    let mut vm_trailing = false;
    let mut vr_trailing = false;
    if e2 >= 0 {
        let q = log10_pow2(e2) - (e2 > 3) as u32;
        e10 = q as i32;
        let k = POW5_INV_BITCOUNT + pow5bits(q as i32) - 1;
        let i = -e2 + q as i32 + k;
        let mul = &POW5_INV_SPLIT[q as usize];
        vr = mul_shift_64(4 * m2, mul, i as u32);
        vp = mul_shift_64(4 * m2 + 2, mul, i as u32);
        vm = mul_shift_64(4 * m2 - 1 - mm_shift, mul, i as u32);
        if q <= 21 {
            if mv % 5 == 0 {
                vr_trailing = multiple_of_power_of_5(mv, q);
            } else if accept_bounds {
                vm_trailing = multiple_of_power_of_5(mv - 1 - mm_shift, q);
            } else {
                vp -= multiple_of_power_of_5(mv + 2, q) as u64;
            }
        }
    } else {
        let q = log10_pow5(-e2) - (-e2 > 1) as u32;
        e10 = q as i32 + e2;
        let i = -e2 - q as i32;
        let k = pow5bits(i) - POW5_BITCOUNT;
        let j = q as i32 - k;
        let mul = &POW5_SPLIT[i as usize];
        vr = mul_shift_64(4 * m2, mul, j as u32);
        vp = mul_shift_64(4 * m2 + 2, mul, j as u32);
        vm = mul_shift_64(4 * m2 - 1 - mm_shift, mul, j as u32);
        if q <= 1 {
            vr_trailing = true;
            if accept_bounds {
                vm_trailing = mm_shift == 1;
            } else {
                vp -= 1;
            }
        } else if q < 63 {
            vr_trailing = multiple_of_power_of_2(mv, q);
        }
    }
    let mut removed = 0i32;
    let output: u64;
    if vm_trailing || vr_trailing {
        let mut last_removed = 0u64;
        while vp / 10 > vm / 10 {
            vm_trailing &= vm % 10 == 0;
            vr_trailing &= last_removed == 0;
            last_removed = vr % 10;
            vr /= 10;
            vp /= 10;
            vm /= 10;
            removed += 1;
        }
        if vm_trailing {
            while vm % 10 == 0 {
                vr_trailing &= last_removed == 0;
                last_removed = vr % 10;
                vr /= 10;
                vm /= 10;
                removed += 1;
            }
        }
        // Round half to even when the exact value ends in ...50..0.
        if vr_trailing && last_removed == 5 && vr % 2 == 0 {
            last_removed = 4;
        }
        let up = (vr == vm && (!accept_bounds || !vm_trailing)) || last_removed >= 5;
        output = vr + up as u64;
    } else {
        let mut round_up = false;
        if vp / 100 > vm / 100 {
            round_up = vr % 100 >= 50;
            vr /= 100;
            vp /= 100;
            vm /= 100;
            removed += 2;
        }
        while vp / 10 > vm / 10 {
            round_up = vr % 10 >= 5;
            vr /= 10;
            vp /= 10;
            vm /= 10;
            removed += 1;
        }
        output = vr + (vr == vm || round_up) as u64;
    }
    (output, e10 + removed)
}
