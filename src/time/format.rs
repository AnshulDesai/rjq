//! glibc 2.34 `strftime`.

use super::civil::{CTm, is_leap};
use super::locale::Locale;

pub const WDAY_NAMES: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
pub const MON_NAMES: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October",
    "November", "December",
];

struct Out {
    buf: Vec<u8>,
    max: usize,
}

#[derive(Clone, Copy)]
struct Spec {
    pad: u8,
    width: i64,
    upper: bool,
    lower: bool,
}

const PLAIN: Spec = Spec { pad: 0, width: -1, upper: false, lower: false };

impl Out {
    fn room(&self) -> i64 {
        (self.max - self.buf.len()) as i64
    }

    fn fill(&mut self, c: u8, n: i64) {
        let mut k = 0;
        while k < n {
            self.buf.push(c);
            k += 1;
        }
    }

    fn add(&mut self, s: &[u8], sp: &Spec) -> bool {
        let n = s.len() as i64;
        let delta = sp.width - n;
        let incr = if delta > 0 { n + delta } else { n };
        if incr >= self.room() {
            return false;
        }
        if delta > 0 {
            self.fill(if sp.pad == b'0' { b'0' } else { b' ' }, delta);
        }
        for &b in s {
            let c = if sp.lower {
                b.to_ascii_lowercase()
            } else if sp.upper {
                b.to_ascii_uppercase()
            } else {
                b
            };
            self.buf.push(c);
        }
        true
    }

    // do_number_sign_and_padding, given the digits without their sign.
    fn number_digits(&mut self, mag: &[u8], negative: bool, digits: i64, sp: &Spec) -> bool {
        let len = mag.len() as i64 + if negative { 1 } else { 0 };
        let mut width = sp.width;
        let mut sign_written = false;
        if sp.pad != b'-' {
            let padding = digits - len;
            if padding > 0 {
                if sp.pad == b'_' {
                    if padding >= self.room() {
                        return false;
                    }
                    self.fill(b' ', padding);
                    width = if width > padding { width - padding } else { 0 };
                } else {
                    if digits >= self.room() {
                        return false;
                    }
                    if negative {
                        self.buf.push(b'-');
                        sign_written = true;
                    }
                    self.fill(b'0', padding);
                    width = 0;
                }
            }
        }
        let mut s = Vec::new();
        if negative && !sign_written {
            s.push(b'-');
        }
        s.extend_from_slice(mag);
        self.add(&s, &Spec { pad: sp.pad, width, upper: false, lower: false })
    }

    fn number(&mut self, value: i32, d: i64, sp: &Spec, spacepad: bool) -> bool {
        let mut sp2 = *sp;
        if spacepad && sp.pad != b'0' && sp.pad != b'-' {
            sp2.pad = b'_';
        }
        let digits = if d > sp.width { d } else { sp.width };
        let u = if value < 0 { (value as u32).wrapping_neg() } else { value as u32 };
        self.number_digits(u.to_string().as_bytes(), value < 0, digits, &sp2)
    }
}

fn iso_week_days(yday: i32, wday: i32) -> i32 {
    let big_enough_multiple_of_7 = (366 / 7 + 2) * 7;
    yday.wrapping_sub(yday.wrapping_sub(wday).wrapping_add(4 + big_enough_multiple_of_7) % 7).wrapping_add(3)
}

fn at(f: &[u8], i: usize) -> u8 {
    if i < f.len() { f[i] } else { 0 }
}

/// Formats `tm` by `fmt` into at most `max - 1` bytes; `s_value` is what `%s` prints.
pub fn format(fmt: &[u8], tm: &CTm, s_value: i64, upcase: bool, max: usize, loc: &Locale) -> Option<Vec<u8>> {
    let mut out = Out { buf: Vec::new(), max };
    let hour12 = if tm.hour > 12 {
        tm.hour - 12
    } else if tm.hour == 0 {
        12
    } else {
        tm.hour
    };
    let mut f = 0usize;
    while f < fmt.len() {
        if fmt[f] != b'%' {
            if !out.add(&fmt[f..f + 1], &PLAIN) {
                return None;
            }
            f += 1;
            continue;
        }
        let mut sp = Spec { pad: 0, width: -1, upper: upcase, lower: false };
        let mut change_case = false;
        f += 1;
        loop {
            let c = at(fmt, f);
            if c == b'_' || c == b'-' || c == b'0' {
                sp.pad = c;
            } else if c == b'^' {
                sp.upper = true;
            } else if c == b'#' {
                change_case = true;
            } else {
                break;
            }
            f += 1;
        }
        if at(fmt, f).is_ascii_digit() {
            sp.width = 0;
            while at(fmt, f).is_ascii_digit() {
                let d = (at(fmt, f) - b'0') as i64;
                let max = i32::MAX as i64;
                sp.width = if sp.width > max / 10 || (sp.width == max / 10 && d > max % 10) {
                    max
                } else {
                    sp.width * 10 + d
                };
                f += 1;
            }
        }
        let mut modifier = 0u8;
        if at(fmt, f) == b'E' || at(fmt, f) == b'O' {
            modifier = at(fmt, f);
            f += 1;
        }
        let conv = at(fmt, f);
        let mut bad = false;
        let mut sub = String::new();
        let ok: bool = match conv {
            b'%' => {
                if modifier != 0 {
                    bad = true;
                    true
                } else {
                    out.add(b"%", &sp)
                }
            }
            b'a' | b'A' => {
                if modifier != 0 {
                    bad = true;
                    true
                } else {
                    if change_case {
                        sp.upper = true;
                        sp.lower = false;
                    }
                    let name = if tm.wday < 0 || tm.wday > 6 {
                        "?"
                    } else if conv == b'a' {
                        loc.abday[tm.wday as usize].as_str()
                    } else {
                        loc.day[tm.wday as usize].as_str()
                    };
                    out.add(name.as_bytes(), &sp)
                }
            }
            b'b' | b'h' | b'B' => {
                if change_case {
                    sp.upper = true;
                    sp.lower = false;
                }
                if modifier == b'E' {
                    bad = true;
                    true
                } else {
                    let name = if tm.mon < 0 || tm.mon > 11 {
                        "?"
                    } else if conv == b'B' {
                        loc.mon[tm.mon as usize].as_str()
                    } else {
                        loc.abmon[tm.mon as usize].as_str()
                    };
                    out.add(name.as_bytes(), &sp)
                }
            }
            b'c' | b'x' | b'X' => {
                if modifier == b'O' {
                    bad = true;
                } else {
                    sub = match conv {
                        b'c' => loc.d_t_fmt.clone(),
                        b'x' => loc.d_fmt.clone(),
                        _ => loc.t_fmt.clone(),
                    };
                }
                true
            }
            b'D' | b'F' => {
                if modifier != 0 {
                    bad = true;
                } else {
                    sub = if conv == b'D' { "%m/%d/%y" } else { "%Y-%m-%d" }.to_string();
                }
                true
            }
            b'R' => {
                sub = "%H:%M".to_string();
                true
            }
            b'T' => {
                sub = "%H:%M:%S".to_string();
                true
            }
            b'r' => {
                // glibc falls back to the C format when the locale has none.
                sub = if loc.t_fmt_ampm.is_empty() { "%I:%M:%S %p".to_string() } else { loc.t_fmt_ampm.clone() };
                true
            }
            b'C' => {
                let year = tm.year.wrapping_add(1900);
                out.number(year / 100 - if year % 100 < 0 { 1 } else { 0 }, 1, &sp, false)
            }
            b'y' => out.number((tm.year % 100 + 100) % 100, 2, &sp, false),
            b'Y' => {
                if modifier == b'O' {
                    bad = true;
                    true
                } else {
                    out.number(tm.year.wrapping_add(1900), 1, &sp, false)
                }
            }
            b'd' | b'e' | b'H' | b'I' | b'k' | b'l' | b'j' | b'M' | b'm' | b'S' | b'U' | b'W' | b'w' => {
                if modifier == b'E' {
                    bad = true;
                    true
                } else {
                    let (v, d, spacepad) = match conv {
                        b'd' => (tm.mday, 2, false),
                        b'e' => (tm.mday, 2, true),
                        b'H' => (tm.hour, 2, false),
                        b'I' => (hour12, 2, false),
                        b'k' => (tm.hour, 2, true),
                        b'l' => (hour12, 2, true),
                        b'j' => (tm.yday.wrapping_add(1), 3, false),
                        b'M' => (tm.min, 2, false),
                        b'm' => (tm.mon.wrapping_add(1), 2, false),
                        b'S' => (tm.sec, 2, false),
                        b'U' => (tm.yday.wrapping_sub(tm.wday).wrapping_add(7) / 7, 2, false),
                        b'W' => (tm.yday.wrapping_sub(tm.wday.wrapping_add(6) % 7).wrapping_add(7) / 7, 2, false),
                        _ => (tm.wday, 1, false),
                    };
                    out.number(v, d, &sp, spacepad)
                }
            }
            b'u' => out.number(tm.wday.wrapping_add(6) % 7 + 1, 1, &sp, false),
            b'V' | b'g' | b'G' => {
                if modifier == b'E' {
                    bad = true;
                    true
                } else {
                    let mut year = tm.year.wrapping_add(1900);
                    let mut days = iso_week_days(tm.yday, tm.wday);
                    if days < 0 {
                        year = year.wrapping_sub(1);
                        let len = 365 + if is_leap(year as i64) { 1 } else { 0 };
                        days = iso_week_days(tm.yday.wrapping_add(len), tm.wday);
                    } else {
                        let len = 365 + if is_leap(year as i64) { 1 } else { 0 };
                        let d = iso_week_days(tm.yday.wrapping_sub(len), tm.wday);
                        if d >= 0 {
                            year = year.wrapping_add(1);
                            days = d;
                        }
                    }
                    match conv {
                        b'g' => out.number((year % 100 + 100) % 100, 2, &sp, false),
                        b'G' => out.number(year, 1, &sp, false),
                        _ => out.number(days / 7 + 1, 2, &sp, false),
                    }
                }
            }
            b'n' => out.add(b"\n", &sp),
            b't' => out.add(b"\t", &sp),
            b'p' | b'P' => {
                if conv == b'P' {
                    sp.lower = true;
                }
                if change_case {
                    sp.upper = false;
                    sp.lower = true;
                }
                out.add(if tm.hour > 11 { loc.pm.as_bytes() } else { loc.am.as_bytes() }, &sp)
            }
            b's' => {
                let neg = s_value < 0;
                let mag = s_value.unsigned_abs().to_string();
                out.number_digits(mag.as_bytes(), neg, 1, &sp)
            }
            b'z' => {
                if tm.isdst < 0 {
                    true
                } else {
                    let mut diff = tm.gmtoff as i32;
                    let sign_ok = if diff < 0 {
                        diff = diff.wrapping_neg();
                        out.add(b"-", &sp)
                    } else {
                        out.add(b"+", &sp)
                    };
                    diff /= 60;
                    sign_ok && out.number((diff / 60) * 100 + diff % 60, 4, &sp, false)
                }
            }
            b'Z' => {
                if change_case {
                    sp.upper = false;
                    sp.lower = true;
                }
                let zone = match &tm.zone {
                    Some(z) => z.clone(),
                    None => String::new(),
                };
                out.add(zone.as_bytes(), &sp)
            }
            _ => {
                bad = true;
                true
            }
        };
        if !ok {
            return None;
        }
        if !sub.is_empty() {
            let inner = format(sub.as_bytes(), tm, s_value, sp.upper, out.max - out.buf.len(), loc)?;
            let mut s2 = sp;
            s2.lower = false;
            if !out.add(&inner, &s2) {
                return None;
            }
        }
        if bad {
            let end = if conv == 0 { f - 1 } else { f };
            let mut start = end;
            while fmt[start] != b'%' {
                start -= 1;
            }
            if !out.add(&fmt[start..end + 1], &sp) {
                return None;
            }
        }
        f = if conv == 0 { fmt.len() } else { f + 1 };
    }
    Some(out.buf)
}
