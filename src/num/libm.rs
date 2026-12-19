// Every libm function rjq needs goes through here, to a step-for-step port of glibc 2.34,
// so the cargo and Rattle builds give jq's exact answers.

use super::{glibc_atrig, glibc_exp, glibc_hyp, glibc_log, glibc_trig};

pub fn sin(x: f64) -> f64 {
    glibc_trig::sin(x)
}

pub fn cos(x: f64) -> f64 {
    glibc_trig::cos(x)
}

pub fn tan(x: f64) -> f64 {
    glibc_trig::tan(x)
}

pub fn asin(x: f64) -> f64 {
    glibc_atrig::asin(x)
}

pub fn acos(x: f64) -> f64 {
    glibc_atrig::acos(x)
}

pub fn atan(x: f64) -> f64 {
    glibc_atrig::atan(x)
}

pub fn exp(x: f64) -> f64 {
    glibc_exp::exp(x)
}

pub fn exp2(x: f64) -> f64 {
    glibc_exp::exp2(x)
}

pub fn ln(x: f64) -> f64 {
    glibc_exp::log(x)
}

pub fn log2(x: f64) -> f64 {
    glibc_exp::log2(x)
}

pub fn log10(x: f64) -> f64 {
    glibc_log::log10(x)
}

pub fn exp_m1(x: f64) -> f64 {
    glibc_log::expm1(x)
}

pub fn ln_1p(x: f64) -> f64 {
    glibc_log::log1p(x)
}

pub fn sinh(x: f64) -> f64 {
    glibc_hyp::sinh(x)
}

pub fn cosh(x: f64) -> f64 {
    glibc_hyp::cosh(x)
}

pub fn tanh(x: f64) -> f64 {
    glibc_hyp::tanh(x)
}

pub fn asinh(x: f64) -> f64 {
    glibc_hyp::asinh(x)
}

pub fn acosh(x: f64) -> f64 {
    glibc_hyp::acosh(x)
}

pub fn atan2(x: f64, y: f64) -> f64 {
    glibc_atrig::atan2(x, y)
}

pub fn powf(x: f64, y: f64) -> f64 {
    glibc_exp::pow(x, y)
}

pub fn hypot(x: f64, y: f64) -> f64 {
    glibc_log::hypot(x, y)
}

pub fn sin_cos(x: f64) -> (f64, f64) {
    glibc_trig::sincos(x)
}

pub fn atanh(x: f64) -> f64 {
    glibc_hyp::atanh(x)
}

/// The host's own libm through std, for the oracle tests: glibc 2.34's in the cargo build.
#[cfg(test)]
pub mod host {
    /// Out of line so LLVM makes this pair one glibc `sincos` call, as bessel.rs once relied on.
    #[inline(never)]
    pub fn sin_cos(x: f64) -> (f64, f64) {
        x.sin_cos()
    }

    pub fn sin(x: f64) -> f64 {
        x.sin()
    }

    pub fn cos(x: f64) -> f64 {
        x.cos()
    }

    pub fn tan(x: f64) -> f64 {
        x.tan()
    }

    pub fn asin(x: f64) -> f64 {
        x.asin()
    }

    pub fn acos(x: f64) -> f64 {
        x.acos()
    }

    pub fn atan(x: f64) -> f64 {
        x.atan()
    }

    pub fn exp(x: f64) -> f64 {
        x.exp()
    }

    pub fn exp2(x: f64) -> f64 {
        x.exp2()
    }

    pub fn ln(x: f64) -> f64 {
        x.ln()
    }

    pub fn log2(x: f64) -> f64 {
        x.log2()
    }

    pub fn log10(x: f64) -> f64 {
        x.log10()
    }

    pub fn exp_m1(x: f64) -> f64 {
        x.exp_m1()
    }

    pub fn ln_1p(x: f64) -> f64 {
        x.ln_1p()
    }

    pub fn sinh(x: f64) -> f64 {
        x.sinh()
    }

    pub fn cosh(x: f64) -> f64 {
        x.cosh()
    }

    pub fn tanh(x: f64) -> f64 {
        x.tanh()
    }

    pub fn asinh(x: f64) -> f64 {
        x.asinh()
    }

    pub fn acosh(x: f64) -> f64 {
        x.acosh()
    }

    /// std's atanh isn't glibc's; this is glibc's e_atanh.c over std's (glibc's) log1p.
    pub fn atanh(x: f64) -> f64 {
        let xa = x.abs();
        let t = if xa < 0.5 {
            if xa < f64::from_bits(0x3e30_0000_0000_0000) {
                return x;
            }
            let t = xa + xa;
            0.5 * (t + t * xa / (1.0 - xa)).ln_1p()
        } else if xa < 1.0 {
            0.5 * ((xa + xa) / (1.0 - xa)).ln_1p()
        } else if xa > 1.0 {
            return (x - x) / (x - x);
        } else {
            return x / 0.0;
        };
        t.copysign(x)
    }

    pub fn atan2(x: f64, y: f64) -> f64 {
        x.atan2(y)
    }

    pub fn powf(x: f64, y: f64) -> f64 {
        x.powf(y)
    }

    pub fn hypot(x: f64, y: f64) -> f64 {
        x.hypot(y)
    }
}
