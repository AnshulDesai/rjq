// Every libm function rjq needs goes through here. Each one moves to its glibc port, so the
// cargo and Rattle builds give the same answers as jq, which links glibc 2.34's libm.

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

pub fn atan2(x: f64, y: f64) -> f64 {
    x.atan2(y)
}

pub fn powf(x: f64, y: f64) -> f64 {
    x.powf(y)
}

pub fn hypot(x: f64, y: f64) -> f64 {
    x.hypot(y)
}
