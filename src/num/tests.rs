use super::*;

fn show(text: &str) -> String {
    match parse_json_number(text) {
        Some(n) => format_number(&n),
        None => "error".to_string(),
    }
}

fn shown_value(text: &str) -> String {
    match tonumber(text) {
        Some(n) => format_f64(n.value),
        None => "error".to_string(),
    }
}

#[test]
fn literals_print_like_jq() {
    let cases = [
        ("1.000", "1.000"),
        ("100000000000000000000", "100000000000000000000"),
        ("1E2", "1E+2"),
        ("1e1000", "1E+1000"),
        ("-0", "-0"),
        ("0.1", "0.1"),
        ("3.0", "3.0"),
        ("0.0000001", "1E-7"),
        ("0.000001", "0.000001"),
        ("0.00", "0.00"),
        ("0e10", "0E+10"),
        ("0E-10", "0E-10"),
        ("-0.0", "-0.0"),
        ("123e-2", "1.23"),
        ("1.0e+1", "10"),
        ("1.5e300", "1.5E+300"),
        ("nan", "null"),
        ("-nan", "null"),
        ("NaN0", "null"),
        ("Infinity", "1.7976931348623157e+308"),
        ("-inf", "-1.7976931348623157e+308"),
        ("1e1000000000", "1.7976931348623157e+308"),
        ("1e999999999", "1E+999999999"),
        ("1e-2000000000", "0E-1147483646"),
        ("1e-1147483646", "1E-1147483646"),
        ("0e1000000000", "0E+999999999"),
    ];
    for (input, want) in cases {
        assert_eq!(show(input), want, "input {}", input);
    }
}

#[test]
fn json_grammar_is_strict() {
    for bad in ["01", ".5", "5.", "+5", "1e", "1e+", "-", "", "1_0", "0x10", "NaN1", "infinit", "1.2.3", "-.5"] {
        assert!(parse_json_number(bad).is_none(), "accepted {:?}", bad);
    }
    for good in ["01", ".5", "5.", "+5", "+.5e-3", "00.5"] {
        assert!(tonumber(good).is_some(), "rejected {:?}", good);
    }
    assert!(tonumber(" 1").is_none());
    assert!(tonumber("1 ").is_none());
}

#[test]
fn literal_values_round_like_jq() {
    assert_eq!(shown_value("12345678901234567890123"), "12345678901234568000000");
    assert_eq!(shown_value("9007199254740993"), "9007199254740992");
    assert_eq!(shown_value("0.30000000000000004441"), "0.30000000000000004");
    assert_eq!(shown_value("1e-1000"), "0");
    assert_eq!(shown_value("1e1000"), "1.7976931348623157e+308");
    assert_eq!(shown_value("9007199254740992.5000000001"), "9007199254740992");
}

#[test]
fn doubles_print_like_jq() {
    let cases = [
        (0.0, "0"),
        (-0.0, "-0"),
        (1e17, "1e+17"),
        (1e16, "1e+16"),
        (1e15, "1000000000000000"),
        (1e-5, "1e-05"),
        (0.0001, "0.0001"),
        (1.5e300, "1.5e+300"),
        (f64::NAN, "null"),
        (f64::INFINITY, "1.7976931348623157e+308"),
        (5e-324, "5e-324"),
        (123456.789, "123456.789"),
    ];
    for (x, want) in cases {
        assert_eq!(format_f64(x), want);
    }
}

#[test]
fn literal_comparison_is_exact() {
    let a = tonumber("100000000000000000001").unwrap_or(from_f64(0.0));
    let b = tonumber("100000000000000000000").unwrap_or(from_f64(0.0));
    assert_eq!(compare(&a, &b), Ordering::Greater);
    let inf = tonumber("Infinity").unwrap_or(from_f64(0.0));
    let big = tonumber("1e1000").unwrap_or(from_f64(0.0));
    assert_eq!(compare(&inf, &big), Ordering::Greater);
    let one = tonumber("1.000").unwrap_or(from_f64(0.0));
    assert!(equal(&one, &from_f64(1.0)));
    let nan = from_f64(f64::NAN);
    assert_eq!(compare(&nan, &nan), Ordering::Less);
    assert!(!equal(&nan, &nan));
}

#[test]
fn negation_keeps_literals() {
    let n = tonumber("1.000").unwrap_or(from_f64(0.0));
    assert_eq!(format_number(&negate(&n)), "-1.000");
    let z = tonumber("-0.00").unwrap_or(from_f64(0.0));
    assert_eq!(format_number(&negate(&z)), "0.00");
    assert_eq!(format_number(&abs(&tonumber("-1.50").unwrap_or(from_f64(0.0)))), "1.50");
}

#[test]
fn indexes_truncate() {
    assert_eq!(to_i64_for_index(-0.5), Some(0));
    assert_eq!(to_i64_for_index(2.9), Some(2));
    assert_eq!(to_i64_for_index(-1.1), Some(-1));
    assert_eq!(to_i64_for_index(1e300), Some(i32::MAX as i64));
    assert_eq!(to_i64_for_index(f64::NAN), None);
}

#[test]
fn libm_edges() {
    assert_eq!(ldexp(1.0, 1e10), 0.0);
    assert_eq!(ldexp(3.0, 2.9), 12.0);
    assert_eq!(frexp(-1.5), (-0.75, 1));
    assert_eq!(logb(5e-324), -1074.0);
    assert_eq!(significand(5e-324), 1.0);
    assert_eq!(modf(-3.5), (-0.5, -3.0));
    assert_eq!(drem(5.0, 2.0), 1.0);
    assert_eq!(drem(-5.0, 2.0), -1.0);
    assert_eq!(exp10(3.0), 1000.0000000000001);
    assert_eq!(lgamma_r(-2.5), (-0.05624371649767407, -1.0));
    assert_eq!(yn(-1.0, 1.0), 0.7812128213002887);
    assert_eq!(jn(2.9, 1.0), 0.11490348493190049);
    assert!(jn(-2147483648.0, 1.0).is_nan());
}

// Expected values are jq 1.8.1's output with glibc 2.34; each was one ulp off before.
#[test]
fn math_matches_glibc() {
    assert_eq!(super::libm::atanh(1e-05), 1.0000000000333335e-05);
    assert_eq!(super::libm::atanh(-0.004931277093652232), -0.004931317066335463);
    assert_eq!(erf(0.1427294219761982), 0.15996591793804305);
    assert_eq!(erfc(-1.1561466384364008), 1.897958971826365);
    assert_eq!(y0(1.2737858549649939), 0.2719119749781458);
    assert_eq!(j1(1.9264949737347459), 0.5803769198163635);
    // These need glibc's `sincos`, which differs from `sin` and `cos` here. Its results vary
    // between glibc versions, so check them only where `sin_cos` gives glibc 2.34's values.
    let cases: [(f64, f64, f64); 3] = [
        (3.795724528600043e+90, 0.9666823280897578, -0.25597905492240114),
        (190.76641627341434, 0.7648030617403131, -0.6442641358578349),
        (2.6847959027840097e+141, 0.891000321214605, -0.4540026735554216),
    ];
    // black_box keeps LLVM from folding these at compile time with separate sin and cos.
    let bb = std::hint::black_box;
    if cases.iter().all(|&(x, s, c)| bb(x).sin_cos() == (s, c)) {
        assert_eq!(j0(bb(3.795724528600043e+90)), 2.0580979310777263e-46);
        assert_eq!(j0(bb(190.76641627341434)), 0.004961516383250135);
        assert_eq!(jn(12.0, bb(2.6847959027840097e+141)), 4.758263896694901e-72);
    }
    assert_eq!(cbrt(2.0), 1.2599210498948734);
    assert_eq!(cbrt(5e-324), 1.7031839360032601e-108);
    assert_eq!(cbrt(-1.975886271780187e+61), -270346435582793580000.0);
    assert_eq!(tgamma(0.5), 1.772453850905516);
    assert_eq!(tgamma(-0.5), -3.5449077018110318);
    assert_eq!(tgamma(7.500042105595344e-09), 133332584.21640281);
    assert_eq!(tgamma(80.98754798458836), 6.776369925432435e+118);
    // These go through glibc's extended-precision gamma_product.
    assert_eq!(tgamma(5.083810291692605), 27.25002810404391);
    assert_eq!(tgamma(-5.083810291692605), 0.08713165597799497);
    assert_eq!(tgamma(9.75), 207358.5998902487);
    // glibc's lgamma_neg for -28 < x < -2. It calls the C library's sin and cos, so the
    // exact digits hold only where that library is glibc.
    if cfg!(all(target_os = "linux", target_env = "gnu")) {
        assert_eq!(lgamma_r(bb(-2.0729384260685144)), (1.8654117960318615, -1.0));
        assert_eq!(lgamma_r(bb(-3.0729384260685144)), (0.7427775501592621, 1.0));
        assert_eq!(lgamma_r(bb(-4.0642260506578616)), (-0.5230992193323882, -1.0));
        assert_eq!(lgamma_r(bb(-8.1418599066080368)), (-8.923209727625359, -1.0));
        assert_eq!(lgamma_r(bb(-24.506529653077568)), (-55.26524677122757, -1.0));
    }
    assert_eq!(lgamma_r(-3.0), (f64::INFINITY, 1.0));
}

#[test]
fn short_tokens_print_as_doubles() {
    // A fixed LCG drives digit strings of every length and decimal point position.
    let mut seed: u64 = 7;
    for _ in 0..1000000 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let len = 1 + (seed >> 58) as usize % 17;
        let mut s = String::new();
        if seed & 1 == 1 {
            s.push('-');
        }
        let mut r = seed;
        for k in 0..len {
            r = r.wrapping_mul(6364136223846793005).wrapping_add(1);
            let d = (r >> 60) as u8 % 10;
            s.push((b'0' + if k == 0 && len > 1 && d == 0 { 1 } else { d }) as char);
        }
        let point = (seed >> 40) as usize % (len + 6);
        if point < len && point > 0 {
            s.insert(s.len() - point, '.');
        } else if point >= len {
            let neg = s.starts_with('-');
            let digits = s.trim_start_matches('-').to_string();
            s = format!("{}0.{}{}", if neg { "-" } else { "" }, "0".repeat(point - len), digits);
        }
        match scan_number(s.as_bytes(), true) {
            Some(Token::Short(x, shape)) => {
                let mut p = String::new();
                push_short(x, shape, &mut p);
                assert_eq!(p, s, "{}", s);
                assert_eq!(format_f64(x), s, "{}", s);
                assert_eq!(x, s.parse::<f64>().unwrap_or(0.0), "{}", s);
            }
            Some(Token::Kept(n)) => {
                assert_eq!(n.value, s.parse::<f64>().unwrap_or(0.0), "{}", s);
                let lit = n.literal.as_ref().map(|l| l.to_string()).unwrap_or_default();
                assert!(format_f64(n.value) != lit, "{}", s);
            }
            None => panic!("{}", s),
        }
    }
}

#[test]
fn values_stay_two_words() {
    assert_eq!(std::mem::size_of::<crate::value::Value>(), 16);
}

#[test]
fn long_mantissas_round_like_strtod() {
    let mut seed: u64 = 11;
    for _ in 0..300000 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let m = (1u64 << 53) + 1 + (seed >> 8) % (100_000_000_000_000_000 - (1u64 << 53) - 1);
        let f = 1 + (seed >> 3) as usize % 19;
        let s = format!("{}e-{}", m, f);
        assert_eq!(div_pow10(m, f), s.parse::<f64>().unwrap_or(0.0), "{}", s);
    }
    // Exact halfway cases between two doubles.
    assert_eq!(div_pow10(9007199254740993, 1), "900719925474099.3".parse::<f64>().unwrap_or(0.0));
    assert_eq!(div_pow10(90071992547409930, 1), 9007199254740993.0);
}

#[test]
fn shortest_doubles_scan_as_short() {
    let mut seed: u64 = 5;
    for _ in 0..1000000 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let scale = [1e-3, 1.0, 1e3, 1e8, 1e14][(seed >> 61) as usize % 5];
        let x = (seed >> 11) as f64 / (1u64 << 53) as f64 * scale;
        let s = format_f64(x);
        if s.contains('e') || x == 0.0 {
            continue;
        }
        match scan_number(s.as_bytes(), true) {
            Some(Token::Short(y, shape)) => {
                assert_eq!(y, x, "{}", s);
                let mut p = String::new();
                push_short(y, shape, &mut p);
                assert_eq!(p, s, "{}", s);
            }
            _ => panic!("{}", s),
        }
        // The exact check agrees with ryu whenever it decides.
        let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
        let digits = digits.trim_start_matches('0');
        let frac = s.find('.').map(|p| s.len() - p - 1).unwrap_or(0) as i32;
        if digits.len() >= 16 && frac > 0 {
            let t: u64 = digits.parse().unwrap_or(0);
            let n = digits.len() as i32;
            assert_ne!(shortest_is(x, t, n, n - frac), Some(false), "{}", s);
            assert_eq!(shortest_is(x, t + 1, n, n - frac).unwrap_or(false), false, "{}", s);
        }
        // One more digit is never the shortest form.
        let longer = if s.contains('.') { format!("{}1", s) } else { format!("{}.1", s) };
        if let Some(Token::Short(y, _)) = scan_number(longer.as_bytes(), true) {
            assert_eq!(format_f64(y), longer, "{}", longer);
        }
    }
}
