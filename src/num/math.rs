// Math builtins that stock Rust's f64 lacks, matching glibc on x86-64. Integer arguments arrive as
// doubles, the way jq passes them, and convert like C's implicit conversion there (cvttsd2si).

use super::libm;

pub use super::bessel::{j0, j1, jn, y0, y1, yn};
pub use super::erf::{erf, erfc};
pub use super::gamma::{lgamma, lgamma_r};
pub use super::glibc::{cbrt, tgamma};

pub(crate) fn hi_word(x: f64) -> u32 {
    (x.to_bits() >> 32) as u32
}

pub(crate) fn lo_word(x: f64) -> u32 {
    x.to_bits() as u32
}

pub(crate) fn with_lo_zero(x: f64) -> f64 {
    f64::from_bits(x.to_bits() & 0xffff_ffff_0000_0000)
}

/// C's double-to-int conversion on x86-64: out of range and NaN become `INT_MIN`.
pub fn to_c_int(x: f64) -> i32 {
    if x.is_nan() || x >= 2147483648.0 || x <= -2147483649.0 {
        i32::MIN
    } else {
        x as i32
    }
}

/// C's double-to-long conversion on x86-64: out of range and NaN become `LONG_MIN`.
pub fn to_c_long(x: f64) -> i64 {
    if x.is_nan() || x >= 9223372036854775808.0 || x < -9223372036854775808.0 {
        i64::MIN
    } else {
        x as i64
    }
}

/// `frexp`: a mantissa in [0.5, 1) and a power of two.
pub fn frexp(x: f64) -> (f64, i32) {
    let bits = x.to_bits();
    let e = ((bits >> 52) & 0x7ff) as i32;
    if e == 0 {
        if x == 0.0 {
            return (x, 0);
        }
        let (m, e2) = frexp(x * f64::from_bits(0x43f0_0000_0000_0000));
        return (m, e2 - 64);
    }
    if e == 0x7ff {
        return (x, 0);
    }
    let m = f64::from_bits((bits & 0x800f_ffff_ffff_ffff) | 0x3fe0_0000_0000_0000);
    (m, e - 0x3fe)
}

/// `scalbn`: x times 2^n with one rounding, even into the subnormal range.
pub fn scalbn(x: f64, n: i64) -> f64 {
    let mut y = x;
    let mut n = n;
    let p1023 = f64::from_bits(0x7fe0_0000_0000_0000);
    let pm969 = f64::from_bits(0x0360_0000_0000_0000);
    if n > 1023 {
        y *= p1023;
        n -= 1023;
        if n > 1023 {
            y *= p1023;
            n -= 1023;
            if n > 1023 {
                n = 1023;
            }
        }
    } else if n < -1022 {
        // Stop at 2^-969 per step so the last multiply rounds only once in the subnormal range.
        y *= pm969;
        n += 1022 - 53;
        if n < -1022 {
            y *= pm969;
            n += 1022 - 53;
            if n < -1022 {
                n = -1022;
            }
        }
    }
    y * f64::from_bits(((0x3ff + n) as u64) << 52)
}

/// `ldexp(x; e)`, with `e` converted to C `int`.
pub fn ldexp(x: f64, e: f64) -> f64 {
    scalbn(x, to_c_int(e) as i64)
}

/// `scalbln(x; e)`, with `e` converted to C `long`.
pub fn scalbln(x: f64, e: f64) -> f64 {
    scalbn(x, to_c_long(e).clamp(-100_000, 100_000))
}

/// glibc's `scalb`: like scalbn, but a non-integral exponent is invalid.
pub fn scalb(x: f64, f: f64) -> f64 {
    if x.is_nan() {
        return x * f;
    }
    if !f.is_finite() {
        if f.is_nan() || f > 0.0 {
            return x * f;
        }
        if x == 0.0 {
            return x;
        }
        return x / -f;
    }
    if f.abs() >= 2147483648.0 || (f as i32) as f64 != f {
        if f.round_ties_even() != f {
            return f64::NAN;
        }
        return scalbn(x, if f > 65000.0 { 65000 } else { -65000 });
    }
    scalbn(x, f as i64)
}

fn ilogb(x: f64) -> i32 {
    let e = ((x.to_bits() >> 52) & 0x7ff) as i32;
    if e == 0 {
        if x == 0.0 {
            return i32::MIN;
        }
        let m = x.to_bits() << 12;
        return -1023 - m.leading_zeros() as i32;
    }
    if e == 0x7ff {
        return if x.is_nan() { i32::MIN } else { i32::MAX };
    }
    e - 1023
}

/// `logb`: the unbiased binary exponent as a double.
pub fn logb(x: f64) -> f64 {
    if x == 0.0 {
        return f64::NEG_INFINITY;
    }
    if !x.is_finite() {
        return x * x;
    }
    ilogb(x) as f64
}

/// glibc's `significand`: `scalb(x, -ilogb(x))`.
pub fn significand(x: f64) -> f64 {
    scalb(x, -(ilogb(x) as f64))
}

/// IEEE `remainder`: x - n*y with n the nearest integer to x/y, ties to even.
pub fn remainder(x: f64, y: f64) -> f64 {
    if x.is_nan() || y.is_nan() {
        return x + y;
    }
    if y == 0.0 || x.is_infinite() {
        return f64::NAN;
    }
    let p = y.abs();
    let mut r = x.abs();
    if r == p {
        return 0.0 * x;
    }
    if p <= f64::MAX / 2.0 {
        r %= p + p;
    }
    if p < f64::from_bits(0x0020_0000_0000_0000) {
        if r + r > p {
            r -= p;
            if r + r >= p {
                r -= p;
            }
        }
    } else {
        let half = 0.5 * p;
        if r > half {
            r -= p;
            if r >= half {
                r -= p;
            }
        }
    }
    if x.is_sign_negative() { -r } else { r }
}

/// `drem`: glibc's old name for `remainder`.
pub fn drem(x: f64, y: f64) -> f64 {
    remainder(x, y)
}

/// `rint` in the default rounding mode: nearest integer, ties to even.
pub fn rint(x: f64) -> f64 {
    x.round_ties_even()
}

/// `nearbyint`: `rint` without raising inexact.
pub fn nearbyint(x: f64) -> f64 {
    x.round_ties_even()
}

/// `trunc`: round toward zero.
pub fn trunc(x: f64) -> f64 {
    x.trunc()
}

/// C `round`: nearest integer, ties away from zero.
pub fn round(x: f64) -> f64 {
    x.round()
}

/// `fdim`: x - y when positive, otherwise +0.
pub fn fdim(x: f64, y: f64) -> f64 {
    if x.is_nan() || y.is_nan() {
        return x + y;
    }
    if x > y { x - y } else { 0.0 }
}

/// `fma`: x*y + z with a single rounding.
pub fn fma(x: f64, y: f64, z: f64) -> f64 {
    x.mul_add(y, z)
}

/// C `fmod`: the exact remainder with the sign of x.
pub fn fmod(x: f64, y: f64) -> f64 {
    x % y
}

/// `nextafter`: the next double after x in the direction of y.
pub fn nextafter(x: f64, y: f64) -> f64 {
    if x.is_nan() || y.is_nan() {
        return x + y;
    }
    if x == y {
        return y;
    }
    if x == 0.0 {
        let tiny = f64::from_bits(1);
        return if y > 0.0 { tiny } else { -tiny };
    }
    let bits = x.to_bits();
    let away = (y > x) == (x > 0.0);
    f64::from_bits(if away { bits + 1 } else { bits - 1 })
}

/// `nexttoward`: `nextafter` with a long double target, which every double is exactly.
pub fn nexttoward(x: f64, y: f64) -> f64 {
    nextafter(x, y)
}

/// `copysign`: the magnitude of x with the sign of y.
pub fn copysign(x: f64, y: f64) -> f64 {
    x.copysign(y)
}

/// `modf`: the fractional and integral parts, both with the sign of x.
pub fn modf(x: f64) -> (f64, f64) {
    if x.is_nan() {
        return (x, x);
    }
    let i = x.trunc();
    if x.is_infinite() {
        return (0.0f64.copysign(x), x);
    }
    ((x - i).copysign(x), i)
}

/// `atanh` as in FreeBSD msun e_atanh.c (Sun, freely redistributable), the same steps glibc takes.
pub fn atanh(x: f64) -> f64 {
    let xa = x.abs();
    let t = if xa < 0.5 {
        if xa < f64::from_bits(0x3e30_0000_0000_0000) {
            return x;
        }
        let t = xa + xa;
        0.5 * libm::ln_1p(t + t * xa / (1.0 - xa))
    } else if xa < 1.0 {
        0.5 * libm::ln_1p((xa + xa) / (1.0 - xa))
    } else if xa > 1.0 {
        return f64::NAN;
    } else {
        return x / 0.0;
    };
    t.copysign(x)
}

/// glibc 2.34's `exp10`: ln 10 split so the high product is exact, then two `exp` calls.
pub fn exp10(x: f64) -> f64 {
    const LN10: f64 = std::f64::consts::LN_10;
    if !x.is_finite() {
        return libm::exp(x);
    }
    if x < -332.0 {
        return 0.0;
    }
    if x > 309.0 {
        return f64::INFINITY;
    }
    if x.abs() < f64::from_bits(0x3c70_0000_0000_0000) {
        return 1.0;
    }
    let ln10_hi = f64::from_bits(0x4002_6bb1_b800_0000);
    let ln10_lo = f64::from_bits(0x3e5d_aaa8_ac16_ea57);
    let hi = f64::from_bits(x.to_bits() & 0xffff_ffff_f800_0000);
    let lo = x - hi;
    libm::exp(hi * ln10_hi) * libm::exp(hi * ln10_lo + lo * LN10)
}
