// NOTICE: ported from FreeBSD msun e_j0.c, e_j1.c, e_jn.c via musl, with glibc 2.34's polynomial grouping; Copyright (C) 1993 Sun Microsystems, freely redistributable with this notice.

use super::libm;
use super::math::{hi_word, lo_word, to_c_int};

const INVSQRTPI: f64 = 5.64189583547756279280e-01;
const TPI: f64 = 6.36619772367581382433e-01;

const J0_PR8: [f64; 6] = [0.00000000000000000000e+00, -7.03124999999900357484e-02, -8.08167041275349795626e+00, -2.57063105679704847262e+02, -2.48521641009428822144e+03, -5.25304380490729545272e+03];
const J0_PS8: [f64; 5] = [1.16534364619668181717e+02, 3.83374475364121826715e+03, 4.05978572648472545552e+04, 1.16752972564375915681e+05, 4.76277284146730962675e+04];
const J0_PR5: [f64; 6] = [-1.14125464691894502584e-11, -7.03124940873599280078e-02, -4.15961064470587782438e+00, -6.76747652265167261021e+01, -3.31231299649172967747e+02, -3.46433388365604912451e+02];
const J0_PS5: [f64; 5] = [6.07539382692300335975e+01, 1.05125230595704579173e+03, 5.97897094333855784498e+03, 9.62544514357774460223e+03, 2.40605815922939109441e+03];
const J0_PR3: [f64; 6] = [-2.54704601771951915620e-09, -7.03119616381481654654e-02, -2.40903221549529611423e+00, -2.19659774734883086467e+01, -5.80791704701737572236e+01, -3.14479470594888503854e+01];
const J0_PS3: [f64; 5] = [3.58560338055209726349e+01, 3.61513983050303863820e+02, 1.19360783792111533330e+03, 1.12799679856907414432e+03, 1.73580930813335754692e+02];
const J0_PR2: [f64; 6] = [-8.87534333032526411254e-08, -7.03030995483624743247e-02, -1.45073846780952986357e+00, -7.63569613823527770791e+00, -1.11931668860356747786e+01, -3.23364579351335335033e+00];
const J0_PS2: [f64; 5] = [2.22202997532088808441e+01, 1.36206794218215208048e+02, 2.70470278658083486789e+02, 1.53875394208320329881e+02, 1.46576176948256193810e+01];
const J0_QR8: [f64; 6] = [0.00000000000000000000e+00, 7.32421874999935051953e-02, 1.17682064682252693899e+01, 5.57673380256401856059e+02, 8.85919720756468632317e+03, 3.70146267776887834771e+04];
const J0_QS8: [f64; 6] = [1.63776026895689824414e+02, 8.09834494656449805916e+03, 1.42538291419120476348e+05, 8.03309257119514397345e+05, 8.40501579819060512818e+05, -3.43899293537866615225e+05];
const J0_QR5: [f64; 6] = [1.84085963594515531381e-11, 7.32421766612684765896e-02, 5.83563508962056953777e+00, 1.35111577286449829671e+02, 1.02724376596164097464e+03, 1.98997785864605384631e+03];
const J0_QS5: [f64; 6] = [8.27766102236537761883e+01, 2.07781416421392987104e+03, 1.88472887785718085070e+04, 5.67511122894947329769e+04, 3.59767538425114471465e+04, -5.35434275601944773371e+03];
const J0_QR3: [f64; 6] = [4.37741014089738620906e-09, 7.32411180042911447163e-02, 3.34423137516170720929e+00, 4.26218440745412650017e+01, 1.70808091340565596283e+02, 1.66733948696651168575e+02];
const J0_QS3: [f64; 6] = [4.87588729724587182091e+01, 7.09689221056606015736e+02, 3.70414822620111362994e+03, 6.46042516752568917582e+03, 2.51633368920368957333e+03, -1.49247451836156386662e+02];
const J0_QR2: [f64; 6] = [1.50444444886983272379e-07, 7.32234265963079278272e-02, 1.99819174093815998816e+00, 1.44956029347885735348e+01, 3.16662317504781540833e+01, 1.62527075710929267416e+01];
const J0_QS2: [f64; 6] = [3.03655848355219184498e+01, 2.69348118608049844624e+02, 8.44783757595320139444e+02, 8.82935845112488550512e+02, 2.12666388511798828631e+02, -5.31095493882666946917e+00];
const J0_R02: f64 = 1.56249999999999947958e-02;
const J0_R03: f64 = -1.89979294238854721751e-04;
const J0_R04: f64 = 1.82954049532700665670e-06;
const J0_R05: f64 = -4.61832688532103189199e-09;
const J0_S01: f64 = 1.56191029464890010492e-02;
const J0_S02: f64 = 1.16926784663337450260e-04;
const J0_S03: f64 = 5.13546550207318111446e-07;
const J0_S04: f64 = 1.16614003333790000205e-09;
const J0_U00: f64 = -7.38042951086872317523e-02;
const J0_U01: f64 = 1.76666452509181115538e-01;
const J0_U02: f64 = -1.38185671945596898896e-02;
const J0_U03: f64 = 3.47453432093683650238e-04;
const J0_U04: f64 = -3.81407053724364161125e-06;
const J0_U05: f64 = 1.95590137035022920206e-08;
const J0_U06: f64 = -3.98205194132103398453e-11;
const J0_V01: f64 = 1.27304834834123699328e-02;
const J0_V02: f64 = 7.60068627350353253702e-05;
const J0_V03: f64 = 2.59150851840457805467e-07;
const J0_V04: f64 = 4.41110311332675467403e-10;
const J1_U0: [f64; 5] = [-1.96057090646238940668e-01, 5.04438716639811282616e-02, -1.91256895875763547298e-03, 2.35252600561610495928e-05, -9.19099158039878874504e-08];
const J1_V0: [f64; 5] = [1.99167318236649903973e-02, 2.02552581025135171496e-04, 1.35608801097516229404e-06, 6.22741452364621501295e-09, 1.66559246207992079114e-11];
const J1_PR8: [f64; 6] = [0.00000000000000000000e+00, 1.17187499999988647970e-01, 1.32394806593073575129e+01, 4.12051854307378562225e+02, 3.87474538913960532227e+03, 7.91447954031891731574e+03];
const J1_PS8: [f64; 5] = [1.14207370375678408436e+02, 3.65093083420853463394e+03, 3.69562060269033463555e+04, 9.76027935934950801311e+04, 3.08042720627888811578e+04];
const J1_PR5: [f64; 6] = [1.31990519556243522749e-11, 1.17187493190614097638e-01, 6.80275127868432871736e+00, 1.08308182990189109773e+02, 5.17636139533199752805e+02, 5.28715201363337541807e+02];
const J1_PS5: [f64; 5] = [5.92805987221131331921e+01, 9.91401418733614377743e+02, 5.35326695291487976647e+03, 7.84469031749551231769e+03, 1.50404688810361062679e+03];
const J1_PR3: [f64; 6] = [3.02503916137373618024e-09, 1.17186865567253592491e-01, 3.93297750033315640650e+00, 3.51194035591636932736e+01, 9.10550110750781271918e+01, 4.85590685197364919645e+01];
const J1_PS3: [f64; 5] = [3.47913095001251519989e+01, 3.36762458747825746741e+02, 1.04687139975775130551e+03, 8.90811346398256432622e+02, 1.03787932439639277504e+02];
const J1_PR2: [f64; 6] = [1.07710830106873743082e-07, 1.17176219462683348094e-01, 2.36851496667608785174e+00, 1.22426109148261232917e+01, 1.76939711271687727390e+01, 5.07352312588818499250e+00];
const J1_PS2: [f64; 5] = [2.14364859363821409488e+01, 1.25290227168402751090e+02, 2.32276469057162813669e+02, 1.17679373287147100768e+02, 8.36463893371618283368e+00];
const J1_QR8: [f64; 6] = [0.00000000000000000000e+00, -1.02539062499992714161e-01, -1.62717534544589987888e+01, -7.59601722513950107896e+02, -1.18498066702429587167e+04, -4.84385124285750353010e+04];
const J1_QS8: [f64; 6] = [1.61395369700722909556e+02, 7.82538599923348465381e+03, 1.33875336287249578163e+05, 7.19657723683240939863e+05, 6.66601232617776375264e+05, -2.94490264303834643215e+05];
const J1_QR5: [f64; 6] = [-2.08979931141764104297e-11, -1.02539050241375426231e-01, -8.05644828123936029840e+00, -1.83669607474888380239e+02, -1.37319376065508163265e+03, -2.61244440453215656817e+03];
const J1_QS5: [f64; 6] = [8.12765501384335777857e+01, 1.99179873460485964642e+03, 1.74684851924908907677e+04, 4.98514270910352279316e+04, 2.79480751638918118260e+04, -4.71918354795128470869e+03];
const J1_QR3: [f64; 6] = [-5.07831226461766561369e-09, -1.02537829820837089745e-01, -4.61011581139473403113e+00, -5.78472216562783643212e+01, -2.28244540737631695038e+02, -2.19210128478909325622e+02];
const J1_QS3: [f64; 6] = [4.76651550323729509273e+01, 6.73865112676699709482e+02, 3.38015286679526343505e+03, 5.54772909720722782367e+03, 1.90311919338810798763e+03, -1.35201191444307340817e+02];
const J1_QR2: [f64; 6] = [-1.78381727510958865572e-07, -1.02517042607985553460e-01, -2.75220568278187460720e+00, -1.96636162643703720221e+01, -4.23253133372830490089e+01, -2.13719211703704061733e+01];
const J1_QS2: [f64; 6] = [2.95333629060523854548e+01, 2.52981549982190529136e+02, 7.57502834868645436472e+02, 7.39393205320467245656e+02, 1.55949003336666123687e+02, -4.95949898822628210127e+00];
const J1_R00: f64 = -6.25000000000000000000e-02;
const J1_R01: f64 = 1.40705666955189706048e-03;
const J1_R02: f64 = -1.59955631084035597520e-05;
const J1_R03: f64 = 4.96727999609584448412e-08;
const J1_S01: f64 = 1.91537599538363460805e-02;
const J1_S02: f64 = 1.85946785588630915560e-04;
const J1_S03: f64 = 1.17718464042623683263e-06;
const J1_S04: f64 = 5.04636257076217042715e-09;
const J1_S05: f64 = 1.23542274426137913908e-11;

fn band(ix: u32) -> usize {
    if ix >= 0x4020_0000 {
        0
    } else if ix >= 0x4012_2e8b {
        1
    } else if ix >= 0x4006_db6d {
        2
    } else {
        3
    }
}

// Polynomials are grouped in pairs the way glibc's e_j0.c and e_j1.c group them, so the
// results match glibc bit for bit.
fn ratio(x: f64, p: &[f64; 6], q: &[f64], long_q: bool) -> f64 {
    let z = 1.0 / (x * x);
    let z2 = z * z;
    let z4 = z2 * z2;
    let r = (p[0] + z * p[1]) + z2 * (p[2] + z * p[3]) + z4 * (p[4] + z * p[5]);
    let mut s = (1.0 + z * q[0]) + z2 * (q[1] + z * q[2]) + z4 * (q[3] + z * q[4]);
    if long_q {
        s += z4 * z2 * q[5];
    }
    r / s
}

/// glibc skips the rational fit past 2^28, where it rounds to the leading term.
fn huge_arg(x: f64) -> bool {
    hi_word(x) & 0x7fff_ffff >= 0x41b0_0000
}

fn pzero(x: f64) -> f64 {
    if huge_arg(x) {
        return 1.0;
    }
    let t = match band(hi_word(x) & 0x7fff_ffff) {
        0 => (&J0_PR8, &J0_PS8),
        1 => (&J0_PR5, &J0_PS5),
        2 => (&J0_PR3, &J0_PS3),
        _ => (&J0_PR2, &J0_PS2),
    };
    1.0 + ratio(x, t.0, t.1, false)
}

fn qzero(x: f64) -> f64 {
    if huge_arg(x) {
        return -0.125 / x;
    }
    let t = match band(hi_word(x) & 0x7fff_ffff) {
        0 => (&J0_QR8, &J0_QS8),
        1 => (&J0_QR5, &J0_QS5),
        2 => (&J0_QR3, &J0_QS3),
        _ => (&J0_QR2, &J0_QS2),
    };
    (-0.125 + ratio(x, t.0, t.1, true)) / x
}

fn pone(x: f64) -> f64 {
    if huge_arg(x) {
        return 1.0;
    }
    let t = match band(hi_word(x) & 0x7fff_ffff) {
        0 => (&J1_PR8, &J1_PS8),
        1 => (&J1_PR5, &J1_PS5),
        2 => (&J1_PR3, &J1_PS3),
        _ => (&J1_PR2, &J1_PS2),
    };
    1.0 + ratio(x, t.0, t.1, false)
}

fn qone(x: f64) -> f64 {
    if huge_arg(x) {
        return 0.375 / x;
    }
    let t = match band(hi_word(x) & 0x7fff_ffff) {
        0 => (&J1_QR8, &J1_QS8),
        1 => (&J1_QR5, &J1_QS5),
        2 => (&J1_QR3, &J1_QS3),
        _ => (&J1_QR2, &J1_QS2),
    };
    (0.375 + ratio(x, t.0, t.1, true)) / x
}

/// glibc's Bessel code calls `sincos`, which can differ from separate `sin` and `cos` in the
/// last bit. Kept out of line so LLVM turns this pair into that one `sincos` call.
#[inline(never)]
fn sincos(x: f64) -> (f64, f64) {
    x.sin_cos()
}

/// sin(x)±cos(x) for the order-0 asymptotic form, the smaller one recomputed via cos(2x).
fn order0_terms(x: f64, ix: u32) -> (f64, f64) {
    let (s, c) = sincos(x);
    let mut ss = s - c;
    let mut cc = s + c;
    if ix < 0x7fe0_0000 {
        let z = -libm::cos(x + x);
        if s * c < 0.0 {
            cc = z / ss;
        } else {
            ss = z / cc;
        }
    }
    (ss, cc)
}

fn order1_terms(x: f64, ix: u32) -> (f64, f64) {
    let (s, c) = sincos(x);
    let mut ss = -s - c;
    let mut cc = s - c;
    if ix < 0x7fe0_0000 {
        let z = libm::cos(x + x);
        if s * c > 0.0 {
            cc = z / ss;
        } else {
            ss = z / cc;
        }
    }
    (ss, cc)
}

/// Bessel function of the first kind, order 0.
pub fn j0(x: f64) -> f64 {
    let ix = hi_word(x) & 0x7fff_ffff;
    if ix >= 0x7ff0_0000 {
        return 1.0 / (x * x);
    }
    let x = x.abs();
    if ix >= 0x4000_0000 {
        let (ss, cc) = order0_terms(x, ix);
        if ix > 0x4800_0000 {
            return (INVSQRTPI * cc) / x.sqrt();
        }
        let u = pzero(x);
        let v = qzero(x);
        return INVSQRTPI * (u * cc - v * ss) / x.sqrt();
    }
    if ix < 0x3f20_0000 {
        if ix < 0x3e40_0000 {
            return 1.0;
        }
        return 1.0 - 0.25 * x * x;
    }
    let z = x * x;
    let z2 = z * z;
    let z4 = z2 * z2;
    let r = z * J0_R02 + z2 * (J0_R03 + z * J0_R04) + z4 * J0_R05;
    let s = (1.0 + z * J0_S01) + z2 * (J0_S02 + z * J0_S03) + z4 * J0_S04;
    if ix < 0x3ff0_0000 {
        1.0 + z * (-0.25 + (r / s))
    } else {
        let u = 0.5 * x;
        (1.0 + u) * (1.0 - u) + z * (r / s)
    }
}

/// Bessel function of the second kind, order 0.
pub fn y0(x: f64) -> f64 {
    let hx = hi_word(x);
    let ix = hx & 0x7fff_ffff;
    let lx = lo_word(x);
    if ix >= 0x7ff0_0000 {
        return 1.0 / (x + x * x);
    }
    if (ix | lx) == 0 {
        return f64::NEG_INFINITY;
    }
    if hx >> 31 != 0 {
        return f64::NAN;
    }
    if ix >= 0x4000_0000 {
        let (ss, cc) = order0_terms(x, ix);
        if ix > 0x4800_0000 {
            return (INVSQRTPI * ss) / x.sqrt();
        }
        let u = pzero(x);
        let v = qzero(x);
        return INVSQRTPI * (u * ss + v * cc) / x.sqrt();
    }
    if ix <= 0x3e40_0000 {
        return J0_U00 + TPI * libm::ln(x);
    }
    let z = x * x;
    let z2 = z * z;
    let z4 = z2 * z2;
    let z6 = z4 * z2;
    let u = (J0_U00 + z * J0_U01) + z2 * (J0_U02 + z * J0_U03) + z4 * (J0_U04 + z * J0_U05) + z6 * J0_U06;
    let v = (1.0 + z * J0_V01) + z2 * (J0_V02 + z * J0_V03) + z4 * J0_V04;
    u / v + TPI * (j0(x) * libm::ln(x))
}

/// Bessel function of the first kind, order 1.
pub fn j1(x: f64) -> f64 {
    let hx = hi_word(x);
    let ix = hx & 0x7fff_ffff;
    if ix >= 0x7ff0_0000 {
        return 1.0 / x;
    }
    let y = x.abs();
    if ix >= 0x4000_0000 {
        let (ss, cc) = order1_terms(y, ix);
        let z = if ix > 0x4800_0000 {
            (INVSQRTPI * cc) / y.sqrt()
        } else {
            let u = pone(y);
            let v = qone(y);
            INVSQRTPI * (u * cc - v * ss) / y.sqrt()
        };
        return if hx >> 31 != 0 { -z } else { z };
    }
    if ix < 0x3e40_0000 {
        return 0.5 * x;
    }
    let z = x * x;
    let z2 = z * z;
    let z4 = z2 * z2;
    let mut r = z * J1_R00 + z2 * (J1_R01 + z * J1_R02) + z4 * J1_R03;
    let s = (1.0 + z * J1_S01) + z2 * (J1_S02 + z * J1_S03) + z4 * (J1_S04 + z * J1_S05);
    r *= x;
    x * 0.5 + r / s
}

/// Bessel function of the second kind, order 1.
pub fn y1(x: f64) -> f64 {
    let hx = hi_word(x);
    let ix = hx & 0x7fff_ffff;
    let lx = lo_word(x);
    if ix >= 0x7ff0_0000 {
        return 1.0 / (x + x * x);
    }
    if (ix | lx) == 0 {
        return f64::NEG_INFINITY;
    }
    if hx >> 31 != 0 {
        return f64::NAN;
    }
    if ix >= 0x4000_0000 {
        let (ss, cc) = order1_terms(x, ix);
        if ix > 0x4800_0000 {
            return (INVSQRTPI * ss) / x.sqrt();
        }
        let u = pone(x);
        let v = qone(x);
        return INVSQRTPI * (u * ss + v * cc) / x.sqrt();
    }
    if ix <= 0x3c90_0000 {
        return -TPI / x;
    }
    let z = x * x;
    let z2 = z * z;
    let z4 = z2 * z2;
    let u = (J1_U0[0] + z * J1_U0[1]) + z2 * (J1_U0[2] + z * J1_U0[3]) + z4 * J1_U0[4];
    let v = (1.0 + z * J1_V0[0]) + z2 * (J1_V0[1] + z * J1_V0[2]) + z4 * (J1_V0[3] + z * J1_V0[4]);
    x * (u / v) + TPI * (j1(x) * libm::ln(x) - 1.0 / x)
}

/// The large-x form shared by jn and yn: cos or sin of x-(2n+1)pi/4, times sqrt(2/(pi x)).
fn asymptotic(n: i32, x: f64, second_kind: bool) -> f64 {
    let (s, c) = sincos(x);
    let temp = if second_kind {
        match n & 3 {
            0 => s - c,
            1 => -s - c,
            2 => -s + c,
            _ => s + c,
        }
    } else {
        match n & 3 {
            0 => c + s,
            1 => -c + s,
            2 => -c - s,
            _ => c - s,
        }
    };
    INVSQRTPI * temp / x.sqrt()
}

/// `jn(n; x)`: Bessel function of the first kind, with `n` converted to C `int`.
pub fn jn(n: f64, x: f64) -> f64 {
    jn_int(to_c_int(n), x)
}

fn jn_int(n: i32, x: f64) -> f64 {
    let hx = hi_word(x);
    let ix = hx & 0x7fff_ffff;
    let lx = lo_word(x);
    if x.is_nan() {
        return x + x;
    }
    let (n, x, hx) = if n < 0 { (n.wrapping_neg(), -x, hx ^ 0x8000_0000) } else { (n, x, hx) };
    if n == 0 {
        return j0(x);
    }
    if n == 1 {
        return j1(x);
    }
    let negate = (n & 1) != 0 && (hx >> 31) != 0;
    let x = x.abs();
    let b: f64;
    if (ix | lx) == 0 || ix >= 0x7ff0_0000 {
        b = 0.0;
    } else if n < 0 {
        // -INT_MIN stays negative in glibc, which then runs a 2^31-step loop ending in NaN.
        b = if ix >= 0x52d0_0000 { asymptotic(n, x, false) } else { f64::NAN };
    } else if n as f64 <= x {
        if ix >= 0x52d0_0000 {
            b = asymptotic(n, x, false);
        } else {
            let mut a = j0(x);
            let mut bb = j1(x);
            let mut i = 1;
            while i < n {
                let temp = bb;
                bb = bb * (2.0 * i as f64 / x) - a;
                a = temp;
                i += 1;
            }
            b = bb;
        }
    } else if ix < 0x3e10_0000 {
        if n > 33 {
            b = 0.0;
        } else {
            let temp = x * 0.5;
            let mut bb = temp;
            let mut a = 1.0;
            let mut i = 2;
            while i <= n {
                a *= i as f64;
                bb *= temp;
                i += 1;
            }
            b = bb / a;
        }
    } else {
        b = backward(n, x);
    }
    if negate { -b } else { b }
}

/// Miller's backward recurrence, normalized by whichever of j0 and j1 is farther from zero.
fn backward(n: i32, x: f64) -> f64 {
    let nf = n as f64;
    let w = (n as f64 + n as f64) / x;
    let h = 2.0 / x;
    let mut q0 = w;
    let mut z = w + h;
    let mut q1 = w * z - 1.0;
    let mut k: i64 = 1;
    while q1 < 1.0e9 {
        k += 1;
        z += h;
        let tmp = z * q1 - q0;
        q0 = q1;
        q1 = tmp;
    }
    let m = 2 * n as i64;
    let mut t = 0.0;
    let mut i = 2 * (n as i64 + k);
    while i >= m {
        t = 1.0 / (i as f64 / x - t);
        i -= 2;
    }
    let mut a = t;
    let mut b = 1.0;
    let v = 2.0 / x;
    let tmp = nf * libm::ln((v * nf).abs());
    let mut di = 2.0 * (n - 1) as f64;
    let mut i = n - 1;
    while i > 0 {
        let temp = b;
        b *= di;
        b = b / x - a;
        a = temp;
        di -= 2.0;
        if tmp >= 7.09782712893383973096e+02 && b > 1e100 {
            a /= b;
            t /= b;
            b = 1.0;
        }
        i -= 1;
    }
    let z = j0(x);
    let w = j1(x);
    if z.abs() >= w.abs() { t * z / b } else { t * w / a }
}

/// `yn(n; x)`: Bessel function of the second kind, with `n` converted to C `int`.
pub fn yn(n: f64, x: f64) -> f64 {
    yn_int(to_c_int(n), x)
}

fn yn_int(n: i32, x: f64) -> f64 {
    let hx = hi_word(x);
    let ix = hx & 0x7fff_ffff;
    let lx = lo_word(x);
    if x.is_nan() {
        return x + x;
    }
    let mut sign = 1.0;
    let mut n = n;
    if n < 0 {
        n = n.wrapping_neg();
        if n & 1 != 0 {
            sign = -1.0;
        }
    }
    if n == 0 {
        return y0(x);
    }
    if (ix | lx) == 0 {
        return -sign / 0.0;
    }
    if hx >> 31 != 0 {
        return f64::NAN;
    }
    if n == 1 {
        return sign * y1(x);
    }
    if ix == 0x7ff0_0000 {
        return 0.0;
    }
    let b = if ix >= 0x52d0_0000 {
        asymptotic(n, x, true)
    } else {
        let mut a = y0(x);
        let mut b = y1(x);
        let mut i = 1;
        while i < n && b != f64::NEG_INFINITY {
            let temp = b;
            b = (2.0 * i as f64 / x) * b - a;
            a = temp;
            i += 1;
        }
        b
    };
    if sign > 0.0 { b } else { -b }
}
